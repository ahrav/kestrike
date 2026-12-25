//! `campaign-monitor` cases test each condition on stdout and stderr separately: `/dev/full`, which fails
//! each write with `ENOSPC`; a pipe whose read end is closed, which fails each write with `EPIPE`; and a
//! descriptor closed at the start, which the program's runtime opens on the null device.

use std::fs;
use std::io::Write as _;
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_campaign-monitor");
const FULL: &str = "/dev/full";
const PIPE: &str = "a closed pipe";
const CLOSED: &str = "a closed descriptor";
const LINE: &str = "campaign-monitor: standard output: ";

#[derive(Clone, Copy, Debug)]
enum Stream {
    Output,
    Errors,
}

fn full() -> fs::File {
    fs::OpenOptions::new()
        .write(true)
        .open(FULL)
        .expect("premise: /dev/full opens for writing")
}

/// `closed_pipe` returns the write end of a pipe whose read end is closed, after a probe write fails with
/// `EPIPE`. A child that another case forks while both ends are open holds a copy of the read end until its
/// `execve`.
fn closed_pipe() -> fs::File {
    let (reader, writer) = std::io::pipe().expect("premise: a pipe");
    drop(reader);
    let mut writer = fs::File::from(std::os::fd::OwnedFd::from(writer));
    let until = Instant::now() + Duration::from_secs(10);
    let refusal = loop {
        match writer.write(b"x") {
            Err(refusal) => break refusal,
            Ok(_) => assert!(
                Instant::now() < until,
                "premise: the pipe's read end stayed open for ten seconds"
            ),
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(
        refusal.raw_os_error(),
        Some(libc::EPIPE),
        "premise: a pipe whose reader has gone"
    );
    writer
}

fn refuse(command: &mut Command, stream: Stream, what: &str) {
    let descriptor = match stream {
        Stream::Output => 1,
        Stream::Errors => 2,
    };
    let sink = match what {
        FULL => full(),
        PIPE => closed_pipe(),
        _ => {
            // SAFETY: The hook calls the async-signal-safe `close` between fork and exec.
            unsafe {
                command.pre_exec(move || match libc::close(descriptor) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                });
            }
            return;
        }
    };
    match stream {
        Stream::Output => command.stdout(sink),
        Stream::Errors => command.stderr(sink),
    };
}

fn monitor(args: &[&str]) -> Command {
    let mut command = Command::new(BIN);
    command.args(args).env_clear().stdin(Stdio::null());
    command
}

fn over(args: &[&str], stream: Stream) -> [(&'static str, Output); 3] {
    [FULL, PIPE, CLOSED].map(|what| {
        let mut command = monitor(args);
        refuse(&mut command, stream, what);
        (what, command.output().expect("the program runs"))
    })
}

fn snapshot(name: &str, failure_groups: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let path = dir.join(format!("campaign-monitor-streams-{name}.json"));
    let text = format!(
        r#"{{"format": 1, "observed_ms": 5, "state": "/s", "config": null, "probes": 0,
            "held_probes": [], "space": {{"free_bytes": 1099511627776, "free_inodes": 1000000}},
            "jobs": [], "findings": [], "failure_groups": [{failure_groups}]}}"#
    );
    fs::write(&path, text).expect("the snapshot");
    path
}

fn one_line(run: &Output, what: &str) {
    let printed = String::from_utf8_lossy(&run.stderr);
    assert!(
        printed.starts_with(LINE) && printed.ends_with('\n') && printed.lines().count() == 1,
        "{what}: one line on standard error that names standard output: {printed:?}"
    );
}

#[test]
fn a_line_that_standard_error_refuses_leaves_the_usage_status_and_the_terminal_status() {
    let quiet = snapshot("errors-quiet", "");
    let quiet = quiet.to_str().expect("a text path");
    let words: [(&[&str], i32); 2] = [(&["--bogus"], 64), (&["--file", quiet, "--no-history"], 5)];
    for (args, status) in words {
        let open = monitor(args).output().expect("the program runs");
        assert_eq!(
            (open.status.code(), open.stderr.is_empty()),
            (Some(status), false),
            "premise: {args:?} over open streams: {open:?}"
        );
        for (what, run) in over(args, Stream::Errors) {
            assert_eq!(
                (run.status.code(), run.stdout.as_slice()),
                (Some(status), open.stdout.as_slice()),
                "{args:?} with standard error on {what}: {run:?}"
            );
        }
    }
}

#[test]
fn a_help_text_that_standard_output_refuses_exits_6_with_one_line_on_standard_error() {
    for word in ["-h", "--help"] {
        let open = monitor(&[word]).output().expect("the program runs");
        assert_eq!(
            (
                open.status.code(),
                open.stdout.as_slice(),
                open.stderr.as_slice()
            ),
            (Some(0), campaign_monitor::cli::USAGE.as_bytes(), &[][..]),
            "premise: {word} over open streams"
        );
        for (what, run) in over(&[word], Stream::Output) {
            match what {
                CLOSED => assert_eq!(
                    (run.status.code(), run.stderr.as_slice()),
                    (Some(0), &[][..]),
                    "{word} with standard output on {what}"
                ),
                _ => {
                    assert_eq!(run.status.code(), Some(6), "{word} on {what}: {run:?}");
                    one_line(&run, what);
                }
            }
        }
        for (what, run) in over(&[word], Stream::Errors) {
            assert_eq!(
                (run.status.code(), run.stdout.as_slice()),
                (Some(0), campaign_monitor::cli::USAGE.as_bytes()),
                "{word} with standard error on {what}"
            );
        }
        let both = (monitor(&[word]).stdout(full()).stderr(full())).status();
        assert_eq!(
            both.expect("the program runs").code(),
            Some(6),
            "{word} with both streams on {FULL}"
        );
    }
}

#[test]
fn a_check_report_that_standard_output_refuses_exits_6_with_no_signal_and_2_with_a_critical_one() {
    let quiet = snapshot("output-quiet", "");
    let critical = snapshot(
        "output-critical",
        r#"{"kind": "violation", "identity": "02aa", "findings": [], "profiles": ["get"],
            "runs": [0], "unresolved": 1}"#,
    );
    for (path, signals, refused) in [(&quiet, 0, 6), (&critical, 2, 2)] {
        let path = path.to_str().expect("a text path");
        let args = ["check", "--file", path, "--no-history", "--json"];
        let open = monitor(&args).output().expect("the program runs");
        assert_eq!(
            (
                open.status.code(),
                open.stdout.is_empty(),
                open.stderr.as_slice()
            ),
            (Some(signals), false, &[][..]),
            "premise: a report over open streams: {open:?}"
        );
        for (what, run) in over(&args, Stream::Output) {
            match what {
                CLOSED => assert_eq!(
                    (run.status.code(), run.stderr.as_slice()),
                    (Some(signals), &[][..]),
                    "signals of exit {signals} with standard output on {what}"
                ),
                _ => {
                    assert_eq!(
                        run.status.code(),
                        Some(refused),
                        "signals of exit {signals} with standard output on {what}: {run:?}"
                    );
                    one_line(&run, what);
                }
            }
        }
        for (what, run) in over(&args, Stream::Errors) {
            assert_eq!(
                (run.status.code(), run.stdout.as_slice()),
                (Some(signals), open.stdout.as_slice()),
                "signals of exit {signals} with standard error on {what}"
            );
        }
    }
    let text = [
        "check",
        "--file",
        quiet.to_str().expect("a text path"),
        "--no-history",
    ];
    for (what, run) in over(&text, Stream::Output) {
        assert_eq!(
            (run.status.code(), run.stderr.as_slice()),
            (Some(0), &[][..]),
            "a text report of no signal owes standard output no byte, on {what}"
        );
    }
}
