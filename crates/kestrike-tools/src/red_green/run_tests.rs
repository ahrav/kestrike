use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Output};

use super::{collected, settled, temp_root, write_new};
use crate::process::{Interrupt, Interrupted};

fn failed_output() -> Output {
    Output {
        status: ExitStatus::from_raw(1 << 8),
        stdout: Vec::new(),
        stderr: b"fatal\n".to_vec(),
    }
}

#[test]
fn a_signal_recorded_by_the_end_of_a_capture_takes_precedence_over_a_failed_git_step() {
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    assert!(matches!(
        settled(Ok(failed_output()), &interrupt),
        Err(Interrupted(libc::SIGTERM))
    ));
    assert!(matches!(
        settled(Err(io::Error::other("read")), &interrupt),
        Err(Interrupted(libc::SIGTERM))
    ));
    let quiet = Interrupt::new();
    let done = settled(Ok(failed_output()), &quiet)
        .expect("no signal is recorded")
        .expect("the capture succeeded");
    assert_eq!(done.code, 1);
    assert_eq!(done.stderr, b"fatal\n");
}

#[test]
fn a_whole_step_reads_both_pipes_past_their_buffers_in_the_calling_thread() {
    let script = "head -c 300000 /dev/zero; head -c 200000 /dev/zero >&2; exit 3";
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]);
    let output = collected(&mut command).expect("the child runs");
    assert_eq!(output.stdout.len(), 300_000);
    assert_eq!(output.stderr.len(), 200_000);
    assert_eq!(output.status.code(), Some(3));
    let mut missing = Command::new("/nonexistent/red-green-git");
    assert!(collected(&mut missing).is_err());
}

#[test]
fn the_temporary_root_is_tmpdir_when_set_and_not_empty() {
    assert_eq!(temp_root(None), PathBuf::from("/tmp"));
    assert_eq!(temp_root(Some(OsString::new())), PathBuf::from("/tmp"));
    assert_eq!(
        temp_root(Some(OsString::from("/scratch/t"))),
        PathBuf::from("/scratch/t")
    );
}

#[test]
fn a_new_file_whose_close_fails_returns_the_close_error() {
    let scratch = tempfile_dir();
    let path = scratch.join("receipt.json");
    let closed = write_new(&path, b"{}\n", |file| {
        drop(file);
        Err(io::Error::other("close failed"))
    });
    assert_eq!(
        closed.expect_err("the close fails").to_string(),
        "close failed"
    );
    assert_eq!(fs::read(&path).expect("the file stands"), b"{}\n");
    let again = write_new(&path, b"x", crate::fixtures::close);
    assert_eq!(
        again.expect_err("the name is taken").kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(&path).expect("the file stands"), b"{}\n");
    write_new(&scratch.join("other"), b"y", crate::fixtures::close).expect("a new name is written");
    fs::remove_dir_all(&scratch).expect("the scratch directory goes");
}

fn tempfile_dir() -> PathBuf {
    let parent = std::env::var_os("TMPDIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    crate::temp_dir::make_temp_dir("red-green-run-tests-", &parent).expect("a scratch directory")
}
