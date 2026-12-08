//! The Loom lane selects a library target by module. Each Cargo start replaces the environment
//! dump, so the unit-count case stops at the first listing to inspect that build's flags.

#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;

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
    let script = newlines(fs::read_to_string(top().join(SCRIPT)).unwrap());
    let pattern = regex::Regex::new(r"(?m)^LIBRARY_TEST_UNITS=(\d+)$").unwrap();
    let units: Vec<_> = pattern
        .captures_iter(&script)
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
fn the_loom_lane_builds_at_its_unit_count_and_names_it_in_its_pins() {
    let lane = Lane::new();
    let mut command = loom(&lane, "credit_model");
    command
        .env("STUB_ENV_DUMP", lane.path("cargo-env.txt"))
        .env("STUB_EXIT", "124")
        .env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1");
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
            env.get("CARGO_PROFILE_RELEASE_CODEGEN_UNITS")
        ),
        (Some(&"--cfg loom"), Some(&"16"))
    );
    let pins = newlines(lane.read("evidence/pins.txt"));
    assert!(
        pins.contains("- release codegen units 16 (CARGO_PROFILE_RELEASE_CODEGEN_UNITS)\n"),
        "{pins:?}"
    );
}

#[test]
fn every_documented_loom_command_names_the_lanes_unit_count() {
    let units = library_test_units();
    let lane = Lane::new();
    let mut git = lane.command("git");
    // Git searches this source too; the fragments put the complete pattern only in the binary.
    let pattern = concat!("RUSTFLAGS=", r#""--cfg loom" .*cargo test .*--release"#);
    git.current_dir(top())
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .args(["grep", "-n", "-E", pattern, "--", "crates"]);
    let found = lane.run(git);
    assert_eq!(found.code, Some(0), "{found:?}");
    let lines = record_lines(found.stdout);
    assert!(lines.len() >= 14, "{lines:?}");
    let expected = format!(
        r#"RUSTFLAGS="--cfg loom" CARGO_PROFILE_RELEASE_CODEGEN_UNITS={units} cargo test "#
    );
    for line in lines {
        assert!(line.contains(&expected), "{line}");
    }
}

/// A function of the lane script that hands Cargo `--release` builds a test target holding the
/// library's whole module tree, so its build takes the codegen units the orderings tool pins.
#[test]
fn every_tool_that_builds_the_library_test_target_in_release_names_one_unit_count() {
    let units = library_test_units();
    for (path, pattern) in [
        (
            "crates/kestrike-tools/src/tools/weaken_orderings/pins.rs",
            r#"(?m)^pub\(super\) const LIBRARY_TEST_UNITS: &str = "(\d+)";$"#,
        ),
        (
            "scripts/scan-tag-compare.py",
            r#"(?m)^CODEGEN_UNITS = "(\d+)"$"#,
        ),
        (
            "scripts/reproduce-test.py",
            r#"(?m)^LIBRARY_TEST_UNITS = "(\d+)"$"#,
        ),
    ] {
        let text = newlines(fs::read_to_string(top().join(path)).unwrap());
        let declared: Vec<&str> = regex::Regex::new(pattern)
            .unwrap()
            .captures_iter(&text)
            .map(|row| row.get(1).unwrap().as_str())
            .collect();
        assert_eq!(declared, [units.as_str()], "the unit count of {path}");
    }
    let script = newlines(fs::read_to_string(top().join(SCRIPT)).unwrap());
    let release = regex::Regex::new(r"\s--release\s").unwrap();
    let mut releasing: Vec<(&str, &str)> = regex::Regex::new(r"(?ms)^(\w+)\(\) \{\n(.*?)^\}$")
        .unwrap()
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
    let set = regex::Regex::new(r#"CARGO_PROFILE_RELEASE_CODEGEN_UNITS="?\$LIBRARY_TEST_UNITS\b"#)
        .unwrap();
    for (name, body) in releasing {
        assert!(set.is_match(body), "{name} sets no unit count on its build");
    }
}
