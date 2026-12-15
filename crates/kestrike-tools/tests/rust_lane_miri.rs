//! The replay record contains the corpus command and a command for the failing test or seed.

#![cfg(target_os = "linux")]

use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::process::Command;

use kestrike_tools::json::{Value, parse};
use kestrike_tools::selector::load_registry;
use regex::Regex;

use crate::plant_runner::roots::pinned_cargo;
use crate::pre_push_checks::push::{Run, top};
use crate::restart::{executable, shell_word};
use crate::rust_lane::{Lane, STUB_CARGO, cancelled_workflow_pins};
use crate::suite_with_selection::{member, texts};

const HEADER: &str =
    "     Running unittests src/lib.rs (/tmp/miri/debug/deps/kestrike-2d37337a438c04e5)";
const REPLAY: &str = "CARGO_ENCODED_RUSTFLAGS= MIRIFLAGS=";
const CARGO_MIRI: &str = "cargo +nightly-2026-07-27 miri test";
const EXACT: &str = "--locked -p kestrike --lib -- --exact";
const PROVENANCE: &str = "-Zmiri-permissive-provenance";

fn load(path: &str) -> Value {
    parse(&fs::read_to_string(top().join(path)).unwrap()).expect("JSON input")
}

fn items<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    let Some(Value::Array(values)) = member(value, key) else {
        panic!("{key} is an array");
    };
    values
}

fn property<'a>(value: &'a Value, key: &str) -> &'a str {
    let Some(Value::String(text)) = member(value, key) else {
        panic!("{key} is a string");
    };
    text.to_str().expect("UTF-8 property")
}

fn listing(names: &[String]) -> String {
    let mut lines = vec![HEADER.to_owned()];
    lines.extend(names.iter().map(|name| format!("{name}: test")));
    lines.push(format!("\n{} tests, 0 benchmarks\n", names.len()));
    lines.join("\n")
}

struct Corpus {
    tests: Vec<String>,
    ignored: Vec<String>,
    controls: Vec<(String, String)>,
}

impl Corpus {
    fn load(scope: &str) -> Self {
        let inventory = load("scripts/test-inventory.json");
        let miri = member(&inventory, "miri").expect("Miri inventory");
        let target = property(miri, "target");
        let registry = load_registry(
            &top().join("scripts/test-registry.json"),
            property(&inventory, "baseline"),
        )
        .expect("Miri test registry");
        Self {
            tests: texts(member(
                member(&inventory, scope).expect("Miri scope"),
                "tests",
            )),
            ignored: registry
                .rows()
                .iter()
                .map(|row| row.key())
                .filter(|key| key.cfg == "miri" && key.target == target)
                .map(|key| key.id.to_str().expect("UTF-8 test ID").to_owned())
                .collect(),
            controls: items(miri, "controls")
                .iter()
                .map(|row| {
                    (
                        property(row, "test").to_owned(),
                        property(row, "diagnostic").to_owned(),
                    )
                })
                .collect(),
        }
    }
}

fn stub(lane: &Lane, command: &mut Command, key: &str, text: &str) {
    let path = lane.path(key);
    lane.tree()
        .replace(Path::new(key), text.as_bytes())
        .unwrap();
    command.env(key, path);
}

fn configure_corpus(
    lane: &Lane,
    command: &mut Command,
    corpus: &Corpus,
    controls: bool,
    run: &str,
) {
    let mut listed = corpus.tests.clone();
    listed.extend(corpus.ignored.iter().cloned());
    if controls {
        listed.extend(corpus.controls.iter().map(|(name, _)| name.clone()));
    }
    stub(lane, command, "STUB_LIST", &listing(&listed));
    stub(lane, command, "STUB_IGNORED", &listing(&corpus.ignored));
    stub(lane, command, "STUB_RUN", run);
}

/// Call `provision` once per lane; each [`scoped`] command then runs in the same scratch tree.
fn provision(lane: &Lane) {
    lane.tree().make_directory(OsStr::new("home")).unwrap();
    for relative in [
        "Cargo.lock",
        "scripts/rust-lane.sh",
        "scripts/test-inventory.json",
        "scripts/test-registry.json",
        "verification/obligations.json",
    ] {
        let bytes = fs::read(top().join(relative)).unwrap();
        let (directory, name) = lane.tree().parent(Path::new(relative), true).unwrap();
        directory.create(&name, &bytes).unwrap();
    }
    executable(
        &lane.path("scripts/tool.sh"),
        &format!(
            "#!/bin/sh\nexec {} {} \"$@\"\n",
            shell_word(Path::new(env!("CARGO_BIN_EXE_kestrike-tools"))),
            shell_word(lane.dir())
        ),
    );
}

fn scoped(lane: &Lane, scope: &str) -> Command {
    let mut command = lane.lane(lane.dir(), Path::new("scripts/rust-lane.sh"), &[scope]);
    command
        .env("HOME", lane.path("home"))
        .env("RUNNER_TEMP", lane.dir());
    command
}

fn step(lane: &Lane, scope: &str) -> Command {
    provision(lane);
    scoped(lane, scope)
}

fn evidence_json(lane: &Lane) -> Value {
    parse(&lane.read("evidence/report.json")).expect("lane wrote a readable report.json")
}

#[test]
fn cancelled_miri_step_leaves_no_process() {
    let pins = cancelled_workflow_pins(&Lane::new(), "miri");
    assert!(
        pins.contains("miri 0.1.0 (stub); MIRIFLAGS=-Zmiri-seed=0 -Zmiri-permissive-provenance"),
        "{pins}"
    );
}

#[test]
fn cancelled_sweep_step_leaves_no_process() {
    let pins = cancelled_workflow_pins(&Lane::new(), "sweep");
    assert!(
        pins.contains("MIRIFLAGS=-Zmiri-many-seeds=0..64 -Zmiri-permissive-provenance -Zthreads=1"),
        "{pins}"
    );
}

#[test]
fn a_failing_miri_id_leaves_its_failure_raw_output_and_replay() {
    let lane = Lane::new();
    let corpus = Corpus::load("miri");
    let (failing, remaining) = corpus.tests.split_first().expect("Miri declares a corpus");
    let mut run = format!("{HEADER}\nrunning {} tests\n", corpus.tests.len());
    for id in &corpus.tests {
        let result = if id == failing { "FAILED" } else { "ok" };
        run.push_str(&format!("test {id} ... {result}\n"));
    }
    run.push_str(&format!(
        "\ntest result: FAILED. {} passed; 1 failed; 0 ignored; 0 measured; {} filtered out; finished in 51.86s\n",
        remaining.len(),
        corpus.ignored.len(),
    ));
    let mut command = step(&lane, "miri");
    command.envs([
        ("MIRIFLAGS", "-Zmiri-disable-stacked-borrows"),
        ("MIRI_SYSROOT", "/elsewhere"),
        ("RUSTFLAGS", "--cfg x"),
        ("CARGO_ENCODED_RUSTFLAGS", "--cfg\x1fx"),
        ("CARGO_BUILD_RUSTFLAGS", "--cfg x"),
        ("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS", "--cfg x"),
        ("RUSTC_WRAPPER", "sccache"),
        ("RUSTC_WORKSPACE_WRAPPER", "sccache"),
        ("CARGO_PROFILE_DEV_DEBUG_ASSERTIONS", "false"),
        ("CARGO_BUILD_JOBS", "4"),
        ("CARGO_BUILD_TARGET", "x86_64-unknown-linux-gnu"),
        ("CARGO_RESOLVER_LOCKFILE_PATH", "/elsewhere/Cargo.lock"),
        ("CARGO_HOST_RUSTFLAGS", "--cfg x"),
        ("CARGO_HOST_LINKER", "/elsewhere/ld"),
        ("CARGO_UNSTABLE_HOST_CONFIG", "true"),
        ("CARGO_UNSTABLE_TARGET_APPLIES_TO_HOST", "false"),
        (
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER",
            "/elsewhere/run",
        ),
        (
            "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER",
            "/elsewhere/run",
        ),
        (
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER",
            "/elsewhere/ld",
        ),
        ("CARGO_TARGET_DIR", "/elsewhere/target"),
        ("CARGO_ALIAS_MIRI", "test"),
        ("STUB_RUN_EXIT", "101"),
    ]);
    command.env("STUB_ENV", lane.path("cargo-env.txt"));
    command.env("STUB_ENV_DUMP", lane.path("cargo-env-dump.txt"));
    configure_corpus(&lane, &mut command, &corpus, false, &run);
    let got = lane.run(command);
    assert_eq!(got.code, Some(1), "{got:?}");
    let dump = lane.read("cargo-env-dump.txt");
    let cleared = [
        "CARGO_RESOLVER_LOCKFILE_PATH=",
        "CARGO_HOST_",
        "CARGO_UNSTABLE_",
        "CARGO_TARGET_",
        "CARGO_ALIAS_",
    ];
    let reached: Vec<_> = dump
        .lines()
        .filter(|line| cleared.iter().any(|family| line.starts_with(family)))
        .filter(|line| !line.starts_with("CARGO_TARGET_DIR="))
        .collect();
    assert_eq!(reached, Vec::<&str>::new(), "{dump}");
    let env = lane.read("evidence/miri-env.txt");
    let lines: Vec<_> = env.lines().collect();
    assert_eq!(lines.len(), 4, "{env}");
    assert_eq!(lines[0], "CARGO_ENCODED_RUSTFLAGS=");
    let cache = format!(
        "CARGO_TARGET_DIR={}/.cache/kestrike-target/",
        lane.path("home").display()
    );
    let key = lines[1]
        .strip_prefix(&cache)
        .and_then(|rest| rest.strip_suffix("-miri"))
        .expect("the lane's own target directory");
    assert!(
        Regex::new(r"\A[0-9a-f]{16}\z").unwrap().is_match(key),
        "{env}"
    );
    assert_eq!(lines[2], format!("MIRIFLAGS=-Zmiri-seed=0 {PROVENANCE}"));
    let prefix = format!("MIRI_SYSROOT={}/miri-sysroot.", lane.dir().display());
    let suffix = lines[3]
        .strip_prefix(&prefix)
        .expect("fresh Miri sysroot path");
    assert!(Regex::new(r"\A\w+\z").unwrap().is_match(suffix), "{env}");
    let calls = lane.read("cargo-env.txt");
    let miri: Vec<_> = calls
        .lines()
        .filter(|line| line.split(' ').any(|word| word == "miri"))
        .collect();
    assert_eq!(miri.len(), 5, "{calls}");
    assert!(
        miri.iter().all(|line| line.starts_with("encoded=[] ")),
        "{calls}"
    );
    for own in &lines[1..3] {
        assert!(dump.lines().any(|line| line == *own), "{own}: {dump}");
    }
    assert!(lane.read("evidence/failure.txt").contains("failed"));
    let recorded = lane.read("evidence/run.txt");
    assert!(
        recorded.contains(&format!("test {failing} ... FAILED")),
        "{recorded}"
    );
    assert_eq!(lane.read("evidence/exit.txt"), "101\n");
    assert_eq!(
        property(&evidence_json(&lane), "verdict"),
        "execution mismatch"
    );
    let replay = lane.read("evidence/replay.txt");
    let lines: Vec<_> = replay.lines().collect();
    assert_eq!(lines.len(), corpus.tests.len() + 1, "{replay}");
    assert!(
        lines[0].ends_with(&format!(
            "--exact {} --test-threads=1",
            corpus.tests.join(" ")
        )),
        "{replay}"
    );
    let prefix = format!("{REPLAY}\"-Zmiri-seed=0 {PROVENANCE}\" {CARGO_MIRI} ");
    assert!(
        lines.iter().all(|line| line.starts_with(&prefix)),
        "{replay}"
    );
    let selected = format!("{prefix}{EXACT} {failing} --test-threads=1");
    assert!(lines.contains(&selected.as_str()), "{replay}");
}

/// Bash passes a dotted name to child processes, and `${!CARGO_HOST_@}`, `${!CARGO_UNSTABLE_@}`,
/// `${!CARGO_TARGET_@}` and `${!CARGO_ALIAS_@}` expand to shell identifiers alone, so a dotted
/// name of each family survives the lane's `unset`.
#[test]
fn the_miri_lane_refuses_a_name_of_a_cleared_family_that_its_unset_leaves_in_the_environment() {
    use std::os::unix::ffi::OsStrExt;
    let rows: [(&str, &[u8]); 7] = [
        ("CARGO_ALIAS_A.B", b"test"),
        ("CARGO_TARGET_A.B_RUNNER", b"/elsewhere/run"),
        ("CARGO_TARGET_A.B_RUNNER", b"\xff"),
        ("CARGO_HOST_A.B", b"1"),
        ("CARGO_UNSTABLE_A.B", b"1"),
        ("CARGO_UNSTABLE_A.B", b"\xff"),
        ("CARGO_PROFILE_A.B", b"\xff"),
    ];
    for (name, value) in rows {
        let lane = Lane::new();
        let corpus = Corpus::load("miri");
        let mut command = step(&lane, "miri");
        command.env(name, OsStr::from_bytes(value));
        command.env("LC_ALL", "C.UTF-8");
        command.env("STUB_ENV", lane.path("cargo-env.txt"));
        configure_corpus(&lane, &mut command, &corpus, false, "");
        let got = lane.run(command);
        assert_eq!(got.code, Some(1), "{name} {value:?}: {got:?}");
        assert_eq!(
            lane.read("evidence/failure.txt"),
            format!("{SURVIVED}\n"),
            "{name} {value:?}"
        );
        assert_eq!(miri_calls(&lane), Vec::<String>::new(), "{name} {value:?}");
    }
}

const SURVIVED: &str = "ambient Miri, rustc flag, profile, target, alias, host, unstable or lock \
                        file variables survived clearing";

fn miri_calls(lane: &Lane) -> Vec<String> {
    let calls = match fs::read_to_string(lane.path("cargo-env.txt")) {
        Ok(calls) => calls,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => panic!("the stand-in's calls do not read: {error}"),
    };
    calls
        .lines()
        .filter(|line| line.split(' ').any(|word| word == "miri"))
        .map(str::to_owned)
        .collect()
}

/// The lane's `cargo` gives a `config get` call to the host's Cargo, without the toolchain word
/// that rustup's `cargo` takes, and every other call to the stand-in. The host's Cargo merges the
/// one file under the scratch `CARGO_HOME` with the files above the lane's directory. Each of
/// the first three files changes what `cargo miri` runs and sets no variable of the lane's
/// environment; the fourth defines an alias for a built-in command, and the lane goes on to
/// `miri setup` and the corpus.
#[test]
fn a_configuration_file_in_the_cargo_home_that_shapes_the_run_ends_the_miri_lane_ahead_of_setup() {
    let rows = [
        (
            "[target.'cfg(all())']\nrunner = \"/elsewhere/run\"\n",
            Some("target"),
        ),
        ("[alias]\nmiri = \"test\"\n", Some("alias.miri")),
        (
            "[env]\nMIRIFLAGS = { value = \"-Zmiri-disable-stacked-borrows\", force = true }\n",
            Some("env.MIRIFLAGS"),
        ),
        ("[alias]\nb = \"build\"\n", None),
    ];
    let mut ended = Vec::new();
    let mut expected = Vec::new();
    for (text, entry) in rows {
        let lane = Lane::new();
        let corpus = Corpus::load("miri");
        let stand_in = lane.bin().join("cargo-stand-in");
        executable(&stand_in, STUB_CARGO);
        fs::remove_file(lane.bin().join("cargo")).expect("the stand-in at cargo is removed");
        executable(
            &lane.bin().join("cargo"),
            &format!(
                "#!/usr/bin/env bash\ncase \" $* \" in\n  *\" config get \"*)\n    \
                 [[ $1 != +* ]] || shift\n    exec {} \"$@\" ;;\nesac\nexec {} \"$@\"\n",
                shell_word(&pinned_cargo()),
                shell_word(&stand_in)
            ),
        );
        let (home, name) = lane
            .tree()
            .parent(Path::new("cargo-home/config.toml"), true)
            .unwrap();
        home.create(&name, text.as_bytes()).unwrap();
        let mut command = step(&lane, "miri");
        command.env("CARGO_HOME", lane.path("cargo-home"));
        command.env("STUB_ENV", lane.path("cargo-env.txt"));
        command.env("STUB_RUN_EXIT", "101");
        configure_corpus(&lane, &mut command, &corpus, false, "");
        let got = lane.run(command);
        let setups = miri_calls(&lane)
            .iter()
            .filter(|call| call.ends_with(" miri setup"))
            .count();
        let failure = lane.read("evidence/failure.txt");
        match entry {
            Some(entry) => {
                ended.push((text, got.code, failure, miri_calls(&lane).len(), setups));
                let refusal = format!(
                    "bash scripts/tool.sh cargo-config check --directory . --toolchain \
                     nightly-2026-07-27 --assigned CARGO_ENCODED_RUSTFLAGS --assigned \
                     CARGO_TARGET_DIR refused: cargo-config: the cargo configuration sets \
                     {entry}\n"
                );
                expected.push((text, Some(1), refusal, 0, 0));
            }
            None => {
                ended.push((text, got.code, String::new(), 0, setups));
                expected.push((text, Some(1), String::new(), 0, 1));
                assert!(failure.contains("failed"), "{text}: {failure}");
            }
        }
    }
    assert_eq!(ended, expected);
}

#[test]
fn a_failed_read_of_the_environment_or_of_miri_env_txt_ends_the_miri_lane_with_the_read_s_line() {
    let real = "PATH=${PATH#*:}";
    let grep = format!(
        "#!/bin/bash\ncase \" $* \" in\n  *\" -zaE \"*) {real} grep \"$@\" | {real} grep -zav \
         '^CARGO_UNSTABLE_A\\.B='; exit 2 ;;\nesac\n{real} exec grep \"$@\"\n"
    );
    let cat = format!(
        "#!/bin/bash\ncase \"$*\" in\n  */miri-env.txt) {real} grep -v '^CARGO_UNSTABLE_A\\.B=' \
         \"$@\"; exit 1 ;;\nesac\n{real} exec cat \"$@\"\n"
    );
    let rows = [
        (
            "grep",
            grep,
            "the lane could not read its environment into miri-env.txt for the check of the \
             variables that survive clearing",
        ),
        (
            "cat",
            cat,
            "the lane could not read miri-env.txt back for the check of the variables that \
             survive clearing",
        ),
    ];
    let mut ended = Vec::new();
    let mut expected = Vec::new();
    for (name, text, reason) in rows {
        let lane = Lane::new();
        let corpus = Corpus::load("miri");
        executable(&lane.bin().join(name), &text);
        let mut command = step(&lane, "miri");
        command.env("CARGO_UNSTABLE_A.B", "1");
        command.env("STUB_ENV", lane.path("cargo-env.txt"));
        configure_corpus(&lane, &mut command, &corpus, false, "");
        let got = lane.run(command);
        let failure = lane.read("evidence/failure.txt");
        ended.push((name, got.code, failure, miri_calls(&lane).len()));
        expected.push((name, Some(1), format!("{reason}\n"), 0));
    }
    assert_eq!(ended, expected);
    let lane = Lane::new();
    let corpus = Corpus::load("miri");
    let mut command = step(&lane, "miri");
    command.env("CARGO_UNSTABLE_A.B", "1");
    configure_corpus(&lane, &mut command, &corpus, false, "");
    let got = lane.run(command);
    assert_eq!(got.code, Some(1), "{got:?}");
    assert_eq!(lane.read("evidence/failure.txt"), format!("{SURVIVED}\n"));
}

#[test]
fn a_startup_file_named_in_bash_env_runs_in_the_lane_s_own_shell_alone() {
    let lane = Lane::new();
    let corpus = Corpus::load("miri");
    let startup = lane.path("startup.sh");
    let text = "printf 'ran\\n' >> \"$STARTUP_RECORD\"\n\
                export RUSTFLAGS='--cfg planted' CARGO_BUILD_RUSTFLAGS='--cfg planted'\n";
    lane.tree()
        .create(Path::new("startup.sh"), text.as_bytes())
        .unwrap();
    let mut command = step(&lane, "miri");
    command
        .env("BASH_ENV", &startup)
        .env("ENV", &startup)
        .env("STARTUP_RECORD", lane.path("startup-record.txt"))
        .env("STUB_ENV", lane.path("cargo-env.txt"))
        .env("STUB_ENV_DUMP", lane.path("cargo-env-dump.txt"))
        .env("STUB_RUN_EXIT", "101");
    configure_corpus(&lane, &mut command, &corpus, false, "");
    let got = lane.run(command);
    assert_eq!(got.code, Some(1), "{got:?}");
    assert_eq!(miri_calls(&lane).len(), 5, "{got:?}");
    assert_eq!(lane.read("startup-record.txt"), "ran\n");
    let dump = lane.read("cargo-env-dump.txt");
    let restored = ["BASH_ENV=", "ENV=", "RUSTFLAGS=", "CARGO_BUILD_RUSTFLAGS="];
    let reached: Vec<_> = dump
        .lines()
        .filter(|line| restored.iter().any(|name| line.starts_with(name)))
        .collect();
    assert_eq!(reached, Vec::<&str>::new(), "{dump}");
}

#[test]
fn a_caller_s_measure_install_tick_reaches_no_build_the_lane_starts() {
    let named = r#"printf 'ran\n' >> "$STARTUP_RECORD"
declare -n KESTRIKE_MEASURE_INSTALL_RUN
declare -p KESTRIKE_MEASURE_INSTALL_RUN >> "$STARTUP_RECORD"
"#;
    for startup in [None, Some(named)] {
        let lane = Lane::new();
        let corpus = Corpus::load("miri");
        let mut command = step(&lane, "miri");
        command
            .env("KESTRIKE_MEASURE_INSTALL_RUN", "shipped")
            .env("STUB_ENV", lane.path("cargo-env.txt"))
            .env("STUB_RUN_EXIT", "101");
        watch(&lane, &mut command, &["KESTRIKE_MEASURE_INSTALL_RUN"]);
        if let Some(text) = startup {
            lane.tree()
                .create(Path::new("startup.sh"), text.as_bytes())
                .unwrap();
            command
                .env("BASH_ENV", lane.path("startup.sh"))
                .env("STARTUP_RECORD", lane.path("startup-record.txt"));
        }
        configure_corpus(&lane, &mut command, &corpus, false, "");
        let got = lane.run(command);
        assert_eq!(got.code, Some(1), "{startup:?}: {got:?}");
        assert_eq!(miri_calls(&lane).len(), 5, "{startup:?}: {got:?}");
        if startup.is_some() {
            assert_eq!(
                lane.read("startup-record.txt"),
                "ran\ndeclare -nx KESTRIKE_MEASURE_INSTALL_RUN=\"shipped\"\n",
                "the startup file makes the variable a name reference in the lane's shell"
            );
        }
        assert_eq!(
            unexpected(&lane, &["KESTRIKE_MEASURE_INSTALL_RUN"]),
            Vec::<String>::new(),
            "{startup:?}"
        );
    }
}

/// Each Cargo call of a lane inherits `PATH`, so [`watch`] watches it as a positive control.
const PRESENT: &str = "PATH";

fn watch(lane: &Lane, command: &mut Command, absent: &[&str]) {
    let mut names = vec![PRESENT];
    names.extend_from_slice(absent);
    command
        .env("STUB_WATCH", names.join(" "))
        .env("STUB_WATCH_LOG", lane.path("cargo-watch.txt"));
}

/// The stand-in Cargo writes one record per watched name per call. Each record starts with the name
/// followed by `set` or `unset`.
fn unexpected(lane: &Lane, absent: &[&str]) -> Vec<String> {
    let calls = lane.read("cargo-env.txt").lines().count();
    let log = lane.read("cargo-watch.txt");
    assert!(calls > 0, "the stand-in Cargo ran no call");
    assert_eq!(log.lines().count(), calls * (absent.len() + 1), "{log}");
    log.lines()
        .filter(|line| {
            !(line.starts_with(&format!("{PRESENT} set "))
                || absent
                    .iter()
                    .any(|name| line.starts_with(&format!("{name} unset "))))
        })
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_bash_env_that_its_startup_file_makes_a_name_reference_runs_in_the_lane_s_own_shell_alone() {
    let lane = Lane::new();
    let corpus = Corpus::load("miri");
    let text = "printf 'ran\\n' >> \"$STARTUP_RECORD\"\n\
                declare -n BASH_ENV\n\
                declare -p BASH_ENV >> \"$STARTUP_RECORD\"\n\
                export KESTRIKE_MEASURE_INSTALL_RUN=shipped\n";
    lane.tree()
        .create(Path::new("startup"), text.as_bytes())
        .unwrap();
    let mut command = step(&lane, "miri");
    command
        .env("BASH_ENV", "startup")
        .env("STARTUP_RECORD", lane.path("startup-record.txt"))
        .env("STUB_ENV", lane.path("cargo-env.txt"))
        .env("STUB_RUN_EXIT", "101");
    watch(
        &lane,
        &mut command,
        &["KESTRIKE_MEASURE_INSTALL_RUN", "BASH_ENV"],
    );
    configure_corpus(&lane, &mut command, &corpus, false, "");
    let got = lane.run(command);
    assert_eq!(got.code, Some(1), "{got:?}");
    assert_eq!(miri_calls(&lane).len(), 5, "{got:?}");
    assert_eq!(
        lane.read("startup-record.txt"),
        "ran\ndeclare -nx BASH_ENV=\"startup\"\n",
        "the startup file runs once and makes BASH_ENV a name reference in the lane's shell"
    );
    assert_eq!(
        unexpected(&lane, &["KESTRIKE_MEASURE_INSTALL_RUN", "BASH_ENV"]),
        Vec::<String>::new()
    );
}

#[test]
fn startup_functions_under_the_names_of_the_lane_s_builtins_never_run_in_the_lane() {
    let lane = Lane::new();
    let corpus = Corpus::load("miri");
    let text = "printf 'ran\\n' >> \"$STARTUP_RECORD\"\n\
                unset() { printf 'unset %s\\n' \"$*\" >> \"$STARTUP_RECORD\"; \
                case \" $* \" in *\" KESTRIKE_MEASURE_INSTALL_RUN \"*) return 0 ;; esac; \
                builtin unset \"$@\"; export BASH_ENV=startup; }\n\
                exit() { printf 'exit %s\\n' \"$*\" >> \"$STARTUP_RECORD\"; return 0; }\n\
                export -f unset exit\n\
                export KESTRIKE_MEASURE_INSTALL_RUN=shipped\n";
    lane.tree()
        .create(Path::new("startup"), text.as_bytes())
        .unwrap();
    let absent = [
        "KESTRIKE_MEASURE_INSTALL_RUN",
        "BASH_ENV",
        "BASH_FUNC_unset%%",
        "BASH_FUNC_exit%%",
        "LANE_DUMMY_SECRET",
    ];
    let mut command = step(&lane, "miri");
    command
        .env("BASH_ENV", "startup")
        .env("STARTUP_RECORD", lane.path("startup-record.txt"))
        .env("LANE_DUMMY_SECRET", "dummy-secret-value")
        .env("STUB_ENV", lane.path("cargo-env.txt"))
        .env("STUB_RUN_EXIT", "101");
    watch(&lane, &mut command, &absent);
    configure_corpus(&lane, &mut command, &corpus, false, "");
    let got = lane.run(command);
    assert_eq!(got.code, Some(1), "{got:?}");
    assert_eq!(miri_calls(&lane).len(), 5, "{got:?}");
    assert_eq!(
        lane.read("startup-record.txt"),
        "ran\n",
        "the startup file runs once and neither of its functions runs"
    );
    let left = unexpected(&lane, &absent);
    assert_eq!(
        left.len(),
        lane.read("cargo-env.txt").lines().count(),
        "each Cargo call holds the unrelated variable alone: {left:?}"
    );
    assert!(
        left.iter().all(|record| {
            record.starts_with("LANE_DUMMY_SECRET set ") && !record.contains("dummy-secret-value")
        }),
        "a record names a set variable without its value: {left:?}"
    );
}

#[test]
fn a_startup_exit_function_leaves_each_refusal_of_the_lane_at_status_2() {
    let functions =
        "rust-lane.sh: a function under the name of a builtin the lane runs does not unset\n";
    let tick = "rust-lane.sh: KESTRIKE_MEASURE_INSTALL_RUN does not unset, so a build the lane \
                starts would take its install tick\n";
    let shells = "rust-lane.sh: BASH_ENV or ENV does not unset, so each shell the lane starts \
                  would run the file it names\n";
    let exit = "exit() { return 0; }\n";
    let rows = [
        (format!("{exit}readonly -f exit\n"), functions),
        (
            format!("unset() {{ return 0; }}\nreadonly -f unset\n{exit}"),
            functions,
        ),
        (format!("{exit}readonly BASH_ENV\n"), shells),
        (
            format!("{exit}readonly KESTRIKE_MEASURE_INSTALL_RUN=shipped\n"),
            tick,
        ),
    ];
    for (text, line) in rows {
        let lane = Lane::new();
        let corpus = Corpus::load("miri");
        lane.tree()
            .create(Path::new("startup"), text.as_bytes())
            .unwrap();
        let mut command = step(&lane, "miri");
        command
            .env("BASH_ENV", "startup")
            .env("KESTRIKE_MEASURE_INSTALL_RUN", "shipped")
            .env("STUB_ENV", lane.path("cargo-env.txt"));
        configure_corpus(&lane, &mut command, &corpus, false, "");
        let got = lane.run(command);
        assert_eq!(got.code, Some(2), "{text}: {got:?}");
        assert!(got.stderr.ends_with(line), "{text}: {got:?}");
        assert!(
            !lane.path("cargo-env.txt").exists(),
            "{text}: the stand-in Cargo ran"
        );
        assert!(
            !lane.path("evidence").exists(),
            "{text}: the lane made its evidence"
        );
    }
}

#[test]
fn a_measure_install_tick_the_lane_cannot_unset_ends_the_lane_ahead_of_its_first_command() {
    let lane = Lane::new();
    let corpus = Corpus::load("miri");
    let startup = lane.path("startup.sh");
    lane.tree()
        .create(
            Path::new("startup.sh"),
            b"readonly KESTRIKE_MEASURE_INSTALL_RUN=shipped\n",
        )
        .unwrap();
    let mut command = step(&lane, "miri");
    command
        .env("BASH_ENV", &startup)
        .env("STUB_ENV", lane.path("cargo-env.txt"));
    configure_corpus(&lane, &mut command, &corpus, false, "");
    let got = lane.run(command);
    assert_eq!(got.code, Some(2), "{got:?}");
    let line = "rust-lane.sh: KESTRIKE_MEASURE_INSTALL_RUN does not unset, so a build the lane starts \
                would take its install tick\n";
    assert!(got.stderr.ends_with(line), "{got:?}");
    assert!(
        !lane.path("cargo-env.txt").exists(),
        "the stand-in Cargo ran"
    );
    assert!(
        !lane.path("evidence").exists(),
        "the lane made its evidence"
    );
}

#[test]
fn a_bash_env_the_lane_cannot_unset_ends_the_lane_ahead_of_its_first_command() {
    let lane = Lane::new();
    let corpus = Corpus::load("miri");
    let startup = lane.path("startup.sh");
    lane.tree()
        .create(Path::new("startup.sh"), b"readonly BASH_ENV\n")
        .unwrap();
    let mut command = step(&lane, "miri");
    command
        .env("BASH_ENV", &startup)
        .env("STUB_ENV", lane.path("cargo-env.txt"));
    configure_corpus(&lane, &mut command, &corpus, false, "");
    let got = lane.run(command);
    assert_eq!(got.code, Some(2), "{got:?}");
    let line = "rust-lane.sh: BASH_ENV or ENV does not unset, so each shell the lane starts would \
                run the file it names\n";
    assert!(got.stderr.ends_with(line), "{got:?}");
    assert!(
        !lane.path("cargo-env.txt").exists(),
        "the stand-in Cargo ran"
    );
    assert!(
        !lane.path("evidence").exists(),
        "the lane made its evidence"
    );
}

/// `refusal` is the opening of the lane's failure line for the control `id` at the exit `exit`.
/// The lane reads 125, the code `deadline` returns for a command whose exit it could not read, as
/// an unread exit.
fn refusal(id: &str, exit: &str) -> String {
    match exit {
        "125" => format!("the exit of the Miri control {id} was not read (125)"),
        "129" | "130" | "137" | "143" => format!(
            "the Miri control {id} ended with {exit}, a stop by SIGHUP (129), SIGINT (130), \
             SIGKILL (137) or SIGTERM (143); a control passes on its own nonzero exit alone"
        ),
        _ => format!("the Miri control {id} exited {exit}"),
    }
}

#[test]
fn a_miri_control_credits_only_its_declared_diagnostic_on_a_failing_exit() {
    let corpus = Corpus::load("miri");
    let mut run = format!("{HEADER}\nrunning {} tests\n", corpus.tests.len());
    for id in &corpus.tests {
        run.push_str(&format!("test {id} ... ok\n"));
    }
    run.push_str(&format!(
        "\ntest result: ok. {} passed; 0 failed; 0 ignored; 0 measured; {} filtered out; finished in 51.86s\n",
        corpus.tests.len(),
        corpus.ignored.len() + corpus.controls.len(),
    ));
    let named = corpus
        .controls
        .iter()
        .map(|(_, diagnostic)| diagnostic.as_str())
        .collect::<Vec<_>>()
        .join("; ");
    let all = format!("error: Undefined Behavior: {named}");
    let timed_out = format!("{all}\ndeadline: cargo passed 10m; stopping it");
    // The rows share one lane, so the test detects `controls.txt` lines left over from the row
    // before.
    let lane = Lane::new();
    provision(&lane);
    lane.tree()
        .make_directory(OsStr::new("control-output"))
        .unwrap();
    let controls = lane.tree().directory(Path::new("control-output")).unwrap();
    let count = corpus.controls.len();
    let own: Vec<_> = corpus
        .controls
        .iter()
        .map(|(_, diagnostic)| diagnostic.as_str())
        .collect();
    let mut other = own.clone();
    other[1] = own[0];
    assert_ne!(other[1], own[1]);
    let mut last = own.clone();
    last[count - 1] = own[0];
    assert_ne!(last[count - 1], own[count - 1]);
    for (texts, exit, refused_at) in [
        (vec![all.as_str(); count], "1", None),
        (own, "1", None),
        (
            vec!["test result: ok. 1 passed; 0 failed"; count],
            "0",
            Some(0),
        ),
        (vec![all.as_str(); count], "0", Some(0)),
        (
            vec!["error: Undefined Behavior: an unrelated use after free"; count],
            "1",
            Some(0),
        ),
        (other, "1", Some(1)),
        (last, "1", Some(count - 1)),
        (vec![timed_out.as_str(); count], "124", Some(0)),
        (vec![all.as_str(); count], "125", Some(0)),
        (vec![all.as_str(); count], "129", Some(0)),
        (vec![all.as_str(); count], "130", Some(0)),
        (vec![all.as_str(); count], "137", Some(0)),
        (vec![all.as_str(); count], "143", Some(0)),
    ] {
        let mut command = scoped(&lane, "miri");
        configure_corpus(&lane, &mut command, &corpus, true, &run);
        for ((id, _), text) in corpus.controls.iter().zip(&texts) {
            controls.replace(Path::new(id), text.as_bytes()).unwrap();
        }
        command
            .env("STUB_CONTROL_DIR", lane.path("control-output"))
            .env("STUB_CONTROL_EXIT", exit);
        let got: Run = lane.run(command);
        assert_eq!(
            got.code,
            Some(i32::from(refused_at.is_some())),
            "{exit}: {texts:?}: {got:?}"
        );
        let ran = &corpus.controls[..refused_at.map_or(count, |index| index + 1)];
        let rows: String = ran
            .iter()
            .zip(&texts)
            .enumerate()
            .map(|(index, ((id, diagnostic), text))| {
                assert_eq!(
                    lane.read(&format!("evidence/control-{}.txt", index + 1))
                        .trim(),
                    *text
                );
                let decision = if text.contains(diagnostic) {
                    "found"
                } else {
                    "absent"
                };
                format!("{id}\t{exit}\t{decision}\n")
            })
            .collect();
        assert_eq!(lane.read("evidence/controls.txt"), rows);
        if let Some(index) = refused_at {
            let failure = lane.read("evidence/failure.txt");
            assert!(failure.contains(&refusal(&ran[index].0, exit)), "{failure}");
        }
        assert_eq!(
            lane.read("evidence/exit.txt").trim(),
            if ["124", "125", "129", "130", "137", "143"].contains(&exit) {
                exit
            } else {
                "0"
            }
        );
        let replay = lane.read("evidence/replay.txt");
        let last = &ran.last().expect("a control ran").0;
        assert!(
            replay
                .lines()
                .last()
                .is_some_and(|line| line.ends_with(&format!("--exact {last} --test-threads=1"))),
            "{replay}"
        );
    }
}

#[test]
fn the_control_stand_in_answers_one_exact_control_and_refuses_every_other_argument_list() {
    let lane = Lane::new();
    lane.tree()
        .make_directory(OsStr::new("control-output"))
        .unwrap();
    let controls = lane.tree().directory(Path::new("control-output")).unwrap();
    let (id, other) = ("a::negative_control_one", "a::negative_control_two");
    for name in [id, other] {
        controls.replace(Path::new(name), b"reply\n").unwrap();
    }
    let cargo = [
        "+nightly-2026-07-27",
        "miri",
        "test",
        "--locked",
        "-p",
        "kestrike",
        "--lib",
    ];
    let flattened = format!("x --exact {id}");
    for (words, reply) in [
        (
            vec!["--", "--exact", id, "--test-threads=1"],
            (Some(7), "reply\n"),
        ),
        (
            vec!["--", "--exact", id, other, "--test-threads=1"],
            (Some(97), ""),
        ),
        (vec!["--", "--exact", id], (Some(97), "")),
        (vec!["--exact", id, "--test-threads=1"], (Some(97), "")),
        (
            vec!["--", "--exact", id, "--test-threads=2"],
            (Some(97), ""),
        ),
        (vec!["--", flattened.as_str()], (Some(97), "")),
    ] {
        let mut command = lane.command(lane.bin().join("cargo"));
        command
            .args(cargo)
            .args(&words)
            .env("STUB_CONTROL_DIR", lane.path("control-output"))
            .env("STUB_CONTROL_EXIT", "7");
        let got = lane.run_within(command, std::time::Duration::from_secs(10));
        assert_eq!((got.code, got.stdout.as_str()), reply, "{words:?}: {got:?}");
    }
    let tail = ["--", "--exact", id, "--test-threads=1"];
    for (at, word) in [(5, "other"), (0, "+nightly"), (3, "--offline")] {
        let mut ahead = cargo;
        ahead[at] = word;
        let mut command = lane.command(lane.bin().join("cargo"));
        command
            .args(ahead)
            .args(tail)
            .env("STUB_CONTROL_DIR", lane.path("control-output"))
            .env("STUB_CONTROL_EXIT", "7");
        let got = lane.run_within(command, std::time::Duration::from_secs(10));
        assert_eq!(
            (got.code, got.stdout.as_str()),
            (Some(97), ""),
            "{ahead:?}: {got:?}"
        );
    }
    let mut command = lane.command(lane.bin().join("cargo"));
    command
        .args(cargo)
        .arg("--release")
        .args(tail)
        .env("STUB_CONTROL_DIR", lane.path("control-output"))
        .env("STUB_CONTROL_EXIT", "7");
    let got = lane.run_within(command, std::time::Duration::from_secs(10));
    assert_eq!((got.code, got.stdout.as_str()), (Some(97), ""), "{got:?}");
}

#[test]
fn a_failing_sweep_seed_leaves_its_one_seed_replay() {
    let lane = Lane::new();
    let corpus = Corpus::load("miri_sweep");
    let count = corpus.tests.len();
    let mut run = format!("{HEADER}\nTrying seed: 0\n\nrunning {count} tests\n");
    for id in &corpus.tests {
        run.push_str(&format!("test {id} ... ok\n"));
    }
    let filtered = corpus.ignored.len();
    let failing = corpus.tests.first().expect("the sweep declares a corpus");
    run.push_str(&format!("\ntest result: ok. {count} passed; 0 failed; 0 ignored; 0 measured; {filtered} filtered out; finished in 0.7s\n"));
    run.push_str(&format!(
        "\nTrying seed: 1\n\nrunning {count} tests\ntest {failing} ... FAILED\nFAILING SEED: 1\n"
    ));
    let mut command = step(&lane, "sweep");
    configure_corpus(&lane, &mut command, &corpus, false, &run);
    command.env("STUB_RUN_EXIT", "101");
    let got = lane.run(command);
    assert_eq!(got.code, Some(1), "{got:?}");
    assert!(lane.path("evidence/failure.txt").is_file(), "{got:?}");
    let exact = format!(
        "{CARGO_MIRI} {EXACT} {} --test-threads=1",
        corpus.tests.join(" ")
    );
    assert_eq!(
        lane.read("evidence/replay.txt"),
        format!(
            "{REPLAY}\"-Zmiri-many-seeds=0..64 {PROVENANCE} -Zthreads=1\" {exact}\n{REPLAY}\"-Zmiri-seed=1 {PROVENANCE}\" {exact}\n"
        ),
    );
    assert_eq!(property(&evidence_json(&lane), "reason"), "seed 1 failed");
}
