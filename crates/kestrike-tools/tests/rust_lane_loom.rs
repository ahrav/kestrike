//! The Loom lane selects a library target by module. Each Cargo start replaces the environment
//! dump, so the unit-count case stops at the first listing to inspect that build's flags.

#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;

use kestrike_tools::classes::{SPACE, WORD, compiled};
use kestrike_tools::text::{Text, newlines};

use crate::pre_push_checks::push::{Run, top};
use crate::rust_lane::{Lane, cancelled_workflow_pins};
use crate::rust_lane_workflows::workflow::{WORKFLOW, read, workflow_jobs};

const SCRIPT: &str = "scripts/rust-lane.sh";

/// The spelling of the count is significant in the pins and documented commands.
///
/// # Panics
///
/// The lane script must be readable and contain exactly one numeric unit-count declaration.
pub(crate) fn library_test_units() -> String {
    declared_units(&read(SCRIPT))
}

/// The lane script's one LTO setting of a release build of the module tree's test targets.
///
/// # Panics
///
/// The lane script must be readable and contain exactly one declaration of the setting.
pub(crate) fn library_test_lto() -> String {
    let declared: Vec<String> = compiled(r"(?m)^LIBRARY_TEST_LTO=(\S+)$")
        .captures_iter(&read(SCRIPT))
        .map(|row| row[1].to_owned())
        .collect();
    let [lto] = declared.as_slice() else {
        panic!("one LTO setting, not {declared:?}");
    };
    lto.clone()
}

fn declared_units(script: &str) -> String {
    let pattern = regex::Regex::new(r"(?m)^LIBRARY_TEST_UNITS=(\d+)$").unwrap();
    let units: Vec<_> = pattern
        .captures_iter(script)
        .map(|row| row[1].to_owned())
        .collect();
    assert_eq!(units.len(), 1, "{units:?}");
    units.into_iter().next().unwrap()
}

pub(super) fn record_lines(text: String) -> Vec<String> {
    Text::from(text)
        .splitlines()
        .into_iter()
        .map(|line| line.to_string())
        .collect()
}

fn loom(lane: &Lane, module: &str) -> Command {
    lane.lane(top(), Path::new(SCRIPT), &["loom", module])
}

fn run_recorded(lane: &Lane, mut command: Command) -> Run {
    command
        .env("STUB_EXIT", "0")
        .env("STUB_ENV", lane.path("cargo-calls"));
    lane.run(command)
}

fn calls(lane: &Lane, step: &Run) -> Vec<String> {
    record_lines(
        fs::read_to_string(lane.path("cargo-calls"))
            .unwrap_or_else(|e| panic!("cargo-calls: {e}; {step:?}")),
    )
}

#[test]
fn cancelled_loom_step_leaves_no_process() {
    let lane = Lane::new();
    fs::create_dir(lane.path("evidence")).expect("Loom evidence directory is created");
    fs::write(lane.path("evidence/exit.txt"), "0\n").expect("the previous exit record is written");
    let jobs = workflow_jobs(&read(WORKFLOW));
    assert!(
        jobs.get("loom")
            .contains("      MODULE: ${{ matrix.module }}\n")
    );
    let pins = cancelled_workflow_pins(&lane, "loom");
    assert!(pins.contains("- loom v0.7.2"), "{pins}");
}

#[test]
fn the_loom_lane_builds_the_crate_that_holds_its_module() {
    for (module, package) in [("credit_model", "kestrike"), ("kept_model", "kept-threads")] {
        let lane = Lane::new();
        let mut command = loom(&lane, module);
        command.env_remove("CARGO_ENCODED_RUSTFLAGS");
        let step = run_recorded(&lane, command);
        let record = calls(&lane, &step);
        let tree = format!(
            "encoded unset +1.99.0 tree --locked -p {package} -i loom --target all --depth 0 --prefix none"
        );
        let listing = format!(
            "encoded unset +1.99.0 test --locked -p {package} --lib --release {module} -- --list"
        );
        assert_eq!(
            record
                .iter()
                .map(String::as_str)
                .filter(|s| s.contains(" tree "))
                .collect::<Vec<_>>(),
            [tree]
        );
        assert_eq!(
            record
                .iter()
                .map(String::as_str)
                .filter(|s| s.contains(" test "))
                .collect::<Vec<_>>(),
            [listing.as_str(), &format!("{listing} --ignored")]
        );
    }
}

/// The call record includes flags: ` test ` or ` tree ` in a flag counts as a build call.
#[test]
fn the_loom_lane_refuses_a_module_no_crate_holds() {
    let builds = |record: &[String]| {
        record
            .iter()
            .any(|s| s.contains(" test ") || s.contains(" tree "))
    };
    let lane = Lane::new();
    let step = run_recorded(&lane, loom(&lane, "absent_model"));
    assert_eq!(step.code, Some(1), "absent_model: {step:?}");
    let reason = lane.read("evidence/failure.txt");
    assert!(
        reason.contains("no crate holds Loom module absent_model"),
        "absent_model: {reason:?}"
    );
    let record = calls(&lane, &step);
    assert!(!builds(&record), "absent_model: {record:?}");

    let control = Lane::new();
    let step = run_recorded(&control, loom(&control, "credit_model"));
    let record = calls(&control, &step);
    assert!(builds(&record), "credit_model: {record:?}; {step:?}");
}

#[test]
fn the_loom_lane_builds_at_its_unit_count_and_lto_setting_and_names_both_in_its_pins() {
    let lane = Lane::new();
    let mut command = loom(&lane, "credit_model");
    command
        .env("STUB_ENV_DUMP", lane.path("cargo-env.txt"))
        .env("STUB_EXIT", "124");
    let step = lane.run(command);
    assert_eq!(step.code, Some(1), "{step:?}");
    let reason = lane.read("evidence/failure.txt");
    assert!(reason.contains("list failed"), "{reason:?}");
    let dump = record_lines(lane.read("cargo-env.txt"));
    // A continuation line of a multiline value can supply the last entry for a name.
    let env: HashMap<_, _> = dump.iter().filter_map(|s| s.split_once('=')).collect();
    assert_eq!(
        (
            env.get("RUSTFLAGS"),
            env.get("CARGO_PROFILE_RELEASE_CODEGEN_UNITS"),
            env.get("CARGO_PROFILE_RELEASE_LTO")
        ),
        (Some(&"--cfg loom"), Some(&"16"), Some(&"false"))
    );
    let pins = newlines(lane.read("evidence/pins.txt"));
    assert!(
        pins.contains(
            "- release codegen units 16 (CARGO_PROFILE_RELEASE_CODEGEN_UNITS)\n\
             - release LTO false (CARGO_PROFILE_RELEASE_LTO)\n"
        ),
        "{pins:?}"
    );
}

#[test]
fn an_inherited_build_setting_ends_a_suite_lane_ahead_of_its_first_build() {
    let environment = "the environment sets";
    let configuration = "the cargo configuration sets";
    let rows = [
        (
            "RUSTFLAGS",
            "-Cdebug-assertions=off",
            environment,
            "RUSTFLAGS",
        ),
        (
            "RUSTC_WRAPPER",
            "/elsewhere/rustc",
            environment,
            "RUSTC_WRAPPER",
        ),
        (
            "CARGO_PROFILE_DEV_OVERFLOW_CHECKS",
            "false",
            environment,
            "CARGO_PROFILE_DEV_OVERFLOW_CHECKS",
        ),
        (
            "STUB_CARGO_CONFIG",
            r#"{"build": {"rustc-wrapper": "/elsewhere/rustc"}}"#,
            configuration,
            "build.rustc-wrapper",
        ),
    ];
    for words in [&["workspace"][..], &["loom", "credit_model"], &["search"]] {
        for (name, value, holder, setting) in rows {
            let lane = Lane::new();
            let mut command = lane.lane(top(), Path::new(SCRIPT), words);
            command.env(name, value);
            let step = run_recorded(&lane, command);
            assert_eq!(step.code, Some(1), "{words:?} {name}: {step:?}");
            let reason = newlines(lane.read("evidence/failure.txt"));
            let refused = format!("cargo-config: {holder} {setting}");
            assert!(reason.contains(&refused), "{words:?} {name}: {reason}");
            let record = fs::read_to_string(lane.path("cargo-calls")).unwrap_or_default();
            let read = |call: &str| call.contains(" config get ");
            assert!(record.lines().all(read), "{words:?} {name}: {record}");
        }
    }
}

#[test]
fn every_documented_loom_command_names_the_lanes_unit_count_and_lto_setting() {
    let units = library_test_units();
    let lto = library_test_lto();
    let lane = Lane::new();
    let mut git = lane.command("git");
    // Git searches this source too; the fragments put the complete pattern only in the binary.
    let pattern = concat!("RUSTFLAGS=", r#""--cfg loom" .*cargo test .*--release"#);
    git.current_dir(top())
        .args(["grep", "-n", "-E", pattern, "--", "crates"]);
    let found = lane.run(git);
    assert_eq!(found.code, Some(0), "{found:?}");
    let lines = record_lines(found.stdout);
    assert!(lines.len() >= 14, "{lines:?}");
    let expected = format!(
        r#"RUSTFLAGS="--cfg loom" CARGO_PROFILE_RELEASE_CODEGEN_UNITS={units} CARGO_PROFILE_RELEASE_LTO={lto} cargo test "#
    );
    for line in lines {
        assert!(line.contains(&expected), "{line}");
    }
}

#[test]
fn every_tool_that_builds_the_library_test_target_in_release_names_one_unit_count() {
    let script = read(SCRIPT);
    let units = declared_units(&script);
    let pins = "crates/kestrike-tools/src/tools/weaken_orderings/pins.rs";
    let tag_compare = "crates/kestrike-tools/src/scan_tag_compare/run.rs";
    for (path, pattern) in [
        (
            pins,
            r#"(?m)^pub\(super\) const LIBRARY_TEST_UNITS: &str = "(\d+)";$"#,
        ),
        (
            tag_compare,
            r#"(?m)^pub const CODEGEN_UNITS: &str = "(\d+)";$"#,
        ),
    ] {
        let declared: Vec<String> = compiled(pattern)
            .captures_iter(&read(path))
            .map(|row| row[1].to_owned())
            .collect();
        assert_eq!(declared, [units.as_str()], "the unit count of {path}");
    }
    assert_eq!(
        kestrike_tools::test_run::LIBRARY_TEST_UNITS,
        units,
        "the unit count of the tool reproduce-test"
    );
    // `false` is the one setting under which no crate of the build is optimized with another at link time.
    let declared: Vec<String> =
        compiled(r#"(?m)^pub\(super\) const LIBRARY_TEST_LTO: &str = "([^"]*)";$"#)
            .captures_iter(&read(pins))
            .map(|row| row[1].to_owned())
            .collect();
    assert_eq!(declared, ["false"], "the LTO setting of {pins}");
    assert_eq!(kestrike_tools::test_run::LIBRARY_TEST_LTO, "false");
    assert_eq!(library_test_lto(), "false");
    let release = compiled(&format!("{SPACE}--release{SPACE}"));
    let mut releasing: Vec<(&str, &str)> =
        compiled(&format!(r"(?ms)^({WORD}+)\(\) \{{\n(.*?)^\}}$"))
            .captures_iter(&script)
            .map(|function| {
                (
                    function.get(1).unwrap().as_str(),
                    function.get(2).unwrap().as_str(),
                )
            })
            .filter(|(_, body)| release.is_match(body))
            .collect();
    releasing.sort_unstable();
    let names: Vec<&str> = releasing.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["campaign_fuzz", "loom", "tag_compare"]);
    let placed: usize = releasing
        .iter()
        .map(|(_, body)| body.matches("--release").count())
        .sum();
    assert_eq!(
        script.matches("--release").count(),
        placed,
        "a --release of {SCRIPT} stands outside the bodies of {names:?}"
    );
    for (setting, pattern) in [
        (
            "unit count",
            r#"CARGO_PROFILE_RELEASE_CODEGEN_UNITS="?\$LIBRARY_TEST_UNITS(?:[^\p{L}\p{N}_]|\z)"#,
        ),
        (
            "LTO setting",
            r#"CARGO_PROFILE_RELEASE_LTO="?\$LIBRARY_TEST_LTO(?:[^\p{L}\p{N}_]|\z)"#,
        ),
    ] {
        let set = compiled(pattern);
        for (name, body) in &releasing {
            assert!(set.is_match(body), "{name} sets no {setting} on its build");
        }
    }
}
