#![cfg(unix)]

use std::fs::File;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const FUNCTION: &str = "fn listed() {}\n";
const UNPARSED: &str = "fn (\n";

fn listed(source: &str, stdout: Stdio, stderr: Stdio) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_source-anchors"))
        .stdin(Stdio::piped())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(source.as_bytes()).unwrap();
    drop(input);
    child.wait_with_output().unwrap()
}

/// `closed_pipe` returns the write end only after a probe write fails with a broken pipe. A child that another
/// case forks while both ends are open holds a copy of the read end until its `execve`, so the probe repeats for
/// up to ten seconds.
fn closed_pipe() -> File {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let mut writer = File::from(OwnedFd::from(writer));
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        match writer.write(b"x") {
            Err(refusal) => {
                assert_eq!(refusal.kind(), std::io::ErrorKind::BrokenPipe);
                return writer;
            }
            Ok(_) => assert!(Instant::now() < until, "the pipe's read end stayed open"),
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn refused_listing(stdout: File) -> (Option<i32>, bool) {
    let output = listed(FUNCTION, Stdio::from(stdout), Stdio::piped());
    let said = String::from_utf8_lossy(&output.stderr);
    let named = said.starts_with("source-anchors: standard output: ") && said.lines().count() == 1;
    (output.status.code(), named)
}

/// A descriptor opened for reading answers a write with `EBADF`, which the standard library's `Stdout` reports
/// as a write that succeeded.
#[test]
fn a_listing_that_a_read_only_standard_output_refuses_exits_2_and_names_the_stream() {
    let reader = File::open("/dev/null").unwrap();
    assert_eq!(refused_listing(reader), (Some(2), true));
}

#[test]
fn a_listing_whose_reader_has_gone_exits_2_and_names_the_stream() {
    assert_eq!(refused_listing(closed_pipe()), (Some(2), true));
}

#[test]
fn a_listing_into_a_full_device_exits_2_and_names_the_stream() {
    let full = File::options().write(true).open("/dev/full").unwrap();
    assert_eq!(refused_listing(full), (Some(2), true));
}

#[test]
fn a_refusal_whose_line_standard_error_refuses_exits_2_and_lists_nothing() {
    let output = listed(UNPARSED, Stdio::piped(), Stdio::from(closed_pipe()));
    let listing = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!((output.status.code(), listing.as_str()), (Some(2), ""));
}

#[test]
fn open_streams_take_the_listing_at_0_and_the_refusal_at_2() {
    let output = listed(FUNCTION, Stdio::piped(), Stdio::piped());
    let listing = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!(
        (output.status.code(), listing.as_str(), &output.stderr[..]),
        (Some(0), "production\titem\tfn listed\n", &b""[..])
    );
    let refused = listed(UNPARSED, Stdio::piped(), Stdio::piped());
    let said = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(
        (refused.status.code(), &refused.stdout[..]),
        (Some(2), &b""[..])
    );
    assert!(
        said.starts_with("source-anchors: the source does not parse as Rust: "),
        "{said}"
    );
}
