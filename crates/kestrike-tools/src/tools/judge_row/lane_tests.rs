//! The lane's unit cases: the command of a selection, the environment of a run, the values held
//! with the lane script and the workflow, and the run of a command under a limit.

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use super::{Ended, PROFILE, Selection, command, ended, lane_environ, pin};
use crate::environ::{Environ, get};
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

/// A caller's variables that change the build, its place or the run's lines reach no command;
/// the judge's own values stand in their place, and every other variable passes.
#[test]
fn a_run_s_environment_holds_the_judge_s_values_and_none_of_the_caller_s_build_variables() {
    let caller: Environ = [
        ("PATH", "/usr/bin"),
        ("CARGO_HOME", "/home/cargo"),
        ("CARGO_BUILD_JOBS", "4"),
        ("CARGO_BUILD_BUILD_DIR", "/elsewhere"),
        ("CARGO_TARGET_DIR", "/elsewhere"),
        ("CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER", "runner"),
        ("CARGO_PROFILE_DEV_DEBUG_ASSERTIONS", "false"),
        ("CARGO_PROFILE_DEV_OPT_LEVEL", "3"),
        ("CARGO_TERM_COLOR", "always"),
        ("CARGO_TERM_QUIET", "true"),
        ("CARGO_ENCODED_RUSTFLAGS", "-Copt-level=3"),
        ("RUSTFLAGS", "-Copt-level=3"),
        ("RUSTC", "/elsewhere/rustc"),
        ("RUSTC_WRAPPER", "wrapper"),
        ("RUSTUP_TOOLCHAIN", "nightly"),
        ("RUST_TEST_NOCAPTURE", "1"),
    ]
    .map(|(name, value)| (OsString::from(name), OsString::from(value)))
    .to_vec();
    let environ = lane_environ(&caller, "1.99.0", Path::new("/scratch/target"));
    let held: Vec<(String, String)> = environ
        .iter()
        .map(|(name, value)| {
            let text = |word: &OsString| word.to_string_lossy().into_owned();
            (text(name), text(value))
        })
        .collect();
    let mut sorted: Vec<(&str, &str)> = held
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    sorted.sort_unstable();
    let expected = [
        ("CARGO_BUILD_BUILD_DIR", "/scratch/target"),
        ("CARGO_BUILD_JOBS", "4"),
        ("CARGO_HOME", "/home/cargo"),
        ("CARGO_PROFILE_DEV_DEBUG", "line-tables-only"),
        ("CARGO_PROFILE_DEV_OPT_LEVEL", "1"),
        ("CARGO_TARGET_DIR", "/scratch/target"),
        ("CARGO_TERM_COLOR", "never"),
        ("PATH", "/usr/bin"),
        ("RUSTUP_TOOLCHAIN", "1.99.0"),
    ];
    assert_eq!(sorted, expected);
    assert_eq!(get(&environ, "RUSTFLAGS"), None);
}

/// The judge's two profile values are the pair `workspace` of the lane script exports for its
/// suite, and the workflow's text gives the judge one pin.
#[test]
fn the_profile_values_are_the_workspace_lane_s_and_the_workflow_pins_one_toolchain() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lane = fs::read_to_string(top.join("scripts/rust-lane.sh")).expect("the lane script");
    let [(level, one), (debug, tables)] = PROFILE;
    let exported = format!("export {level}={one} {debug}={tables}");
    let body = lane.lines().skip_while(|line| *line != "workspace() {");
    let mut body = body.take_while(|line| *line != "}");
    assert!(
        body.any(|line| line.trim() == exported),
        "workspace exports no `{exported}`"
    );
    let workflow = fs::read_to_string(top.join(".github/workflows/agent-checks.yml"));
    let workflow = workflow.expect("the workflow");
    let pinned = pin(&workflow).expect("one pin");
    assert!(!pinned.is_empty());
    assert!(pin("env:\n").is_err(), "a text without a pin");
    let twice = format!("{workflow}\n  STABLE: \"{pinned}\"\n");
    assert!(pin(&twice).is_err(), "a text with two pins");
}

/// Whether the process `pid` has ended: its record is gone, or reads as a zombie's.
fn gone(pid: &str) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat
            .rsplit(')')
            .next()
            .is_some_and(|rest| rest.trim_start().starts_with('Z')),
        Err(_) => true,
    }
}

/// A command ends with its own status, 128 plus the number of the signal that ended it, or 127
/// where it did not start. At its limit the judge stops it with the group it led: a member the
/// leader started in the background has ended once the stop has returned.
#[test]
fn a_command_ends_with_its_status_or_at_its_limit_with_its_whole_group_stopped() {
    let scratch = Scratch::new("judge-row");
    let files = [scratch.0.join("out"), scratch.0.join("err")];
    let environ: Environ = std::env::vars_os().collect();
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

    let member = scratch.0.join("member");
    let held = format!("sleep 600 & echo $! > '{}'; sleep 600", member.display());
    let started = Instant::now();
    assert_eq!(run(&shell(&held), 1), Ok(Ended::Limit));
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "the stop outlasted its graces"
    );
    let member = fs::read_to_string(&member).expect("the member's id");
    let limit = Instant::now() + Duration::from_secs(30);
    while !gone(member.trim()) {
        assert!(
            Instant::now() < limit,
            "a member of the group outlived the stop"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    let absent = [scratch.0.join("absent").into_os_string()];
    assert_eq!(run(&absent, 60), Ok(Ended::Status(127)));
    let reason = fs::read_to_string(&files[1]).expect("the stream");
    assert!(reason.contains("is not started: "), "{reason}");
}
