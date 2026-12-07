//! The Loom lane selects a library target by module. Its Cargo call record distinguishes a
//! version query from the two listings, and the last listing's environment gives the build flags.

#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::pre_push_checks::push::top;
use crate::rust_lane::Lane;

const SCRIPT: &str = "scripts/rust-lane.sh";

pub(crate) fn library_test_units() -> String {
    let script = fs::read_to_string(top().join(SCRIPT)).unwrap();
    let pattern = regex::Regex::new(r"(?m)^LIBRARY_TEST_UNITS=(\d+)$").unwrap();
    let units: Vec<_> = pattern
        .captures_iter(&script)
        .map(|row| row[1].to_owned())
        .collect();
    assert_eq!(units.len(), 1, "{units:?}");
    units.into_iter().next().unwrap()
}

fn loom(lane: &Lane, module: &str) -> Command {
    lane.lane(top(), Path::new(SCRIPT), &["loom", module])
}

fn calls(lane: &Lane, mut command: Command) -> (Option<i32>, String) {
    command
        .env("STUB_EXIT", "0")
        .env("STUB_ENV", lane.path("cargo-calls"));
    let step = lane.run(command);
    (step.code, lane.read("cargo-calls"))
}

#[test]
fn the_loom_lane_builds_the_crate_that_holds_its_module() {
    for (module, package) in [("credit_model", "kestrike"), ("kept_model", "kept-threads")] {
        let lane = Lane::new();
        let mut command = loom(&lane, module);
        command.env_remove("CARGO_ENCODED_RUSTFLAGS");
        let (_, record) = calls(&lane, command);
        let tree = format!(
            "encoded unset +1.99.0 tree --locked -p {package} -i loom --target all --depth 0 --prefix none"
        );
        let listing = format!(
            "encoded unset +1.99.0 test --locked -p {package} --lib --release {module} -- --list"
        );
        assert_eq!(
            record
                .lines()
                .filter(|s| s.contains(" tree "))
                .collect::<Vec<_>>(),
            [tree]
        );
        assert_eq!(
            record
                .lines()
                .filter(|s| s.contains(" test "))
                .collect::<Vec<_>>(),
            [&listing, &format!("{listing} --ignored")]
        );
    }
}

/// The search includes the recorded flags: ` test ` in a flag also counts as a build call.
#[test]
fn the_loom_lane_refuses_a_module_no_crate_holds() {
    for module in ["absent_model", "credit_model"] {
        let lane = Lane::new();
        let (code, record) = calls(&lane, loom(&lane, module));
        let builds = record
            .lines()
            .any(|s| s.contains(" test ") || s.contains(" tree "));
        if module == "absent_model" {
            assert_eq!(code, Some(1));
            assert!(
                lane.read("evidence/failure.txt")
                    .contains("no crate holds Loom module absent_model")
            );
            assert!(!builds, "{record}");
        } else {
            assert!(builds, "{record}");
        }
    }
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
    assert!(lane.read("evidence/failure.txt").contains("list failed"));
    let dump = lane.read("cargo-env.txt");
    let env: HashMap<_, _> = dump.lines().filter_map(|s| s.split_once('=')).collect();
    assert_eq!(
        (env["RUSTFLAGS"], env["CARGO_PROFILE_RELEASE_CODEGEN_UNITS"]),
        ("--cfg loom", "16")
    );
    assert!(
        lane.read("evidence/pins.txt")
            .contains("- release codegen units 16 (CARGO_PROFILE_RELEASE_CODEGEN_UNITS)\n")
    );
}

#[test]
fn every_documented_loom_command_names_the_lanes_unit_count() {
    let units = library_test_units();
    let lane = Lane::new();
    let mut git = lane.command("git");
    let pattern = concat!("RUSTFLAGS=", r#""--cfg loom" .*cargo test .*--release"#);
    git.current_dir(top())
        .args(["grep", "-n", "-E", pattern, "--", "crates"]);
    let found = lane.run(git);
    assert_eq!(found.code, Some(0), "{found:?}");
    assert!(found.stdout.lines().count() >= 14, "{found:?}");
    let expected = format!(
        r#"RUSTFLAGS="--cfg loom" CARGO_PROFILE_RELEASE_CODEGEN_UNITS={units} cargo test "#
    );
    for line in found.stdout.lines() {
        assert!(line.contains(&expected), "{line}");
    }
}
