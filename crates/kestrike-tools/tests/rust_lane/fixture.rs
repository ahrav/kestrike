//! Git discovers the fixture repository from its working directory. A stop targets the child PID after the marker becomes nonempty.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use crate::pre_push_checks::push::{Run, signal};
use crate::restart::shell_word;
use crate::rust_lane::{LIMIT, Lane, scanned};
use crate::rust_lane_hosts::{lane_copy, new_file};

pub(crate) fn copy_with_cpu(lane: &Lane, root: &Path, cpuinfo: &str, swaps: &[(&str, &str)]) {
    let cpu = lane.path("cpuinfo");
    new_file(&cpu, cpuinfo.as_bytes());
    let operand = format!("\n    {})", shell_word(&cpu));
    let mut edits = vec![("\n    /proc/cpuinfo)", operand.as_str())];
    edits.extend_from_slice(swaps);
    lane_copy(root, &edits);
}

pub(crate) fn git_env(command: &mut Command) {
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"GIT_") {
            command.env_remove(key);
        }
    }
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_CONFIG_COUNT", "2")
        .env("GIT_CONFIG_KEY_0", "core.excludesFile")
        .env("GIT_CONFIG_VALUE_0", "/dev/null")
        .env("GIT_CONFIG_KEY_1", "core.attributesFile")
        .env("GIT_CONFIG_VALUE_1", "/dev/null");
}

#[track_caller]
pub(crate) fn git(lane: &Lane, root: &Path, args: &[&str]) -> String {
    let mut command = lane.command("git");
    git_env(&mut command);
    command
        .current_dir(root)
        .env("GIT_CEILING_DIRECTORIES", lane.dir())
        .args([
            "-c",
            "user.name=lane",
            "-c",
            "user.email=lane@invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args);
    let run = lane.run(command);
    assert_eq!(run.code, Some(0), "git {args:?}: {run:?}");
    run.stdout.trim().into()
}

#[track_caller]
pub(crate) fn stop_at(lane: &Lane, command: Command, marker: &Path, stop: libc::c_int) -> Run {
    assert!(
        fs::symlink_metadata(marker)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound),
        "readiness marker must be absent before start: {}",
        marker.display()
    );
    let started = Instant::now();
    let child = lane.start(command);
    loop {
        match fs::metadata(marker) {
            Ok(file) if file.len() != 0 => break,
            Ok(_) => (),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => panic!("{}: {error}", marker.display()),
        }
        if child.ended() {
            let (status, stdout, stderr) = child.wait(LIMIT.saturating_sub(started.elapsed()));
            panic!(
                "lane exited {status} before writing {}: stdout {stdout:?}; stderr {stderr:?}",
                marker.display()
            );
        }
        assert!(
            started.elapsed() < LIMIT,
            "lane never wrote {}",
            marker.display()
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert!(!child.ended(), "lane exited before the stop");
    signal(child.pid(), stop);
    while !child.ended() {
        assert!(started.elapsed() < LIMIT, "lane did not end after the stop");
        thread::sleep(Duration::from_millis(10));
    }
    assert_quiet(lane, started);
    let (status, stdout, stderr) = child.wait(LIMIT.saturating_sub(started.elapsed()));
    Run {
        code: status.code(),
        stdout,
        stderr,
    }
}

#[track_caller]
fn assert_quiet(lane: &Lane, started: Instant) {
    loop {
        let found = scanned(lane.marker()).expect("process scan succeeds");
        if found.is_empty() {
            return;
        }
        assert!(started.elapsed() < LIMIT, "lane left processes {found:?}");
        thread::sleep(Duration::from_millis(10));
    }
}
