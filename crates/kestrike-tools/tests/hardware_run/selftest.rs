use std::fs;

use kestrike_tools::hardware_lane::judge;
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::text::Text;

use super::fixture::{DOCUMENT, State, array, edited, object, string};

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

fn receipt_section(err: &str) -> Object {
    let path = err
        .strip_prefix("receipt: ")
        .and_then(|rest| rest.strip_suffix('\n'))
        .expect("the run names its receipt");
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
    let section = receipt_section(&ended.err);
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

const UNCOVERED: &str = "the profiles and the hardware-privileged registry rows differ: \
                         ['storage::init::tests::native_a_second_allowed_node_takes_a_moved_page']";

#[test]
fn a_malformed_manifest_or_uncovered_registry_row_is_rejected() {
    let mut wrong = Vec::new();
    for (at, (edit, reason)) in MALFORMED.iter().enumerate() {
        let state = State::new(supported());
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
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let state = State::new(supported());
    let mut manifest = base();
    removed(&mut manifest, &["profiles", "prerequisites"]);
    write(&state, &manifest);
    fs::write(state.path.join("registry.refused"), UNCOVERED).expect("the answer is written");
    let ended = state.role(&lane_arguments("spdk-volume", "owner"), &[]);
    assert_eq!(ended.code, Some(2), "{}{}", ended.out, ended.err);
    assert!(
        ended
            .out
            .contains("hardware-privileged registry rows differ"),
        "{}",
        ended.out
    );
    let seen =
        fs::read_to_string(state.path.join("registry.seen")).expect("the check saw the profiles");
    let seen: Vec<&str> = seen.lines().collect();
    let Value::Object(profiles) = node(&mut manifest, &["profiles"]) else {
        panic!("the profiles are an object");
    };
    let written: Vec<String> = profiles.iter().map(|(name, _)| name.to_string()).collect();
    assert_eq!(seen, written, "the check takes the manifest's profiles");
    assert!(
        !seen.contains(&"prerequisites") && seen.contains(&"spdk-volume"),
        "{seen:?}"
    );
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let arguments = ["--profile", "spdk-volume", "--manifest"].map(std::ffi::OsString::from);
    let mut arguments = arguments.to_vec();
    arguments.push(state.path.join("manifest.json").into_os_string());
    arguments.push(state.path.join("absent.json").into_os_string());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = judge(
        &top,
        &arguments,
        |_| Err(UNCOVERED),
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
    assert!(
        out.contains("hardware-privileged registry rows differ"),
        "{out}"
    );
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
    let section = receipt_section(&ended.err);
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
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!(
            "skipped under the superuser, for whom the status of an entry in a closed directory reads"
        );
        return;
    }
    let state = State::new(&clean_supported());
    let kernel = state.path.join("sys/kernel");
    fs::create_dir(&kernel).expect("the directory is made");
    fs::set_permissions(&kernel, fs::Permissions::from_mode(0o000)).expect("the mode is set");
    let ended = state.role(&lane_arguments("spdk-volume", "owner"), &[]);
    fs::set_permissions(&kernel, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    assert_eq!(ended.code, Some(2), "{}{}", ended.out, ended.err);
    let failure = state.marked(
        "iommu_groups: the status of <state>/sys/kernel/iommu_groups cannot be read: Permission denied (os error 13)",
    );
    assert_eq!(
        ended.out,
        format!("spdk-volume/owner: not credited: {failure}\n")
    );
    let section = receipt_section(&ended.err);
    assert_eq!(string(section.get("first_failure")), failure);
    assert_eq!(section.get("credited"), Some(&Value::Bool(false)));
    assert!(section.get("host").is_none(), "the receipt holds no host");
    let ends: Vec<String> = state
        .events("ep-1")
        .iter()
        .map(|event| json::text(event.get("status").expect("an end holds its status")))
        .collect();
    assert_eq!(ends, ["2"]);
}
