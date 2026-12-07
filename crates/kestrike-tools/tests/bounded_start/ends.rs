//! The tests run stand-ins through the library while the test case holds the requester pipe.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::process::{Command, Stdio};
use std::thread;

use kestrike_tools::bounded_start::{Ended, LINE, REFUSED, report, start};
use kestrike_tools::process::Interrupt;

use super::support::{Scratch, bounds, started};

/// A stand-in that holds the FIFO its first argument names, with a descendant that holds it too, and
/// stalls.
const STALLS: &str = "exec 3>\"$1\"\nprintf x >&3\n/bin/sleep 300 &\nexec /bin/sleep 300\n";

fn stopped(reason: &str) -> Ended {
    Ended::Stopped(reason.to_owned())
}

fn reported(ended: Ended) -> (u8, Vec<u8>, Vec<u8>) {
    let (mut out, out_end) = io::pipe().expect("a pipe for standard output");
    let (mut err, err_end) = io::pipe().expect("a pipe for standard error");
    let code = report(ended, out_end.as_fd(), err_end.as_fd());
    drop((out_end, err_end));
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    out.read_to_end(&mut stdout).expect("standard output reads");
    err.read_to_end(&mut stderr).expect("standard error reads");
    (code, stdout, stderr)
}

#[test]
fn a_descendant_that_outlives_its_leader_ends_with_the_leader_s_group_at_the_limit() {
    let scratch = Scratch::new();
    let (mut holders, fifo) = scratch.holders("holders");
    let tool = scratch.stand_in("tool", STALLS);
    let ended = started(&tool, &[fifo.to_str().expect("a UTF-8 path")], 1, 4096);
    assert_eq!(ended, stopped("the limit of 1 seconds passed"));
    assert!(
        holders.ended(),
        "neither the leader nor its descendant runs"
    );
}

/// A descendant that leads a session of its own stands outside the stop: after the leader's group
/// is gone, the reader of its FIFO sees `WouldBlock` while the descendant holds the write end.
#[test]
fn a_descendant_in_a_session_of_its_own_outlives_the_stop() {
    let scratch = Scratch::new();
    let (mut holders, fifo) = scratch.holders("holders");
    let (mut apart, alone) = scratch.holders("apart");
    let body = format!(
        "/usr/bin/setsid /bin/sh -c 'printf x >&4; exec /bin/sleep 5' 4>\"$2\" </dev/null >/dev/null 2>&1 &\n{STALLS}"
    );
    let tool = scratch.stand_in("tool", &body);
    let paths = [&fifo, &alone].map(|path| path.to_str().expect("a UTF-8 path"));
    let ended = started(&tool, &paths, 1, 4096);
    assert_eq!(ended, stopped("the limit of 1 seconds passed"));
    assert!(holders.ended(), "the leader's group is gone");
    assert!(
        apart.started() && apart.held(),
        "the session of its own still runs"
    );
    assert!(
        apart.ended(),
        "the descendant of a session of its own ends by itself"
    );
}

#[test]
fn a_descendant_that_holds_a_stream_behind_the_leader_s_exit_ends_the_start() {
    let rows = [
        ("2>/dev/null", "standard output"),
        (">/dev/null", "standard error"),
    ];
    for (redirect, name) in rows {
        let scratch = Scratch::new();
        let (mut holders, fifo) = scratch.holders("holders");
        let body = format!("exec 3>\"$1\"\nprintf x >&3\n/bin/sleep 300 {redirect} &\nexit 0\n");
        let tool = scratch.stand_in("tool", &body);
        let ended = started(&tool, &[fifo.to_str().expect("a UTF-8 path")], 30, 4096);
        let reason = format!("the tool exited and a process it started holds its {name} open");
        assert_eq!(ended, Ended::Stopped(reason), "{redirect}");
        assert!(holders.ended(), "the descendant that holds {name} is gone");
    }
}

/// Closing the requester's write end or sending a byte through it stops the stalled tool; the
/// control keeps the write end open and idle, and the start runs to its limit.
#[test]
fn the_requester_s_close_or_byte_ends_a_stalled_tool_and_its_descendant() {
    let requester = "the requester's end of standard input closed or sent a byte";
    let rows = [
        (Some(false), requester, 60),
        (Some(true), requester, 60),
        (None, "the limit of 2 seconds passed", 2),
    ];
    for (sends, reason, limit) in rows {
        let scratch = Scratch::new();
        let (mut holders, fifo) = scratch.holders("holders");
        let tool = scratch.stand_in("tool", STALLS);
        let args = [OsString::from(&fifo)];
        let (reader, writer) = io::pipe().expect("the requester's pipe is made");
        let mut writer = Some(writer);
        let interrupt = Interrupt::new();
        let bounds = bounds(limit, 4096);
        let ended = thread::scope(|scope| {
            let start = scope.spawn(|| start(&tool, &args, &bounds, reader.as_fd(), &interrupt));
            assert!(holders.started(), "the stand-in runs");
            match (sends, writer.as_mut()) {
                (Some(true), Some(writer)) => writer.write_all(b"x").expect("the byte is sent"),
                (Some(false), _) => drop(writer.take()),
                _ => {}
            }
            start.join().expect("the start returns")
        });
        assert_eq!(ended, stopped(reason), "{sends:?}");
        assert!(holders.ended(), "the stand-in and its descendant are gone");
    }
}

/// The requesting process holds the write end alone; the case kills it by the id of the child it
/// holds unreaped, and the start ends with the stand-in and its descendant.
#[test]
fn a_requester_killed_by_its_id_ends_a_stalled_tool_and_its_descendant() {
    let scratch = Scratch::new();
    let (mut holders, fifo) = scratch.holders("holders");
    let tool = scratch.stand_in("tool", STALLS);
    let args = [OsString::from(&fifo)];
    let (reader, writer) = io::pipe().expect("the requester's pipe is made");
    let mut requesting = {
        let mut command = Command::new("/bin/sleep");
        command
            .arg("300")
            .stdin(Stdio::null())
            .stdout(writer)
            .stderr(Stdio::null());
        command.spawn().expect("the requesting process starts")
    };
    let interrupt = Interrupt::new();
    let bounds = bounds(60, 4096);
    let ended = thread::scope(|scope| {
        let start = scope.spawn(|| start(&tool, &args, &bounds, reader.as_fd(), &interrupt));
        assert!(holders.started(), "the stand-in runs");
        requesting.kill().expect("the requesting process is killed");
        requesting.wait().expect("the requesting process is reaped");
        start.join().expect("the start returns")
    });
    let reason = "the requester's end of standard input closed or sent a byte";
    assert_eq!(ended, stopped(reason));
    assert!(holders.ended(), "the stand-in and its descendant are gone");
}

/// A stream past its bound stops the start, and the report writes the one line to standard error
/// and nothing to standard output; a stream at its bound is a clean end.
#[test]
fn output_past_a_bound_ends_the_start_with_nothing_on_standard_output() {
    let full = "a".repeat(LINE);
    let short = "a".repeat(LINE - 1);
    let big = "/usr/bin/head -c 200000 /dev/zero";
    let rows: [(String, u64, Option<String>); 10] = [
        (
            "printf 12345".to_owned(),
            4,
            Some("standard output passed 4 bytes".to_owned()),
        ),
        (
            big.to_owned(),
            199_999,
            Some("standard output passed 199999 bytes".to_owned()),
        ),
        (
            "printf 'a\\nb' >&2".to_owned(),
            4,
            Some("standard error held more than one line".to_owned()),
        ),
        (
            "printf 'a\\n\\n' >&2".to_owned(),
            4,
            Some("standard error held more than one line".to_owned()),
        ),
        (
            format!("printf %s {full}a >&2"),
            4,
            Some(format!(
                "standard error held a line of more than {LINE} bytes"
            )),
        ),
        (
            format!("printf '%s\\n' {full} >&2"),
            4,
            Some(format!(
                "standard error held a line of more than {LINE} bytes"
            )),
        ),
        ("printf 1234".to_owned(), 4, None),
        (big.to_owned(), 200_000, None),
        (format!("printf %s {full} >&2"), 4, None),
        (format!("printf '%s\\n' {short} >&2"), 4, None),
    ];
    for (body, bytes, reason) in rows {
        let scratch = Scratch::new();
        let tool = scratch.stand_in("tool", &format!("{body}\n"));
        let ended = started(&tool, &[], 30, bytes);
        let shown = &body[..body.len().min(40)];
        let Some(reason) = reason else {
            assert!(
                matches!(ended, Ended::Clean { code: 0, .. }),
                "{shown}: {ended:?}"
            );
            continue;
        };
        assert_eq!(ended, Ended::Stopped(reason.clone()), "{shown}");
        let (code, stdout, stderr) = reported(ended);
        assert_eq!(code, REFUSED, "{shown}");
        assert_eq!(stdout, b"", "{shown}");
        assert_eq!(
            stderr,
            format!("bounded-start: {reason}\n").into_bytes(),
            "{shown}"
        );
    }
}

#[test]
fn a_tool_that_ends_by_itself_passes_its_exit_its_output_and_its_line_on() {
    for code in [0, 1, 2, 3, 125] {
        let scratch = Scratch::new();
        let body =
            format!("printf 'out {code}\\nmore'\nprintf 'line {code}\\n' >&2\nexit {code}\n");
        let tool = scratch.stand_in("tool", &body);
        let ended = started(&tool, &[], 30, 4096);
        let stdout = format!("out {code}\nmore").into_bytes();
        let stderr = format!("line {code}\n").into_bytes();
        let clean = Ended::Clean {
            code,
            stdout: stdout.clone(),
            stderr: stderr.clone(),
        };
        assert_eq!(ended, clean, "exit {code}");
        assert_eq!(reported(ended), (code, stdout, stderr), "exit {code}");
    }
}

/// The stand-in sends SIGTERM to its own id, which the session hook leaves at its default action.
#[test]
fn a_tool_ended_by_a_signal_ends_the_start_with_exit_125() {
    let scratch = Scratch::new();
    let tool = scratch.stand_in("tool", "printf out\nkill -TERM $$\n/bin/sleep 5\n");
    let ended = started(&tool, &[], 30, 4096);
    assert_eq!(ended, stopped("the tool was ended by signal 15"));
    assert_eq!(reported(ended).0, REFUSED);
}

#[test]
fn a_program_that_names_no_file_is_refused_with_no_process_started() {
    let scratch = Scratch::new();
    let ended = started(&scratch.path().join("absent"), &[], 30, 4096);
    let missing = io::Error::from_raw_os_error(libc::ENOENT);
    assert_eq!(
        ended,
        Ended::Refused(format!("the start failed: {missing}"))
    );
}

/// Descriptor 7, which the control stand-in opens, confirms that the listing shows a descriptor
/// held across `exec`.
#[test]
fn the_started_process_holds_descriptors_0_1_and_2_alone_and_the_supervisor_s_address_space_limit()
{
    let scratch = Scratch::new();
    let listed = |body: &str| match started(&scratch.stand_in("tool", body), &[], 30, 4096) {
        Ended::Clean {
            code: 0, stdout, ..
        } => String::from_utf8(stdout).expect("UTF-8 output"),
        ended => panic!("{body}: {ended:?}"),
    };
    assert_eq!(
        listed("exec /usr/bin/ls /proc/self/fd\n"),
        "0\n1\n2\n3\n",
        "the listing's own 3"
    );
    assert_eq!(
        listed("exec 7</dev/null\nexec /usr/bin/ls /proc/self/fd\n"),
        "0\n1\n2\n3\n7\n"
    );
    assert_eq!(
        listed("exec /usr/bin/readlink /proc/self/fd/0\n"),
        "/dev/null\n"
    );
    let limits = std::fs::read_to_string("/proc/self/limits").expect("the case's limits read");
    let own = limits
        .lines()
        .find(|line| line.starts_with("Max address space"))
        .expect("a line");
    let grep = "exec /usr/bin/grep '^Max address space' /proc/self/limits\n";
    assert_eq!(listed(grep), format!("{own}\n"));
}
