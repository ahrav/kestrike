//! These cases exercise `qualified-envelope` through the tools binary.

#![cfg(target_os = "linux")]

mod deadlines;

use std::fs::{self, File};
use std::process::{Command, Stdio};

use crate::pre_push_checks::file_size::started;
use crate::pre_push_checks::push::{BINARY, finished, top};
use crate::weaken_orderings::Scratch;

fn command() -> Command {
    let mut cmd = Command::new(BINARY);
    cmd.arg(top())
        .arg("qualified-envelope")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

#[test]
fn help_returns_120_when_the_file_size_limit_prevents_the_append() {
    let dir = Scratch::new("envelope-stream");
    let help = "usage: qualified-envelope [-h] {asan,qemu,minutes}\n\nWrite an enveloped domain's envelope.\n";
    let mut bounds = libc::rlimit64 {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `bounds` is writable for one `rlimit64` throughout the call.
    assert_eq!(
        unsafe { libc::getrlimit64(libc::RLIMIT_FSIZE, &mut bounds) },
        0
    );
    for limit in [Some(0), None] {
        let path = dir.0.join(if limit.is_some() {
            "limited"
        } else {
            "control"
        });
        let file = File::options()
            .append(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let mut cmd = command();
        cmd.arg("--help");
        let append = limit.is_some() || bounds.rlim_cur >= help.len() as u64;
        if append {
            cmd.stdout(file);
        }
        started(&mut cmd, libc::SIG_DFL, limit);
        let run = finished(cmd.spawn().unwrap().into());
        let output = fs::read(&path).unwrap();
        if limit.is_some() {
            assert_eq!(run.code, Some(120));
            assert!(output.is_empty());
            assert!(
                run.stderr
                    .contains("qualified-envelope: standard output: File too large"),
                "{}",
                run.stderr
            );
        } else {
            assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
            let output = if append {
                &output
            } else {
                run.stdout.as_bytes()
            };
            assert_eq!(output, help.as_bytes());
        }
    }
}

#[test]
fn a_read_only_output_descriptor_reports_a_write_failure() {
    let dir = Scratch::new("envelope-readonly");
    let path = dir.0.join("stream");
    File::create_new(&path).unwrap();
    for stdout in [true, false] {
        let mut cmd = command();
        let read = File::open(&path).unwrap();
        if stdout {
            cmd.arg("--help").stdout(read);
        } else {
            cmd.arg("unknown").stderr(read);
        }
        let run = finished(cmd.spawn().unwrap().into());
        assert_eq!(run.code, Some(120));
        if stdout {
            assert!(
                run.stderr
                    .contains("qualified-envelope: standard output: Bad file descriptor")
            );
        }
    }
    assert_eq!(fs::metadata(path).unwrap().len(), 0);
}
