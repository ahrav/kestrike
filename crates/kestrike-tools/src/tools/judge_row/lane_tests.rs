//! The lane's unit cases: the command of a selection, the values held with the lane script and
//! the workflow, and the run of a command under a limit.

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use super::{Ended, PROFILE, Selection, command, ended, pin};
use crate::paths::tests::Scratch;

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

#[test]
fn the_command_names_the_target_and_each_selected_test_exactly() {
    let selected = |target: &str, tests: &[&str]| Selection {
        target: target.to_owned(),
        tests: tests.iter().map(|&test| test.to_owned()).collect(),
    };
    let library = command(&selected("lib", &["a::b", "a::c"])).join(" ");
    assert_eq!(
        library,
        "cargo test --locked -p kestrike --lib -- --exact a::b a::c"
    );
    let target = command(&selected("net_unit", &["a::b"])).join(" ");
    assert_eq!(
        target,
        "cargo test --locked -p kestrike --test net_unit -- --exact a::b"
    );
}

/// The judge's two profile values are the pair `workspace` of the lane script exports for its
/// suite, and the workflow's text gives the judge one pin.
#[test]
fn the_profile_values_are_the_lane_script_s_and_the_workflow_pins_one_toolchain() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lane = fs::read_to_string(top.join("scripts/rust-lane.sh")).expect("the lane script");
    let [(level, one), (debug, tables)] = PROFILE;
    let exported = format!("export {level}={one} {debug}={tables}");
    assert!(
        lane.lines().any(|line| line.trim() == exported),
        "{exported}"
    );
    let workflow = fs::read_to_string(top.join(".github/workflows/agent-checks.yml"));
    let workflow = workflow.expect("the workflow");
    let pinned = pin(&workflow).expect("one pin");
    assert!(!pinned.is_empty());
    assert!(pin("env:\n").is_err(), "a text without a pin");
    let twice = format!("{workflow}\n  STABLE: \"{pinned}\"\n");
    assert!(pin(&twice).is_err(), "a text with two pins");
}

/// A command ends with its own status, 128 plus the number of the signal that ended it, or 127
/// where it did not start. At its limit the judge stops it with the group it led: a member that
/// the leader left behind writes no marker once the stop has returned.
#[test]
fn a_command_ends_with_its_status_or_at_its_limit_with_its_whole_group_stopped() {
    let scratch = Scratch::new("judge-row");
    let files = [scratch.0.join("out"), scratch.0.join("err")];
    let environ: crate::environ::Environ = std::env::vars_os().collect();
    let run = |argv: &[OsString], seconds: u64| {
        let streams = [files[0].as_path(), files[1].as_path()];
        ended(
            argv,
            &scratch.0,
            streams,
            &environ,
            Duration::from_secs(seconds),
        )
    };
    let shell = |script: &str| words(&["/bin/sh", "-c", script]);
    assert_eq!(run(&shell("echo said; exit 7"), 60), Ok(Ended::Status(7)));
    assert_eq!(fs::read_to_string(&files[0]).expect("the stream"), "said\n");
    assert_eq!(run(&shell("kill -KILL $$"), 60), Ok(Ended::Status(137)));

    let marker = scratch.0.join("late");
    let held = format!("(sleep 3; : > '{}') & sleep 600", marker.display());
    let started = Instant::now();
    assert_eq!(run(&shell(&held), 1), Ok(Ended::Limit));
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "the stop outlasted its graces"
    );
    std::thread::sleep(Duration::from_secs(4).saturating_sub(started.elapsed()));
    assert!(!marker.exists(), "a member of the group outlived the stop");

    let absent = [scratch.0.join("absent").into_os_string()];
    assert_eq!(run(&absent, 60), Ok(Ended::Status(127)));
    let reason = fs::read_to_string(&files[1]).expect("the stream");
    assert!(reason.contains("is not started: "), "{reason}");
}
