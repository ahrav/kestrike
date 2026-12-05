use std::fs;

use kestrike_tools::hardware_lane::judge;
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::text::Text;

use super::fixture::{DOCUMENT, NUL, State, array, edited, object, string};

/// `supported` is the recorded row of the modified tree: its manifest edits make the platform row
/// `x86_64-nitro-ebs` the scratch host's.
fn supported() -> &'static Object {
    array(DOCUMENT.get("process_rows"))
        .iter()
        .map(|row| object(Some(row)))
        .find(|row| string(row.get("name")) == "a modified tree")
        .expect("the document holds the modified tree's row")
}

fn lane_arguments(profile: &str, role: &str) -> Vec<String> {
    [
        "--profile",
        profile,
        "--role",
        role,
        "--manifest",
        "<state>/manifest.json",
        "--platform",
        "x86_64-nitro-ebs",
        "--cargo",
        "<state>/cargo",
        "--artifacts",
        "<state>/artifacts",
        "--custody",
        "<state>/custody",
        "--observer",
        "<state>/observer",
        "--episode",
        "ep-1",
        "--run-id",
        "ci-7",
    ]
    .map(str::to_owned)
    .to_vec()
}

fn base() -> Value {
    edited(array(supported().get("manifest")))
}

fn node<'a>(document: &'a mut Value, path: &[&str]) -> &'a mut Value {
    path.iter().fold(document, |target, key| match target {
        Value::Object(object) => object
            .get_mut(key)
            .unwrap_or_else(|| panic!("no key {key}")),
        Value::Array(items) => &mut items[key.parse::<usize>().expect("an index")],
        other => panic!("no step {key} into {other:?}"),
    })
}

fn set(document: &mut Value, path: &[&str], value: Value) {
    let (last, parents) = path.split_last().expect("a path names a key");
    match node(document, parents) {
        Value::Object(object) => object.insert(*last, value),
        other => panic!("an object, not {other:?}"),
    }
}

fn removed(document: &mut Value, path: &[&str]) {
    let (last, parents) = path.split_last().expect("a path names a key");
    match node(document, parents) {
        Value::Object(object) => {
            object.remove(last).expect("the removed key stands");
        }
        other => panic!("an object, not {other:?}"),
    }
}

fn parsed(text: &str) -> Value {
    json::parse(text).expect("the edit's value is JSON")
}

fn write(state: &State, manifest: &Value) {
    fs::write(state.path.join("manifest.json"), json::line(manifest))
        .expect("the manifest is written");
}

fn receipt_section(state: &State, err: &str) -> Object {
    let path = err
        .strip_prefix("receipt: ")
        .and_then(|rest| rest.strip_suffix('\n'))
        .expect("the run names its receipt");
    let run = std::path::Path::new(path)
        .parent()
        .expect("the receipt stands in its run directory");
    assert_eq!(
        run.parent(),
        Some(state.path.join("artifacts").as_path()),
        "the receipt {path} stands in a run directory of the case's artifacts"
    );
    let receipt = json::parse(&fs::read_to_string(path).expect("the receipt reads")).expect("JSON");
    object(object(Some(&receipt)).get("hardware")).clone()
}

#[test]
fn a_modified_tree_builds_and_runs_nothing() {
    let mut row = supported().clone();
    row.insert("tree", Value::String(Text::from("dirty")));
    let state = State::new(&row);
    let ended = state.role(&lane_arguments("spdk-volume", "owner"), &[]);
    assert_eq!(ended.code, Some(1), "{}{}", ended.out, ended.err);
    let section = receipt_section(&state, &ended.err);
    assert_eq!(section.get("dirty"), Some(&Value::Bool(true)));
    assert!(string(section.get("first_failure")).contains("modified tree"));
    let built = |state: &State| state.calls().iter().any(|call| call.starts_with("build"));
    assert!(
        !state.calls().is_empty(),
        "the stand-ins record their calls"
    );
    assert!(
        !built(&state),
        "a modified tree builds nothing: {:?}",
        state.calls()
    );
    row.insert("tree", Value::String(Text::from("clean")));
    let clean = State::new(&row);
    let ended = clean.role(&lane_arguments("spdk-volume", "owner"), &[]);
    assert_eq!(ended.code, Some(1), "{}{}", ended.out, ended.err);
    assert!(built(&clean), "a clean tree builds: {:?}", clean.calls());
}

#[test]
fn a_refused_role_file_still_records_the_role_s_end() {
    let state = State::new(supported());
    let mut arguments = lane_arguments("host-pair", "owner");
    arguments.extend(["--episode", "refused-1", "--environment", "owner.env"].map(str::to_owned));
    let ended = state.role(&arguments, &[]);
    assert_eq!(ended.code, Some(2), "{}{}", ended.out, ended.err);
    assert!(
        ended.out.contains("is not an absolute path"),
        "{}",
        ended.out
    );
    let events = state.events("refused-1");
    assert!(
        !events.is_empty(),
        "the refusal is recorded in the observer log"
    );
    let seen: Vec<(String, String, String)> = events
        .iter()
        .map(|event| {
            (
                string(event.get("role")),
                string(event.get("kind")),
                json::text(event.get("status").expect("the event holds a status")),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [("owner".to_owned(), "end".to_owned(), "2".to_owned())]
    );
    state.untouched();
}

#[test]
fn a_case_naming_half_a_channel_is_rejected() {
    let state = State::new(supported());
    let mut manifest = base();
    let inputs = node(
        &mut manifest,
        &[
            "profiles",
            "spdk-containment",
            "roles",
            "owner",
            "cases",
            "0",
            "inputs",
        ],
    );
    let Value::Array(items) = inputs else {
        panic!("the inputs are an array");
    };
    items.retain(
        |input| !matches!(input, Value::String(name) if *name == "KESTRIKE_CONTROLLER_REQUESTS"),
    );
    write(&state, &manifest);
    let ended = state.role(&lane_arguments("spdk-containment", "owner"), &[]);
    assert_eq!(ended.code, Some(2), "{}{}", ended.out, ended.err);
    assert!(format!("{}{}", ended.out, ended.err).contains("names half a channel"));
    state.untouched();
}

type Edit = fn(&mut Value);

const MALFORMED: [(Edit, &str); 31] = [
    (
        |m| set(m, &["profiles", "spdk-volume", "retries"], parsed("1")),
        "declares retries",
    ),
    (
        |m| {
            let row = node(m, &["platforms", "x86_64-nitro-ebs"]).clone();
            set(m, &["platforms", "r8gb/4xl"], row);
        },
        "is not an episode name",
    ),
    (
        |m| {
            let keys = object(Some(node(m, &["platforms"])))
                .iter()
                .map(|(key, _)| Value::String(key.clone()))
                .collect();
            set(m, &["platforms"], Value::Array(keys));
        },
        "platforms and profiles must be objects",
    ),
    (
        |m| {
            set(
                m,
                &["platforms", "x86_64-nitro-ebs", "envelope", "cpu_features"],
                parsed("\"fpu sse4_2\""),
            )
        },
        "short of ['cpu_features']",
    ),
    (
        |m| {
            removed(
                m,
                &[
                    "profiles",
                    "spdk-volume",
                    "platforms",
                    "aarch64-r8gb-4xlarge-ebs",
                ],
            )
        },
        "one disposition",
    ),
    (
        |m| {
            set(
                m,
                &["profiles", "spdk-volume", "platforms", "x86_64-nitro-ebs"],
                parsed("\"maybe\""),
            )
        },
        "one disposition",
    ),
    (
        |m| {
            set(
                m,
                &["profiles", "spdk-volume", "platform"],
                parsed("\"x86_64-nitro-ebs\""),
            )
        },
        "profile spdk-volume",
    ),
    (
        |m| {
            set(
                m,
                &[
                    "profiles",
                    "spdk-volume",
                    "roles",
                    "owner",
                    "cases",
                    "0",
                    "expected",
                ],
                parsed("0"),
            )
        },
        "expects no test",
    ),
    (
        |m| {
            set(
                m,
                &[
                    "profiles",
                    "spdk-volume",
                    "roles",
                    "owner",
                    "cases",
                    "0",
                    "deadline",
                ],
                Value::Float(f64::INFINITY),
            )
        },
        "finite positive deadline",
    ),
    (
        |m| {
            set(
                m,
                &[
                    "profiles",
                    "spdk-volume",
                    "roles",
                    "owner",
                    "cases",
                    "0",
                    "grace",
                ],
                parsed("true"),
            )
        },
        "finite positive deadline",
    ),
    (
        |m| {
            set(
                m,
                &["profiles", "spdk-volume", "roles", "owner", "ready"],
                parsed("1"),
            );
            set(
                m,
                &["profiles", "spdk-volume", "roles", "owner", "closing"],
                parsed("\"close requested by SIGTERM\""),
            );
        },
        "readiness and closing lines are non-empty strings",
    ),
    (
        |m| {
            removed(
                m,
                &["profiles", "host-pair-put", "roles", "client", "ready"],
            )
        },
        "declares no readiness line",
    ),
    (
        |m| match node(
            m,
            &[
                "profiles",
                "spdk-volume",
                "roles",
                "owner",
                "cases",
                "0",
                "inputs",
            ],
        ) {
            Value::Array(items) => items.push(parsed("\"KESTRIKE_EPISODE\"")),
            other => panic!("an array, not {other:?}"),
        },
        "KESTRIKE_EPISODE, which the lane sets itself",
    ),
    (
        |m| {
            set(
                m,
                &["profiles", "spdk-volume", "roles", "owner", "env"],
                parsed(r#"{"KESTRIKE_EPISODE": "e1"}"#),
            )
        },
        "KESTRIKE_EPISODE, which the lane sets itself",
    ),
    (
        |m| {
            set(
                m,
                &[
                    "profiles",
                    "spdk-volume",
                    "roles",
                    "owner",
                    "cases",
                    "0",
                    "closes_on_sigterm",
                ],
                parsed("true"),
            )
        },
        "closes on SIGTERM without a readiness and a closing line",
    ),
    (
        |m| {
            let role = ["profiles", "spdk-containment", "roles", "owner"];
            set(m, &[&role[..], &["ready"]].concat(), parsed("\"census\""));
            set(m, &[&role[..], &["closing"]].concat(), parsed("\"done\""));
            set(
                m,
                &[&role[..], &["cases", "0", "closes_on_sigterm"]].concat(),
                parsed("true"),
            );
        },
        "closes on SIGTERM while parked on its containment channel",
    ),
    (
        |m| {
            set(
                m,
                &["profiles", "spdk-volume", "roles", "owner", "env"],
                parsed(r#"{"CLIENT": "0"}"#),
            )
        },
        "env",
    ),
    (
        |m| {
            let profile = node(m, &["profiles", "spdk-volume"]).clone();
            set(m, &["profiles", "late"], profile);
        },
        "follows the kill profile",
    ),
    (
        |m| {
            set(
                m,
                &[
                    "profiles",
                    "host-pair-two-owners-sigkill",
                    "roles",
                    "owner-a",
                    "kill",
                ],
                parsed("true"),
            )
        },
        "kill",
    ),
    (
        |m| {
            set(
                m,
                &[
                    "profiles",
                    "host-pair-two-owners-sigkill",
                    "roles",
                    "owner-a",
                    "kill",
                ],
                Value::Float(f64::INFINITY),
            )
        },
        "kill",
    ),
    (
        |m| {
            let cases = [
                "profiles",
                "host-pair-two-owners-sigkill",
                "roles",
                "owner-a",
                "cases",
            ];
            let mut case = node(m, &[&cases[..], &["0"]].concat()).clone();
            set(&mut case, &["id"], parsed("\"net::other\""));
            match node(m, &cases) {
                Value::Array(items) => items.push(case),
                other => panic!("an array, not {other:?}"),
            }
        },
        "kill role runs one case",
    ),
    (
        |m| removed(m, &["profiles", "host-pair-two-owners-sigkill", "evidence"]),
        "evidence",
    ),
    (
        |m| {
            set(
                m,
                &["profiles", "host-pair", "conjunction"],
                parsed(r#"["client:pressure"]"#),
            )
        },
        "conjunction",
    ),
    (
        |m| {
            set(
                m,
                &["profiles", "host-pair", "conjunction"],
                parsed(r#"[["reader:pressure"]]"#),
            )
        },
        "conjunction",
    ),
    (
        |m| set(m, &["profiles", "host-pair", "conjunction"], parsed("[[]]")),
        "conjunction",
    ),
    (
        |m| {
            set(
                m,
                &["profiles", "spdk-volume", "roles", "owner", "env"],
                parsed(r#"{"KESTRIKE_CLIENT": 0}"#),
            )
        },
        "env",
    ),
    (
        |m| {
            set(
                m,
                &[
                    "profiles",
                    "host-pair-put",
                    "roles",
                    "reader",
                    "env",
                    "KESTRIKE_CLIENT",
                ],
                parsed("\"0\""),
            )
        },
        "one client index for two roles",
    ),
    (
        |m| {
            let cases = ["profiles", "spdk-volume-stop", "roles", "owner", "cases"];
            let case = node(m, &[&cases[..], &["0"]].concat()).clone();
            match node(m, &cases) {
                Value::Array(items) => items.push(case),
                other => panic!("an array, not {other:?}"),
            }
        },
        "names a case twice",
    ),
    (|m| set(m, &["extra"], parsed("{}")), "top-level keys"),
    (
        |m| set(m, &["qualification"], parsed("[]")),
        "top-level keys",
    ),
    (|m| removed(m, &["version"]), "top-level keys"),
];

fn uncovered() -> String {
    let row = array(DOCUMENT.get("process_rows"))
        .iter()
        .map(|row| object(Some(row)))
        .find(|row| string(row.get("name")) == "a registry the profiles do not cover")
        .expect("the document holds the uncovered registry's row");
    let out = string(object(row.get("result")).get("out"));
    out.strip_prefix("spdk-volume/owner: not credited: ")
        .and_then(|rest| rest.strip_suffix('\n'))
        .expect("the row's line names its sentence")
        .to_owned()
}

#[test]
fn a_malformed_manifest_or_uncovered_registry_row_is_rejected() {
    let mut wrong = Vec::new();
    let state = State::new(supported());
    for (at, (edit, reason)) in MALFORMED.iter().enumerate() {
        let mut manifest = base();
        edit(&mut manifest);
        write(&state, &manifest);
        let ended = state.role(&lane_arguments("spdk-volume", "owner"), &[]);
        if ended.code != Some(2) || !ended.out.contains(reason) {
            wrong.push(format!(
                "edit {at}: {:?} {:?}{:?}, not {reason:?}",
                ended.code, ended.out, ended.err
            ));
        }
        if !state.calls().is_empty()
            || !state.run_directories().is_empty()
            || state.path.join("registry.seen").exists()
        {
            wrong.push(format!("edit {at}: a stage behind the making ran"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let (retries, reason) = MALFORMED[0];
    let mut manifest = base();
    retries(&mut manifest);
    write(&state, &manifest);
    let ended = state.role(&lane_arguments("spdk-volume", "nobody"), &[]);
    assert_eq!(ended.code, Some(2), "{}{}", ended.out, ended.err);
    assert!(
        ended.out.contains(reason) && !ended.out.contains("no role"),
        "the manifest's check comes ahead of the role's lookup: {}",
        ended.out
    );
    state.untouched();
    let state = State::new(supported());
    let mut manifest = base();
    removed(&mut manifest, &["profiles", "prerequisites"]);
    write(&state, &manifest);
    let uncovered = uncovered();
    assert!(
        uncovered.contains("hardware-privileged registry rows differ"),
        "{uncovered}"
    );
    fs::write(state.path.join("registry.refused"), &uncovered).expect("the answer is written");
    let ended = state.role(&lane_arguments("spdk-volume", "owner"), &[]);
    assert_eq!(ended.code, Some(2), "{}{}", ended.out, ended.err);
    assert_eq!(
        ended.out,
        format!("spdk-volume/owner: not credited: {uncovered}\n")
    );
    let seen =
        fs::read_to_string(state.path.join("registry.seen")).expect("the check saw the profiles");
    let seen = json::parse(&seen).expect("the seen profiles are JSON");
    assert_eq!(
        &seen,
        node(&mut manifest, &["profiles"]),
        "the check takes the manifest's profiles"
    );
    assert!(object(Some(&seen)).get("prerequisites").is_none());
    assert_eq!(state.calls(), Vec::<String>::new(), "no stand-in runs");
    assert!(
        state.run_directories().is_empty(),
        "a refused registry makes no run directory"
    );
    let profiles = node(&mut manifest, &["profiles"]).clone();
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let arguments = ["--profile", "spdk-volume", "--manifest"].map(std::ffi::OsString::from);
    let mut arguments = arguments.to_vec();
    arguments.push(state.path.join("manifest.json").into_os_string());
    arguments.push(state.path.join("absent.json").into_os_string());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = judge(
        &top,
        &arguments,
        |given: &Value| {
            assert_eq!(given, &profiles, "judge takes the manifest's profiles");
            Err(uncovered.clone())
        },
        || Ok::<_, String>("revision".to_owned()),
        &mut out,
        &mut err,
    )
    .expect("the judgment writes its line");
    let out = String::from_utf8(out).expect("the line is UTF-8");
    assert_eq!(
        code, 2,
        "judge applies the registry check before reading any receipt: {out}"
    );
    assert_eq!(out, format!("rejected input: {uncovered}\n"));
}

fn clean_supported() -> Object {
    let mut row = supported().clone();
    row.insert("tree", Value::String(Text::from("clean")));
    row
}

#[test]
fn a_role_whose_build_succeeds_ends_uncredited_with_no_case_run() {
    let state = State::new(&clean_supported());
    let ended = state.role(&lane_arguments("spdk-volume", "owner"), &[]);
    assert_eq!(ended.code, Some(1), "{}{}", ended.out, ended.err);
    assert_eq!(
        ended.out,
        "spdk-volume/owner: not credited: no case of spdk-volume/owner ran: this library does not run a \
         role's cases yet\n"
    );
    let section = receipt_section(&state, &ended.err);
    let executable = object(section.get("executable"));
    let fake = state.path.join("pkg/kestrike-fake");
    assert_eq!(
        string(executable.get("path")),
        fake.to_str().expect("the state is UTF-8")
    );
    let bytes = fs::read(&fake).expect("the executable reads");
    assert_eq!(
        string(executable.get("sha256")),
        kestrike_tools::python::hexdigest(&bytes)
    );
    assert_eq!(section.get("credited"), Some(&Value::Bool(false)));
    assert_eq!(section.get("cases"), Some(&Value::Array(Vec::new())));
    let ends: Vec<String> = state
        .events("ep-1")
        .iter()
        .map(|event| json::text(&Value::Object(event.clone())))
        .collect();
    assert_eq!(ends.len(), 1, "{ends:?}");
    assert!(
        ends[0].contains("\"kind\":\"end\"") && ends[0].contains("\"status\":1"),
        "{ends:?}"
    );
}

#[test]
fn a_host_fact_the_lane_does_not_handle_ends_the_role_with_one_line_and_no_event() {
    let state = State::new(&clean_supported());
    fs::write(state.path.join("proc/meminfo"), "Hugepagesize 2048 kB\n")
        .expect("meminfo is written");
    let ended = state.role(&lane_arguments("spdk-volume", "owner"), &[]);
    assert_eq!(ended.code, Some(1), "{}{}", ended.out, ended.err);
    assert_eq!(ended.out, "");
    assert_eq!(
        ended.err,
        "hardware-lane: hugepage_size: the first Hugepagesize line of meminfo holds no colon: \
         'Hugepagesize 2048 kB'\n"
    );
    assert!(
        state.events("ep-1").is_empty(),
        "the role appends no end event"
    );
    let control = State::new(&clean_supported());
    let ended = control.role(&lane_arguments("spdk-volume", "owner"), &[]);
    assert_eq!(ended.code, Some(1), "{}{}", ended.out, ended.err);
    assert_eq!(
        control.events("ep-1").len(),
        1,
        "with a readable meminfo the role appends its end"
    );
    let receipt = |state: &State| {
        let run = state
            .path
            .join("artifacts/ci-7-1-hardware-spdk-volume-owner");
        assert!(run.is_dir(), "the run directory is made");
        run.join("receipt.json").exists()
    };
    assert!(!receipt(&state), "the role writes no receipt");
    assert!(
        receipt(&control),
        "with a readable meminfo the role writes its receipt"
    );
}

#[test]
fn an_artifacts_path_in_a_link_loop_ends_the_role_with_one_line_and_no_event() {
    let state = State::new(&clean_supported());
    std::os::unix::fs::symlink("loop", state.path.join("loop")).expect("the loop is made");
    let mut arguments = lane_arguments("spdk-volume", "owner");
    arguments.extend(["--artifacts", "<state>/loop"].map(str::to_owned));
    let ended = state.role(&arguments, &[]);
    assert_eq!(ended.code, Some(1), "{}{}", ended.out, ended.err);
    assert_eq!(ended.out, "");
    assert_eq!(
        ended.err,
        state.marked("hardware-lane: symlink loop from <state>/loop\n")
    );
    assert!(
        state.events("ep-1").is_empty(),
        "the role appends no end event"
    );
    let control = State::new(&clean_supported());
    let ended = control.role(&arguments, &[]);
    assert_eq!(ended.code, Some(1), "{}{}", ended.out, ended.err);
    assert_eq!(
        control.events("ep-1").len(),
        1,
        "with no loop at the path the role appends its end"
    );
}

#[test]
fn a_host_fact_the_lane_handles_is_the_first_failure_with_exit_2() {
    let state = State::new(&clean_supported());
    let mut manifest = base();
    set(
        &mut manifest,
        &[
            "platforms",
            "x86_64-nitro-ebs",
            "envelope",
            "devices",
            "0000:00:1f.\0",
        ],
        parsed("\"0x1d0f:0x8061\""),
    );
    write(&state, &manifest);
    let ended = state.role(&lane_arguments("spdk-volume", "owner"), &[]);
    assert_eq!(ended.code, Some(2), "{}{}", ended.out, ended.err);
    let failure = "devices: the name '0000:00:1f.\\x00' names no path";
    assert_eq!(
        ended.out,
        format!("spdk-volume/owner: not credited: {failure}\n")
    );
    let section = receipt_section(&state, &ended.err);
    assert_eq!(string(section.get("first_failure")), failure);
    assert_eq!(section.get("credited"), Some(&Value::Bool(false)));
    let mut members: Vec<String> = section.iter().map(|(key, _)| key.to_string()).collect();
    members.sort();
    assert_eq!(
        members,
        [
            "attempts_allowed",
            "cases",
            "credited",
            "environment_file",
            "episode",
            "first_failure",
            "manifest_sha256",
            "profile",
            "retries",
            "role"
        ],
        "the receipt holds the making's ten members alone"
    );
    assert_eq!(end_statuses(&state), ["2"]);
    assert_eq!(state.calls(), Vec::<String>::new(), "no stand-in runs");
}

fn end_statuses(state: &State) -> Vec<String> {
    state
        .events("ep-1")
        .iter()
        .map(|event| json::text(event.get("status").expect("an end holds its status")))
        .collect()
}

#[test]
fn a_cpuinfo_that_is_no_utf_8_ends_the_role_ahead_of_its_run_directory() {
    let state = State::new(&clean_supported());
    fs::write(state.path.join("proc/cpuinfo"), b"model name\t: \xff\n")
        .expect("cpuinfo is written");
    let ended = state.role(&lane_arguments("spdk-volume", "owner"), &[]);
    assert_eq!(ended.code, Some(2), "{}{}", ended.out, ended.err);
    assert_eq!(
        ended.out,
        "spdk-volume/owner: not credited: UnicodeDecodeError: 'utf-8' codec can't decode byte 0xff in \
         position 13: invalid start byte\n"
    );
    assert_eq!(ended.err, "");
    assert_eq!(end_statuses(&state), ["2"]);
    assert!(
        !state.path.join("artifacts").exists(),
        "no run directory is made"
    );
    assert_eq!(state.calls(), Vec::<String>::new(), "no stand-in runs");
    assert!(
        state.path.join("registry.seen").exists(),
        "the registry check ran ahead of the run's steps"
    );
}

#[test]
fn an_artifacts_directory_under_a_file_is_the_first_failure_with_exit_2() {
    let state = State::new(&clean_supported());
    let mut arguments = lane_arguments("spdk-volume", "owner");
    arguments.extend(["--artifacts", "<state>/replay.json/x"].map(str::to_owned));
    let ended = state.role(&arguments, &[]);
    assert_eq!(ended.code, Some(2), "{}{}", ended.out, ended.err);
    assert_eq!(
        ended.out,
        state.marked(
            "spdk-volume/owner: not credited: open: the run directory \
             <state>/replay.json/x/ci-7-1-hardware-spdk-volume-owner cannot be made: Not a directory (os \
             error 20)\n"
        )
    );
    assert_eq!(ended.err, "", "no receipt is named");
    assert_eq!(end_statuses(&state), ["2"]);
}

#[test]
fn a_cargo_that_cannot_start_is_the_first_failure_with_exit_2() {
    let state = State::new(&clean_supported());
    let mut arguments = lane_arguments("spdk-volume", "owner");
    arguments.extend(["--cargo", "<state>/absent-cargo"].map(str::to_owned));
    let ended = state.role(&arguments, &[]);
    assert_eq!(ended.code, Some(2), "{}{}", ended.out, ended.err);
    assert_eq!(
        ended.out,
        state.marked(
            "spdk-volume/owner: not credited: metadata: <state>/absent-cargo cannot start: No such file \
             or directory (os error 2)\n"
        )
    );
    let section = receipt_section(&state, &ended.err);
    for member in ["revision", "host", "dirty", "platform"] {
        assert!(section.get(member).is_some(), "the receipt holds {member}");
    }
    for member in ["toolchain", "dependencies", "executable"] {
        assert!(
            section.get(member).is_none(),
            "the receipt holds no {member}"
        );
    }
    assert_eq!(section.get("credited"), Some(&Value::Bool(false)));
    assert_eq!(end_statuses(&state), ["2"]);
}

#[test]
fn the_run_record_loses_each_kestrike_name_and_the_receipt_keeps_the_build_names() {
    let mut arguments: Vec<String> = lane_arguments("spdk-volume", "owner");
    let at = arguments
        .iter()
        .position(|argument| argument == "--run-id")
        .expect("the run id");
    arguments.drain(at..at + 2);
    let at = arguments
        .iter()
        .position(|argument| argument == "x86_64-nitro-ebs")
        .expect("the row");
    arguments[at] = "aarch64-r8gb-8xlarge-ebs".to_owned();
    let state = State::new(&clean_supported());
    let mut job = vec![
        ("GITHUB_JOB".to_owned(), "lane".to_owned()),
        ("CARGO_TERM_COLOR".to_owned(), "never".to_owned()),
    ];
    let built = [
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_BUILD_TARGET",
        "CARGO_PROFILE_DEV_OPT_LEVEL",
        "CARGO_PROFILE_DEV_DEBUG",
        "RUSTC",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "SPDK_PKG_CONFIG_PATH",
    ];
    job.extend(
        built
            .iter()
            .map(|name| (name.to_string(), format!("value-of-{name}"))),
    );
    let wall = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the clock reads past 1970")
            .as_secs()
    };
    let before = wall();
    let ended = state.role(&arguments, &job);
    let after = wall();
    assert_eq!(ended.code, Some(1), "{}{}", ended.out, ended.err);
    let section = receipt_section(&state, &ended.err);
    let mut wanted = Object::new();
    let mut sorted = built;
    sorted.sort_unstable();
    for name in sorted {
        wanted.insert(name, Value::String(Text::from(format!("value-of-{name}"))));
    }
    assert_eq!(
        section.get("build_environment"),
        Some(&Value::Object(wanted)),
        "the receipt keeps each of the nine build names and no other"
    );
    let receipt = ended
        .err
        .strip_prefix("receipt: ")
        .and_then(|rest| rest.strip_suffix('\n'))
        .expect("the run names its receipt");
    let run = std::path::Path::new(receipt)
        .parent()
        .expect("the run directory");
    let name = run
        .file_name()
        .expect("the run's name")
        .to_string_lossy()
        .into_owned();
    let middle = name
        .strip_prefix("local-")
        .and_then(|rest| rest.strip_suffix("-1-hardware-spdk-volume-owner"))
        .expect("the fallback run id names the run directory");
    let (seconds, pid) = middle.split_once('-').expect("seconds and a process id");
    let seconds: u64 = seconds.parse().expect("the seconds are a number");
    assert!(
        (before..=after).contains(&seconds),
        "{name}: the seconds stand between {before} and {after}"
    );
    let role = fs::read_to_string(state.path.join("role.pid")).expect("the role's id reads");
    assert_eq!(pid, role.trim(), "{name}: the process id is the role's");
    let artifact = fs::read_to_string(run.join("artifact.json")).expect("the record reads");
    let artifact = json::parse(&artifact).expect("the record is JSON");
    let record = object(Some(&artifact));
    let environment = object(record.get("environment"));
    let mut names: Vec<String> = environment
        .iter()
        .map(|(name, _)| name.to_string())
        .collect();
    names.sort();
    let mut recorded: Vec<String> = built.iter().map(|name| name.to_string()).collect();
    recorded.push("GITHUB_JOB".to_owned());
    recorded.sort();
    assert_eq!(
        names, recorded,
        "the saved record keeps the recorded names and no KESTRIKE_ name"
    );
    let host = object(record.get("host"));
    assert_eq!(
        string(host.get("uname")),
        "Linux test-node 6.12.0-test #1 SMP test aarch64 aarch64"
    );
    assert_eq!(
        string(host.get("cpu")),
        "CPU implementer 0x41, CPU part 0xd4f"
    );
}

#[test]
fn the_help_is_written_to_standard_output_with_exit_0() {
    let state = State::new(supported());
    let arguments = ["-h", "--observer", "<state>/observer"].map(str::to_owned);
    let ended = state.role(&arguments, &[]);
    assert_eq!(ended.code, Some(0), "{}{}", ended.out, ended.err);
    assert!(
        ended.out.starts_with("usage: hardware-lane.py run [-h]"),
        "{}",
        ended.out
    );
    assert!(
        ended.out.contains("optional arguments:\n  -h, --help"),
        "{}",
        ended.out
    );
    assert_eq!(ended.err, "");
    assert!(
        !state.path.join("observer").exists(),
        "no event is appended"
    );
}

fn with_nul(spelled: &str, extra: &[&str]) -> (State, super::fixture::Ended) {
    let state = State::new(supported());
    std::os::unix::fs::symlink("loop", state.path.join("loop")).expect("the link is made");
    let nul = [(NUL.to_owned(), spelled.to_owned())];
    let mut arguments = lane_arguments("spdk-volume", "owner");
    arguments.extend(extra.iter().map(|argument| argument.to_string()));
    let ended = state.role(&arguments, &nul);
    (state, ended)
}

#[test]
fn an_artifacts_path_that_holds_a_nul_is_rejected_where_the_resolve_reaches_it() {
    for spelled in ["x%00y/../a", "<state>/loop/x%00y", "<state>/x%00y/loop"] {
        let (state, ended) = with_nul(spelled, &[]);
        assert_eq!(ended.code, Some(2), "{spelled}: {}{}", ended.out, ended.err);
        assert_eq!(
            ended.out, "rejected input: ValueError: embedded null byte\n",
            "{spelled}"
        );
        assert_eq!(end_statuses(&state), ["2"], "{spelled}");
        state.untouched();
        assert!(
            !state.path.join("tree/a").exists(),
            "no directory is made under the resolved tail"
        );
    }
    let (state, ended) = with_nul("<state>/loop/x%00y/..", &[]);
    assert_eq!(ended.code, Some(1), "{}{}", ended.out, ended.err);
    assert_eq!(ended.out, "");
    assert_eq!(
        ended.err,
        state.marked("hardware-lane: symlink loop from <state>/loop\n"),
        "a loop ahead of the NUL ends the walk, and the normalized path still loops"
    );
    assert!(state.events("ep-1").is_empty(), "no end event is appended");
    state.untouched();
    let (state, ended) = with_nul("<state>/loop/x%00y/../../b", &[]);
    assert_eq!(ended.code, Some(1), "{}{}", ended.out, ended.err);
    assert!(
        state.path.join("registry.seen").exists(),
        "a NUL that the walk never reaches and normalization drops passes"
    );
    let runs: Vec<_> = fs::read_dir(state.path.join("b"))
        .expect("the run's root is the normalized path")
        .map(|entry| entry.expect("the root lists").file_name())
        .collect();
    assert_eq!(runs, ["ci-7-1-hardware-spdk-volume-owner"]);
    let state = State::new(supported());
    let manifest = [(
        super::fixture::NUL_MANIFEST.to_owned(),
        "<state>/manifest%00.json".to_owned(),
    )];
    let ended = state.role(&lane_arguments("spdk-volume", "owner"), &manifest);
    assert_eq!(ended.code, Some(2), "{}{}", ended.out, ended.err);
    assert_eq!(
        ended.out, "rejected input: ValueError: embedded null byte\n",
        "a manifest path with a NUL takes the script's sentence"
    );
    assert_eq!(end_statuses(&state), ["2"]);
    state.untouched();
    let (state, ended) = with_nul("x%00y/../a", &["--environment", "owner.env"]);
    assert_eq!(ended.code, Some(2), "{}{}", ended.out, ended.err);
    assert_eq!(
        ended.out, "rejected input: role environment owner.env is not an absolute path\n",
        "the environment file's refusal comes ahead of the artifacts path's"
    );
    state.untouched();
    let control = State::new(supported());
    let ended = control.role(&lane_arguments("spdk-volume", "owner"), &[]);
    assert_eq!(ended.code, Some(1), "{}{}", ended.out, ended.err);
    assert!(
        control.path.join("registry.seen").exists(),
        "with no NUL the registry check is called"
    );
}

#[test]
fn a_failed_save_behind_an_uncredited_role_exits_2_and_keeps_the_event_s_status() {
    let mut row = supported().clone();
    let mut version = object(object(DOCUMENT.get("replay")).get("version")).clone();
    version.insert("block_receipt", Value::Bool(true));
    let mut replay = Object::new();
    replay.insert("version", Value::Object(version));
    row.insert("replay", Value::Object(replay));
    let state = State::new(&row);
    let ended = state.role(&lane_arguments("spdk-volume", "owner"), &[]);
    assert_eq!(ended.code, Some(2), "{}{}", ended.out, ended.err);
    assert!(
        ended
            .out
            .starts_with("rejected input: receipt.json could not be written (")
            && ended.out.lines().count() == 1,
        "{}",
        ended.out
    );
    assert_eq!(ended.err, "", "no receipt is named");
    assert_eq!(
        end_statuses(&state),
        ["1"],
        "the event keeps the uncredited code"
    );
    let runs = state.run_directories();
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert!(
        !runs[0].join("receipt.json").is_file(),
        "no receipt is written"
    );
}

#[test]
fn the_build_s_children_take_the_process_s_environment_and_the_file_alone_supplies_the_role() {
    let state = State::new(&clean_supported());
    fs::write(state.path.join("owner.env"), "KESTRIKE_MAPPINGS=/file\n")
        .expect("the file is written");
    let mut arguments = lane_arguments("spdk-volume", "owner");
    arguments.extend(["--environment", "<state>/owner.env"].map(str::to_owned));
    let process = [("KESTRIKE_MAPPINGS".to_owned(), "/process".to_owned())];
    let ended = state.role(&arguments, &process);
    assert_eq!(ended.code, Some(1), "{}{}", ended.out, ended.err);
    for call in ["metadata", "rustc", "version", "build"] {
        assert_eq!(
            fs::read_to_string(state.path.join(format!("env.{call}")))
                .expect("the stand-in records its environment"),
            "/process",
            "{call} takes the process's value"
        );
    }
    let lacking = State::new(&clean_supported());
    fs::write(lacking.path.join("owner.env"), "KESTRIKE_OTHER=1\n").expect("the file is written");
    let ended = lacking.role(&arguments, &process);
    assert_eq!(ended.code, Some(2), "{}{}", ended.out, ended.err);
    assert_eq!(
        ended.out,
        lacking.marked(
            "rejected input: role environment <state>/owner.env lacks ['KESTRIKE_MAPPINGS'] for \
             spdk-volume/owner\n"
        ),
        "the process's value supplies no name the file lacks"
    );
    lacking.untouched();
}

#[test]
fn controller_seconds_spelled_as_float_reads_them_pass_the_options() {
    let state = State::new(supported());
    let with = |seconds: &str| {
        let mut arguments = lane_arguments("spdk-volume", "owner");
        arguments.push(format!("--controller-seconds={seconds}"));
        state.role(&arguments, &[])
    };
    for spelled in ["1_0", "\u{0661}\u{0660}"] {
        let ended = with(spelled);
        assert_eq!(ended.code, Some(1), "{spelled}: {}{}", ended.out, ended.err);
        assert!(
            ended.out.starts_with("spdk-volume/owner: not credited: "),
            "{}",
            ended.out
        );
    }
    let ended = with("-1_0");
    assert_eq!(ended.code, Some(2), "{}{}", ended.out, ended.err);
    assert!(
        ended.err.ends_with(
            "hardware-lane.py run: error: argument --controller-seconds: '-1_0' is not a finite duration \
             of zero or more seconds\n"
        ),
        "{}",
        ended.err
    );
    let ended = with("1__0");
    assert_eq!(ended.code, Some(2), "{}{}", ended.out, ended.err);
    assert!(
        ended.err.ends_with(
            "hardware-lane.py run: error: argument --controller-seconds: invalid finite_seconds value: \
             '1__0'\n"
        ),
        "{}",
        ended.err
    );
}

#[test]
fn a_row_whose_name_stands_under_its_own_link_is_refused_before_anything_is_made() {
    let outside = crate::pre_push_checks::push::fresh(
        crate::scratch_support::scratch_root(),
        "hardware-run-outside-",
    );
    let mut row = supported().clone();
    let mut links = Object::new();
    links.insert(
        "a",
        Value::String(Text::from(outside.to_str().expect("the path is UTF-8"))),
    );
    links.insert("a/b", Value::String(Text::from("x")));
    row.insert("links", Value::Object(links));
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| State::new(&row)));
    let listed: Vec<_> = fs::read_dir(&outside)
        .expect("the outside directory lists")
        .collect();
    fs::remove_dir_all(&outside).expect("the outside directory is removed");
    let Err(refusal) = made else {
        panic!("the row is refused");
    };
    let message = refusal
        .downcast_ref::<String>()
        .cloned()
        .unwrap_or_default();
    assert!(
        message.contains("the row's name \"a/b\" stands under its link \"a\""),
        "{message}"
    );
    assert!(listed.is_empty(), "nothing is made through the link");
}
