//! The tests run the built binary's `bounded-start` in a process of its own. The stand-in `git` that
//! the tool `scan-research-artifacts` starts writes a marker that records its start.

use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use super::support::{Ran, Scratch, finished, supervisor};
use crate::process_support::Pinned;

const SCAN: &str = "scan-research-artifacts";

const BOUNDED: [&str; 6] = ["--seconds", "30", "--bytes", "4096", "--", SCAN];

/// `DEFAULTS` runs the supervisor through `/usr/bin/env` with HUP, INT and TERM reset to their
/// default dispositions before the supervisor installs its handlers.
const DEFAULTS: [&str; 2] = ["/usr/bin/env", "--default-signal=HUP,INT,TERM"];

fn marking(scratch: &Scratch) -> PathBuf {
    let ran = scratch.path().join("ran");
    let body = format!("printf 'ran\\n' >> '{}'\nexit 1\n", ran.display());
    scratch.stand_in("git", &body);
    ran
}

/// `held` runs `command` with its standard input on a pipe that the case holds until the exit.
fn held(mut command: Command) -> Ran {
    let mut child = command
        .stdin(Stdio::piped())
        .spawn()
        .expect("the supervisor starts");
    let input = child.stdin.take();
    let ran = finished(child);
    drop(input);
    ran
}

fn refused(ran: &Ran, reason: &str) {
    assert_eq!(ran.status.code(), Some(125), "{ran:?}");
    assert_eq!(ran.stderr, format!("bounded-start: {reason}\n"));
    assert_eq!(ran.stdout, b"");
}

/// The default-SIGCHLD control reaches the stand-in `git`, so the missing marker under the
/// ignored disposition shows that no start was made.
#[test]
fn an_ignored_sigchld_is_refused_ahead_of_any_start() {
    let rows = [
        ("--ignore-signal=CHLD", false),
        ("--default-signal=CHLD", true),
    ];
    for (disposition, starts) in rows {
        let scratch = Scratch::new();
        let ran = marking(&scratch);
        let run = held(supervisor(
            &scratch,
            &["/usr/bin/env", disposition],
            &BOUNDED,
        ));
        if starts {
            assert_eq!(run.status.code(), Some(2), "{run:?}");
        } else {
            refused(
                &run,
                "SIGCHLD is ignored, so the child's exit cannot be read",
            );
        }
        assert_eq!(fs::read(&ran).is_ok(), starts, "{disposition}");
    }
}

#[test]
fn an_unknown_tool_name_passes_the_binary_s_own_refusal_and_exit_2_on() {
    let scratch = Scratch::new();
    let args = ["--seconds", "30", "--bytes", "4096", "--", "no-such-tool"];
    let run = held(supervisor(&scratch, &[], &args));
    assert_eq!(run.status.code(), Some(2), "{run:?}");
    assert_eq!(run.stdout, b"");
    let opening = "kestrike-tools: no tool is named no-such-tool; the tools are ";
    let line = run.stderr.strip_prefix(opening);
    assert!(
        line.is_some_and(|line| line.ends_with('\n') && line.lines().count() == 1),
        "{run:?}"
    );
}

/// The case signals the supervisor through the process descriptor of the child it holds unreaped,
/// after the stand-in `git` writes its byte to the FIFO.
#[test]
fn a_signal_the_supervisor_takes_ends_the_tool_and_its_descendants() {
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        let scratch = Scratch::new();
        let (mut holders, fifo) = scratch.holders("holders");
        let body = format!(
            "exec 3>'{}'\nprintf x >&3\n/bin/sleep 300 &\nexec /bin/sleep 300\n",
            fifo.display()
        );
        scratch.stand_in("git", &body);
        let args = ["--seconds", "120", "--bytes", "4096", "--", SCAN];
        let mut child = supervisor(&scratch, &DEFAULTS, &args)
            .stdin(Stdio::piped())
            .spawn()
            .expect("the supervisor starts");
        let input = child.stdin.take();
        assert!(holders.started(), "the stand-in runs");
        let pinned = Pinned::child(&child);
        assert!(pinned.signal(signal).expect("the signal is sent"));
        pinned.released();
        let run = finished(child);
        drop(input);
        refused(&run, &format!("took signal {signal}"));
        assert!(holders.ended(), "the tool's group is gone");
    }
}

/// The open, empty pipe is the control: its marker confirms that the stand-in records a start.
#[test]
fn a_standard_input_at_its_end_or_holding_a_byte_is_refused_ahead_of_any_start() {
    let closed = ["/bin/sh", "-c", "exec \"$0\" \"$@\" <&-"];
    let at_end = "standard input is at its end or holds a byte";
    for row in ["closed", "null", "byte", "open"] {
        let scratch = Scratch::new();
        let ran = marking(&scratch);
        let wrapper: &[&str] = if row == "closed" { &closed } else { &[] };
        let mut command = supervisor(&scratch, wrapper, &BOUNDED);
        let (reader, mut writer) = io::pipe().expect("the requester's pipe is made");
        if row == "byte" {
            writer.write_all(b"x").expect("the byte is sent");
        }
        match row {
            "null" => command.stdin(Stdio::null()),
            "closed" => &mut command,
            _ => command.stdin(reader),
        };
        let child = command.spawn().expect("the supervisor starts");
        drop(command);
        let run = finished(child);
        drop(writer);
        if row == "open" {
            assert_eq!(run.status.code(), Some(2), "{run:?}");
        } else {
            refused(&run, at_end);
        }
        assert_eq!(fs::read(&ran).is_ok(), row == "open", "{row}");
    }
}

#[test]
fn a_byte_from_the_requester_while_the_tool_runs_ends_the_start() {
    let scratch = Scratch::new();
    let (mut holders, fifo) = scratch.holders("holders");
    let body = format!(
        "exec 3>'{}'\nprintf x >&3\nexec /bin/sleep 300\n",
        fifo.display()
    );
    scratch.stand_in("git", &body);
    let mut child = supervisor(&scratch, &[], &BOUNDED)
        .stdin(Stdio::piped())
        .spawn()
        .expect("the supervisor starts");
    let mut input = child.stdin.take().expect("standard input is a pipe");
    assert!(holders.started(), "the stand-in runs");
    input.write_all(b"x").expect("the byte is sent");
    let run = finished(child);
    drop(input);
    refused(
        &run,
        "the requester's end of standard input closed or sent a byte",
    );
    assert!(holders.ended(), "the tool's group is gone");
}

#[test]
fn the_command_line_s_refusals_start_nothing() {
    let usage =
        "usage: bounded-start [-h] --seconds SECONDS --bytes BYTES -- TOOL [ARGUMENT ...]\n";
    let rows: [(&[&str], i32, String); 10] = [
        (
            &["--seconds", "1", "--bytes", "1", "--"],
            2,
            "the following arguments are required: TOOL".to_owned(),
        ),
        (
            &["--seconds", "1", "--", SCAN],
            2,
            "the following arguments are required: --bytes".to_owned(),
        ),
        (
            &["--seconds", "1", "--bytes", "1", "extra", "--", SCAN],
            2,
            "unrecognized arguments: extra".to_owned(),
        ),
        (
            &["--seconds", "one", "--bytes", "1", "--", SCAN],
            2,
            "argument --seconds: invalid int value: 'one'".to_owned(),
        ),
        (
            &["--seconds", "1", "--bytes", "1", "--", "bounded-start"],
            125,
            "the tool bounded-start would start itself".to_owned(),
        ),
        (
            &["--seconds", "0", "--bytes", "1", "--", SCAN],
            125,
            "--seconds 0 is not above zero".to_owned(),
        ),
        (
            &["--seconds=-3", "--bytes", "1", "--", SCAN],
            125,
            "--seconds -3 is not above zero".to_owned(),
        ),
        (
            &[
                "--seconds",
                "18446744073709551615",
                "--bytes",
                "1",
                "--",
                SCAN,
            ],
            125,
            "--seconds 18446744073709551615 lies past the range of the monotonic clock".to_owned(),
        ),
        (
            &[
                "--seconds",
                "99999999999999999999",
                "--bytes",
                "1",
                "--",
                SCAN,
            ],
            125,
            "--seconds 99999999999999999999 lies past the range of the monotonic clock".to_owned(),
        ),
        (
            &["--seconds", "1", "--bytes=-1", "--", SCAN],
            125,
            "--bytes -1 is below zero".to_owned(),
        ),
    ];
    for (args, code, reason) in rows {
        let scratch = Scratch::new();
        let ran = marking(&scratch);
        let run = held(supervisor(&scratch, &[], args));
        assert_eq!(run.status.code(), Some(code), "{args:?}: {run:?}");
        let text = if code == 2 {
            format!("{usage}bounded-start: error: {reason}\n")
        } else {
            format!("bounded-start: {reason}\n")
        };
        assert_eq!(run.stderr, text, "{args:?}");
        assert_eq!(run.stdout, b"", "{args:?}");
        assert!(fs::read(&ran).is_err(), "{args:?} starts nothing");
    }
    let scratch = Scratch::new();
    let ran = marking(&scratch);
    let run = held(supervisor(&scratch, &[], &["--help"]));
    assert_eq!(run.status.code(), Some(0), "{run:?}");
    assert!(
        String::from_utf8_lossy(&run.stdout).starts_with(usage),
        "{run:?}"
    );
    assert!(fs::read(&ran).is_err(), "the help starts nothing");
}

#[test]
fn the_supervisor_s_address_space_limit_reaches_the_tool_s_children() {
    let scratch = Scratch::new();
    let limits = scratch.path().join("limits");
    let body = format!(
        "/usr/bin/grep '^Max address space' /proc/self/limits > '{}'\nexit 1\n",
        limits.display()
    );
    scratch.stand_in("git", &body);
    let bound = "68719476736";
    let wrapper = ["/usr/bin/prlimit", "--as=68719476736:68719476736"];
    let run = held(supervisor(&scratch, &wrapper, &BOUNDED));
    assert_eq!(run.status.code(), Some(2), "{run:?}");
    let read = fs::read_to_string(&limits).expect("the stand-in wrote its limit");
    let words: Vec<&str> = read.split_whitespace().collect();
    assert_eq!(words, ["Max", "address", "space", bound, bound, "bytes"]);
}
