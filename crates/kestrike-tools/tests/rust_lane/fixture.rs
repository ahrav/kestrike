//! Git discovers the fixture repository from its working directory. A stop targets the child PID after the marker becomes nonempty.
//! [`stop_at`] returns after the stopped command and every process that carries the lane's marker have ended.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use crate::pre_push_checks::push::{Run, signal};
use crate::restart::shell_word;
use crate::rust_lane::{LIMIT, Lane};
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
    command
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_CONFIG_COUNT", "2")
        .env("GIT_CONFIG_KEY_0", "core.excludesFile")
        .env("GIT_CONFIG_VALUE_0", "/dev/null")
        .env("GIT_CONFIG_KEY_1", "core.attributesFile")
        .env("GIT_CONFIG_VALUE_1", "/dev/null");
}

pub(crate) const INIT: [&str; 3] = ["init", "--quiet", "--template="];

fn git_command(lane: &Lane, root: &Path) -> Command {
    let mut command = lane.launched("git");
    git_env(&mut command);
    crate::git_support::unmaintained(&mut command);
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
        ]);
    command
}

#[track_caller]
pub(crate) fn git(lane: &Lane, root: &Path, args: &[&str]) -> String {
    let mut command = git_command(lane, root);
    command.args(args);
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
    lane.assert_no_remaining_processes(LIMIT.saturating_sub(started.elapsed()), "the stopped lane");
    let (status, stdout, stderr) = child.wait(LIMIT.saturating_sub(started.elapsed()));
    Run {
        code: status.code(),
        stdout,
        stderr,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rust_lane::scanned;
    use crate::rust_lane_hosts::{new_dir, new_file};

    #[test]
    fn stop_at_returns_after_a_process_the_stopped_command_left_in_another_session_has_ended() {
        let lane = Lane::new();
        let marker = lane.path("ready");
        let mut command = lane.command("bash");
        command
            .arg("-c")
            .arg(concat!(
                "setsid sleep 3 < /dev/null > /dev/null 2>&1 &\n",
                "trap 'exit 143' TERM\n",
                "echo ready > \"$1\"\n",
                "while :; do sleep 0.05; done\n",
            ))
            .arg("bash")
            .arg(&marker);
        let run = stop_at(&lane, command, &marker, libc::SIGTERM);
        assert_eq!(run.code, Some(143), "{run:?}");
        assert_eq!(
            scanned(lane.marker()).expect("/proc lists the lane's processes"),
            Vec::<libc::pid_t>::new(),
            "the sleeper ended before the stop returned"
        );
    }

    #[test]
    fn a_host_template_does_not_reach_the_fixture_repository() {
        let lane = Lane::new();
        let template = lane.path("template");
        new_dir(&template);
        new_dir(&template.join("info"));
        new_file(&template.join("info/exclude"), b"planted\n");
        for (name, words, reached) in [
            ("fixture", &INIT[..], false),
            ("plain", &["init", "--quiet"][..], true),
        ] {
            let root = lane.path(name);
            new_dir(&root);
            let mut command = git_command(&lane, &root);
            command.env("GIT_TEMPLATE_DIR", &template).args(words);
            let run = lane.run(command);
            assert_eq!(run.code, Some(0), "{name}: {run:?}");
            assert!(root.join(".git/HEAD").is_file(), "{name}");
            let exclude = root.join(".git/info/exclude");
            if reached {
                assert_eq!(lane.read_path(&exclude), "planted\n", "{name}");
            } else {
                assert!(!root.join(".git/info").exists(), "{name}");
            }
        }
    }
}
