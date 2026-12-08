//! These cases exercise `qualified-envelope` through the tools binary.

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
    let help = "usage: qualified-envelope [-h] {asan,qemu,minutes}";
    for limit in [Some(1), None] {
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
        file.set_len(1).unwrap();
        let mut cmd = command();
        cmd.arg("--help").stdout(file);
        started(&mut cmd, libc::SIG_DFL, limit);
        let run = finished(cmd.spawn().unwrap().into());
        let output = fs::read(&path).unwrap();
        if limit.is_some() {
            assert_eq!(run.code, Some(120));
            assert_eq!(output, [0]);
            assert!(
                run.stderr
                    .contains("qualified-envelope: standard output: File too large"),
                "{}",
                run.stderr
            );
        } else {
            assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
            assert!(
                output
                    .strip_prefix(&[0])
                    .unwrap()
                    .starts_with(help.as_bytes())
            );
        }
    }
}
