use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::shell;
use kestrike_tools::text::Text;

use super::{
    SCRIPT, checkout, commands, env_dump, exists, integer, items, made, member, parsed, read_file,
    string, written,
};
use crate::pre_push_checks::push::{Run, top};
use crate::restart::{bounded, executable};
use crate::rust_lane::Lane;
use crate::rust_lane::cancel::cancel;

const LIMIT: Duration = Duration::from_secs(120);

/// A row of the worker bound's case: the profile, the variables the row sets and the worker count
/// the batch's argv names.
type Row<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str);

const KANI: &str = "0.68.0";

const BANNER: &str = "#!/usr/bin/env bash\necho 'Kani Rust Verifier 0.68.0 (cargo plugin)'\n";

/// `kani_toolchain` creates a Kani cache under the `Lane`'s home in the layout the lane script's
/// `kani_toolchain` reuses, and returns the environment each lane of the case starts in.
fn kani_toolchain(lane: &Lane) -> Vec<(&'static str, OsString)> {
    let root = lane.path(&format!("home/.cache/kestrike-kani/{KANI}"));
    made(&root.join("bin"));
    executable(&root.join("bin/cargo-kani"), BANNER);
    let bundle = root.join(format!("home/kani-{KANI}"));
    made(&bundle.join("bin"));
    for name in ["kani-compiler", "kani-driver", "cbmc"] {
        written(&bundle.join("bin").join(name), format!("{name}\n"));
    }
    written(
        &bundle.join("rust-toolchain-version"),
        "nightly-2026-08-21-x86_64-unknown-linux-gnu",
    );
    let toolchain =
        lane.path("home/.rustup/toolchains/nightly-2026-08-21-x86_64-unknown-linux-gnu");
    made(&toolchain.join("bin"));
    executable(&toolchain.join("bin/cargo"), "#!/usr/bin/env bash\n");
    symlink(&toolchain, bundle.join("toolchain")).expect("the toolchain link is made");
    written(&root.join("home/complete"), "");
    vec![
        ("HOME", lane.path("home").into_os_string()),
        ("KANI", OsString::from(KANI)),
        ("KANI_PROFILE", OsString::from("pr")),
    ]
}

fn borrowed<'e>(env: &'e [(&'static str, OsString)]) -> Vec<(&'static str, &'e OsStr)> {
    env.iter()
        .map(|(name, value)| (*name, value.as_os_str()))
        .collect()
}

fn kani_lane(
    lane: &Lane,
    cwd: &Path,
    words: &[&str],
    env: &[(&str, &OsStr)],
    removed: &[&str],
) -> Run {
    let mut command = lane.lane(cwd, Path::new(SCRIPT), words);
    for name in removed {
        command.env_remove(name);
    }
    command.envs(env.iter().copied());
    lane.run_within(command, LIMIT)
}

fn run_file(lane: &Lane, text: &str) -> std::path::PathBuf {
    let run = lane.path("run");
    written(&run, text);
    run
}

#[test]
fn cancelled_kani_step_leaves_no_process() {
    let lane = Lane::new();
    let env = kani_toolchain(&lane);
    let left = cancel(
        &lane,
        "kani",
        commands().get("kani"),
        top(),
        &borrowed(&env),
    );
    assert_eq!(left, Vec::new());
    assert_eq!(lane.read("evidence/exit.txt"), "143\n");
    let pins = lane.read("evidence/pins.txt");
    assert!(
        pins.contains("- Kani Rust Verifier 0.68.0 (cargo plugin); cargo-kani sha256 "),
        "{pins}"
    );
    assert_eq!(
        parsed(&lane.path("evidence/cargo-config.json")),
        Value::Object(Object::new()),
        "the lane recorded the cargo configuration"
    );
}

fn quoted(path: &Path) -> String {
    shell::join([&Text::from(path.display().to_string())]).to_string()
}

/// The bundle's `rust-toolchain-version` stands before `cargo kani setup` installs and links the
/// toolchain, so the lane reruns setup if either `complete` or the linked toolchain is missing.
#[test]
fn a_kani_setup_that_stopped_after_extracting_its_bundle_is_run_again() {
    for broken in ["complete", "toolchain"] {
        let lane = Lane::new();
        let env = kani_toolchain(&lane);
        let root = lane.path(&format!("home/.cache/kestrike-kani/{KANI}"));
        let log = lane.path("cargo-kani.log");
        executable(
            &root.join("bin/cargo-kani"),
            &format!(
                "#!/usr/bin/env bash\necho \"$*\" >> {}\necho 'Kani Rust Verifier 0.68.0 (cargo plugin)'\n",
                quoted(&log)
            ),
        );
        if broken == "complete" {
            fs::remove_file(root.join("home/complete")).expect("complete is removed");
        } else {
            fs::remove_dir_all(lane.path("home/.rustup")).expect("the toolchains are removed");
        }
        assert!(
            root.join(format!("home/kani-{KANI}/rust-toolchain-version"))
                .is_file()
        );
        let run = run_file(&lane, "installed\n");
        let mut env = borrowed(&env);
        env.push(("STUB_RUN", run.as_os_str()));
        let step = kani_lane(&lane, top(), &["kani", "pr"], &env, &[]);
        assert_eq!(step.code, Some(1), "{broken}: {}", step.stderr);
        assert!(
            read_file(&log).lines().any(|line| line == "setup"),
            "the install without {broken} was reused"
        );
        assert!(
            !exists(&root.join(format!("home/kani-{KANI}/bin/cbmc"))),
            "the incomplete bundle survived the new setup"
        );
    }
}

#[test]
fn a_cold_kani_provision_builds_cargo_kani_without_ambient_overrides() {
    let lane = Lane::new();
    let env = kani_toolchain(&lane);
    let root = lane.path(&format!("home/.cache/kestrike-kani/{KANI}"));
    fs::remove_file(root.join("home/complete")).expect("complete is removed");
    let run = run_file(&lane, "installed\n");
    let dump = lane.path("cargo-env-dump.txt");
    let ambient = [
        ("RUSTFLAGS", "--cfg x"),
        ("CARGO_ENCODED_RUSTFLAGS", "--cfg\x1fx"),
        ("RUSTC_WRAPPER", "sccache"),
        ("CARGO_PROFILE_RELEASE_OPT_LEVEL", "0"),
        ("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS", "--cfg x"),
    ];
    let mut env = borrowed(&env);
    env.extend(
        ambient
            .iter()
            .map(|(name, value)| (*name, OsStr::new(*value))),
    );
    env.push(("STUB_RUN", run.as_os_str()));
    env.push(("STUB_ENV_DUMP", dump.as_os_str()));
    let step = kani_lane(&lane, top(), &["kani", "pr"], &env, &[]);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let received = env_dump(&dump);
    let survived: Vec<&String> = received
        .keys()
        .filter(|name| ambient.iter().any(|(set, _)| set == name))
        .collect();
    assert_eq!(survived, Vec::<&String>::new());
}

#[test]
fn a_kani_deadline_is_a_positive_base_10_count() {
    let script = read_file(&checkout(SCRIPT));
    let (_, rest) = script
        .split_once("\nseconds_of() {")
        .expect("the lane script defines seconds_of");
    let body = rest.split_once("\n}\n").map_or(rest, |(body, _)| body);
    let rows: [(&str, Option<&str>); 13] = [
        ("45", Some("45")),
        ("6s", Some("6")),
        ("30m", Some("1800")),
        ("210m", Some("12600")),
        ("3h", Some("10800")),
        ("010m", Some("600")),
        ("08m", Some("480")),
        ("0", None),
        ("0m", None),
        ("1.5m", None),
        ("10d", None),
        ("1234567", None),
        ("", None),
    ];
    for (given, seconds) in rows {
        let mut command = Command::new("bash");
        command.args([
            "-c",
            &format!("seconds_of() {{{body}\n}}\nseconds_of \"$1\""),
            "-",
            given,
        ]);
        let ran = bounded(command, LIMIT);
        let printed = String::from_utf8(ran.stdout).expect("the output is UTF-8");
        let printed = printed.trim();
        assert_eq!(
            (
                ran.status.success(),
                (!printed.is_empty()).then_some(printed)
            ),
            (seconds.is_some(), seconds),
            "{given:?}"
        );
    }
}

fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn count(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

fn object(members: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn declared_cbmc() -> Vec<String> {
    items(member(
        &parsed(&checkout("verification/kani/expected.json")),
        "cbmc",
    ))
    .iter()
    .map(string)
    .collect()
}

fn argv_names(evidence: &Path) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(evidence)
        .unwrap_or_else(|error| panic!("{}: {error}", evidence.display()))
        .map(|entry| entry.expect("the entry is listed").file_name())
        .filter_map(|name| name.into_string().ok())
        .filter(|name| name.starts_with("kani") && name.ends_with(".argv"))
        .collect();
    found.sort();
    found
}

/// The case's fixture tree holds copies of the lane script and of the judges the Kani judge loads,
/// with a declaration of one harness of each profile, so the real Kani judge runs one batch per
/// profile under each worker bound.
#[test]
fn the_kani_run_keeps_to_the_per_job_worker_bound() {
    let lane = Lane::new();
    let toolchain = kani_toolchain(&lane);
    let fixture = lane.path("worker-fixture");
    made(&fixture.join("scripts"));
    for script in [
        "rust-lane.sh",
        "judge-kani.py",
        "judge-genmc.py",
        "judge-rc11.py",
        "judge-verus.py",
        "hit-gate.py",
    ] {
        fs::copy(
            checkout(&format!("scripts/{script}")),
            fixture.join("scripts").join(script),
        )
        .unwrap_or_else(|error| panic!("{script}: {error}"));
    }
    made(&fixture.join("crates/kestrike"));
    written(&fixture.join("Cargo.lock"), "");
    let cbmc = declared_cbmc();
    let (pr_case, scheduled_case) = ("fixture::pr_work", "fixture::scheduled_work");
    let declaration = object(vec![
        ("kani", text(KANI)),
        ("package", text("kestrike")),
        (
            "cbmc",
            Value::Array(cbmc.iter().map(|word| text(word)).collect()),
        ),
        ("sources", Value::Array(Vec::new())),
        (
            "singles",
            object(vec![(pr_case, count(1)), (scheduled_case, count(1))]),
        ),
        ("families", object(Vec::new())),
        (
            "compared",
            Value::Array(vec![text(pr_case), text(scheduled_case)]),
        ),
        ("argument_only", object(Vec::new())),
        ("pr", Value::Array(vec![text(pr_case)])),
        (
            "batch_budget",
            object(vec![("pr", count(2)), ("scheduled", count(2))]),
        ),
    ]);
    for (path, data) in [
        ("kani/expected.json", declaration),
        (
            "verus/expected.json",
            object(vec![("tests", Value::Array(Vec::new()))]),
        ),
        (
            "verus/inventory.json",
            object(vec![("rows", Value::Array(Vec::new()))]),
        ),
    ] {
        let file = fixture.join("verification").join(path);
        made(file.parent().expect("the file has a directory"));
        written(&file, json::line(&data));
    }
    let listing = lane.path("kani-list.json");
    let run = run_file(&lane, "stub Kani output\n");
    let evidence = lane.path("evidence");
    let dump = lane.path("kani-env-dump.txt");
    let mut base = borrowed(&toolchain);
    base.extend([
        ("RUNNER_TEMP", lane.dir().as_os_str()),
        ("STUB_RUN", run.as_os_str()),
        ("STUB_LISTING", listing.as_os_str()),
    ]);
    let removed = ["CARGO_BUILD_JOBS", "KANI_JOBS"];
    let rows: [Row<'_>; 14] = [
        ("pr", &[("CARGO_BUILD_JOBS", "4")], "2"),
        ("pr", &[], "2"),
        ("pr", &[("CARGO_BUILD_JOBS", "2")], "2"),
        ("pr", &[("CARGO_BUILD_JOBS", "4"), ("KANI_JOBS", "4")], "4"),
        ("pr", &[("CARGO_BUILD_JOBS", "4"), ("KANI_JOBS", "3")], "3"),
        ("pr", &[("MALLOC_ARENA_MAX", "8")], "2"),
        ("scheduled", &[("CARGO_BUILD_JOBS", "4")], "4"),
        ("scheduled", &[], "4"),
        ("scheduled", &[("CARGO_BUILD_JOBS", "8")], "4"),
        ("scheduled", &[("CARGO_BUILD_JOBS", "3")], "3"),
        ("scheduled", &[("CARGO_BUILD_JOBS", "2")], "2"),
        (
            "scheduled",
            &[("CARGO_BUILD_JOBS", "4"), ("KANI_JOBS", "4")],
            "4",
        ),
        (
            "scheduled",
            &[("CARGO_BUILD_JOBS", "4"), ("KANI_JOBS", "3")],
            "3",
        ),
        (
            "scheduled",
            &[("CARGO_BUILD_JOBS", "4"), ("KANI_JOBS", "2")],
            "2",
        ),
    ];
    for (profile, set, jobs) in rows {
        let row = format!("{profile} {set:?}");
        let harnesses = object(vec![(
            "standard-harnesses",
            object(vec![(
                "src/lib.rs",
                Value::Array(vec![text(pr_case), text(scheduled_case)]),
            )]),
        )]);
        fs::write(&listing, json::line(&harnesses)).expect("the listing is written");
        match fs::remove_file(&dump) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => panic!("{error}"),
            _ => {}
        }
        let mut env = base.clone();
        env.extend(set.iter().map(|(name, value)| (*name, OsStr::new(*value))));
        env.push(("STUB_ENV_DUMP", dump.as_os_str()));
        let step = kani_lane(&lane, &fixture, &["kani", profile], &env, &removed);
        assert_eq!(step.code, Some(1), "{row}: {}{}", step.stdout, step.stderr);
        assert_eq!(
            read_file(&evidence.join("kani.txt")),
            "stub Kani output\n",
            "{row}"
        );
        let record = parsed(&evidence.join("kani-run.json"));
        assert_eq!(member(&record, "complete"), &Value::Bool(true), "{row}");
        assert_eq!(integer(member(&record, "count")), 1, "{row}");
        let ran: Vec<String> = items(member(&items(member(&record, "runs"))[0], "harnesses"))
            .iter()
            .map(string)
            .collect();
        let expected: &[&str] = if profile == "pr" {
            &[pr_case]
        } else {
            &[pr_case, scheduled_case]
        };
        assert_eq!(ran, expected, "{row}");
        let argv = read_file(&evidence.join("kani.argv"));
        let argv: Vec<&str> = argv.lines().collect();
        let at = argv
            .iter()
            .position(|word| *word == "-j")
            .expect("the argv names -j");
        assert_eq!(argv.get(at + 1), Some(&jobs), "{row}: {argv:?}");
        assert_eq!(
            env_dump(&dump).get("MALLOC_ARENA_MAX").map(String::as_str),
            Some("2"),
            "{row}"
        );
        let at = argv
            .iter()
            .position(|word| *word == "--target-dir")
            .expect("the argv names --target-dir");
        let mut tail = vec!["-Z", "unstable-options", "--cbmc-args"];
        tail.extend(cbmc.iter().map(String::as_str));
        assert_eq!(argv.get(at + 2..), Some(tail.as_slice()), "{row}");
    }
    let refusals: [(&[(&str, &str)], &str); 3] = [
        (
            &[("CARGO_BUILD_JOBS", "4"), ("KANI_JOBS", "8")],
            "KANI_JOBS=8 exceeds the per-job worker bound CARGO_BUILD_JOBS=4",
        ),
        (
            &[("KANI_JOBS", "1")],
            "the Kani judge credits only a run of 2 or more workers",
        ),
        (
            &[("CARGO_BUILD_JOBS", "1")],
            "the Kani judge credits only a run of 2 or more workers",
        ),
    ];
    for (set, reason) in refusals {
        let mut env = base.clone();
        env.extend(set.iter().map(|(name, value)| (*name, OsStr::new(*value))));
        let step = kani_lane(&lane, &fixture, &["kani", "pr"], &env, &removed);
        assert_eq!(
            step.code,
            Some(1),
            "{set:?}: {}{}",
            step.stdout,
            step.stderr
        );
        assert!(
            read_file(&evidence.join("failure.txt")).contains(reason),
            "{set:?}"
        );
        assert_eq!(
            argv_names(&evidence),
            Vec::<String>::new(),
            "a refused worker count recorded a batch"
        );
    }
}

/// The stand-in `cargo` writes no export, so the judge refuses the comparison.
#[test]
fn the_comparison_lane_records_both_arms_and_hands_them_to_the_judge() {
    let lane = Lane::new();
    let toolchain = kani_toolchain(&lane);
    let run = run_file(&lane, "compared\n");
    let declared = parsed(&checkout("verification/kani/expected.json"));
    let names: Vec<String> = items(member(&declared, "compared"))
        .iter()
        .take(2)
        .map(string)
        .collect();
    let cbmc = declared_cbmc();
    let evidence = lane.path("evidence");
    let mut env = borrowed(&toolchain);
    env.extend([
        ("RUNNER_TEMP", lane.dir().as_os_str()),
        ("STUB_RUN", run.as_os_str()),
    ]);
    let removed = ["CARGO_BUILD_JOBS", "KANI_JOBS"];
    let mut words = vec!["kani-compare"];
    words.extend(names.iter().map(String::as_str));
    let mut first = env.clone();
    first.push(("CARGO_BUILD_JOBS", OsStr::new("4")));
    let step = kani_lane(&lane, top(), &words, &first, &removed);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let target = lane.path("kani-target").display().to_string();
    let mut head: Vec<String> = ["cargo", "kani", "-p", "kestrike", "--exact", "--harness"]
        .map(str::to_owned)
        .to_vec();
    head.push(names[0].clone());
    head.push("--harness".to_owned());
    head.push(names[1].clone());
    head.extend(
        [
            "-j",
            "2",
            "--output-format",
            "terse",
            "--target-dir",
            &target,
            "-Z",
            "unstable-options",
            "--export-json",
        ]
        .map(str::to_owned),
    );
    let arm = |name: &str| {
        read_file(&evidence.join(format!("compare-{name}.argv")))
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let mut without = head.clone();
    without.push(evidence.join("compare-without.json").display().to_string());
    assert_eq!(arm("without"), without);
    let mut under = head;
    under.push(evidence.join("compare-with.json").display().to_string());
    under.push("--cbmc-args".to_owned());
    under.extend(cbmc);
    assert_eq!(arm("with"), under);
    for name in ["without", "with"] {
        assert_eq!(
            read_file(&evidence.join(format!("compare-{name}.exit"))),
            "0\n"
        );
    }
    assert_eq!(read_file(&evidence.join("exit.txt")), "2\n");
    let failure = read_file(&evidence.join("failure.txt"));
    assert!(failure.contains("the comparison refused"), "{failure}");
    assert!(failure.contains("compare-without.json"), "{failure}");
    fs::remove_file(evidence.join("failure.txt")).expect("the failure is removed");
    let step = kani_lane(&lane, top(), &["kani-compare"], &env, &removed);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    assert!(
        read_file(&evidence.join("failure.txt"))
            .contains("usage: rust-lane.sh kani-compare HARNESS...")
    );
}

#[test]
fn the_kani_lane_clears_every_target_scoped_cargo_override() {
    let lane = Lane::new();
    let toolchain = kani_toolchain(&lane);
    let ambient = [
        ("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS", "--cfg x"),
        (
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER",
            "/elsewhere/ld",
        ),
        (
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER",
            "/elsewhere/run",
        ),
        ("CARGO_TARGET_DIR", "/elsewhere/target"),
        ("RUSTFLAGS", "--cfg x"),
        ("CARGO_ENCODED_RUSTFLAGS", "--cfg\x1fx"),
        ("CARGO_BUILD_RUSTFLAGS", "--cfg x"),
        ("CARGO_BUILD_TARGET", "aarch64-unknown-linux-gnu"),
        ("RUSTC_WRAPPER", "sccache"),
        ("CARGO_PROFILE_DEV_DEBUG_ASSERTIONS", "false"),
        ("CARGO_ALIAS_KANI", "run --bin fake"),
    ];
    let run = run_file(&lane, "listed\n");
    let dump = lane.path("cargo-env-dump.txt");
    let mut env = borrowed(&toolchain);
    env.extend(
        ambient
            .iter()
            .map(|(name, value)| (*name, OsStr::new(*value))),
    );
    env.extend([
        ("RUNNER_TEMP", lane.dir().as_os_str()),
        ("STUB_RUN", run.as_os_str()),
        ("STUB_ENV_DUMP", dump.as_os_str()),
    ]);
    let step = kani_lane(&lane, top(), &["kani", "pr"], &env, &[]);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    assert!(
        !step.stderr.contains("survived clearing"),
        "{}",
        step.stderr
    );
    let received = env_dump(&dump);
    assert_eq!(
        received.get("CARGO_TARGET_DIR").map(String::as_str),
        Some(
            lane.path("kani-target")
                .to_str()
                .expect("the scratch path is UTF-8")
        )
    );
    let survived: Vec<(&String, &String)> = received
        .iter()
        .filter(|(name, _)| *name != "CARGO_TARGET_DIR")
        .filter(|(name, _)| {
            ambient.iter().any(|(set, _)| set == name)
                || [
                    "RUSTC",
                    "CARGO_TARGET_",
                    "CARGO_PROFILE_",
                    "CARGO_BUILD_RUSTC",
                    "CARGO_ALIAS_",
                ]
                .iter()
                .any(|prefix| name.starts_with(prefix))
        })
        .collect();
    assert_eq!(survived, Vec::<(&String, &String)>::new());
}
