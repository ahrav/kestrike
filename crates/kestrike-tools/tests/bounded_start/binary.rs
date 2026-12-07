//! The tests run the built binary's `bounded-start` in a process of its own. The stand-in `git` that
//! the tool `scan-research-artifacts` starts writes a marker that records its start.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::support::{Scratch, supervisor, tool};
use crate::pre_push_checks::push::{Run, Tool, finished};
use crate::process_support::{Pinned, marker};

const SCAN: &str = "scan-research-artifacts";

const BOUNDED: [&str; 6] = ["--seconds", "30", "--bytes", "4096", "--", SCAN];

/// `DEFAULTS` runs the supervisor through `/usr/bin/env` with HUP, INT and TERM reset to their
/// default dispositions before the supervisor installs its handlers.
const DEFAULTS: [&str; 2] = ["/usr/bin/env", "--default-signal=HUP,INT,TERM"];

const MARKING: &str = "printf 'ran\\n' >> \"$BOUNDED_START_SCRATCH/ran\"\nexit 1\n";

fn ran(scratch: &Scratch, name: &str) -> Option<String> {
    match marker(&scratch.path().join(name)) {
        Ok(bytes) => Some(String::from_utf8(bytes).expect("the marker is UTF-8")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("the marker {name}: {error}"),
    }
}

/// `held` runs `command` with its standard input on a pipe that the case holds until the exit.
fn held(mut command: Command) -> Run {
    let mut child = command
        .stdin(Stdio::piped())
        .spawn()
        .expect("the supervisor starts");
    let input = child.stdin.take();
    let run = finished(Tool::from(child));
    drop(input);
    run
}

fn refused(run: &Run, reason: &str) {
    assert_eq!(run.code, Some(125), "{run:?}");
    assert_eq!(run.stderr, format!("bounded-start: {reason}\n"));
    assert_eq!(run.stdout, "");
}

/// The default-SIGCHLD control reaches the stand-in `git`, so the missing marker under the
/// ignored disposition shows that no start was made.
#[test]
fn an_ignored_sigchld_is_refused_ahead_of_any_start() {
    let rows = [
        ("--ignore-signal=CHLD", None),
        ("--default-signal=CHLD", Some("ran\n")),
    ];
    for (disposition, starts) in rows {
        let scratch = Scratch::new();
        scratch.stand_in("git", MARKING);
        let run = held(supervisor(
            &scratch,
            &["/usr/bin/env", disposition],
            &BOUNDED,
        ));
        if starts.is_some() {
            assert_eq!(run.code, Some(2), "{run:?}");
        } else {
            refused(
                &run,
                "SIGCHLD is ignored, so the child's exit cannot be read",
            );
        }
        assert_eq!(ran(&scratch, "ran").as_deref(), starts, "{disposition}");
    }
}

#[test]
fn an_unknown_tool_name_passes_the_binary_s_own_refusal_and_exit_2_on() {
    let scratch = Scratch::new();
    let args = ["--seconds", "30", "--bytes", "4096", "--", "no-such-tool"];
    let run = held(supervisor(&scratch, &[], &args));
    assert_eq!(run.code, Some(2), "{run:?}");
    assert_eq!(run.stdout, "");
    let opening = "kestrike-tools: no tool is named no-such-tool; the tools are ";
    let line = run.stderr.strip_prefix(opening);
    assert!(
        line.is_some_and(|line| line.ends_with('\n') && line.lines().count() == 1),
        "{run:?}"
    );
    let direct = held(tool(&scratch, &[], &["no-such-tool"]));
    assert_eq!(
        (run.code, run.stdout, run.stderr),
        (direct.code, direct.stdout, direct.stderr)
    );
}

/// The stand-in `git` writes each word it is started with behind a `|`, so the marker shows that
/// the words behind the tool's name reach the tool whole, a word with a space and an empty word
/// among them.
#[test]
fn the_words_behind_the_tool_s_name_reach_the_tool_and_its_end_passes_through() {
    let scratch = Scratch::new();
    let body = "printf '|%s' \"$@\" >> \"$BOUNDED_START_SCRATCH/ran\"\n\
                printf '\\n' >> \"$BOUNDED_START_SCRATCH/ran\"\nexit 1\n";
    scratch.stand_in("git", body);
    let revisions = ["some-revision", "two words", ""];
    let mut rows: Vec<Vec<&str>> = revisions
        .iter()
        .map(|rev| vec![SCAN, "--head", rev])
        .collect();
    rows.push(vec![SCAN, "--help"]);
    for words in &rows {
        let direct = held(tool(&scratch, &[], words));
        let args = [&["--seconds", "30", "--bytes", "4096", "--"][..], words].concat();
        let through = held(supervisor(&scratch, &[], &args));
        let ends = |run: &Run| (run.code, run.stdout.clone(), run.stderr.clone());
        assert_eq!(ends(&through), ends(&direct), "{words:?}");
    }
    let asked: String = revisions
        .iter()
        .map(|rev| {
            let line = format!(
                "|--no-replace-objects|rev-parse|--verify|--end-of-options|{rev}^{{commit}}\n"
            );
            line.repeat(2)
        })
        .collect();
    assert_eq!(ran(&scratch, "ran"), Some(asked));
}

/// The FIFO byte confirms that the stand-in's descendant has started before the test signals the
/// supervisor, whose start ends within 60 seconds, ahead of its limit of 90.
#[test]
fn a_signal_the_supervisor_takes_ends_the_tool_and_its_descendants() {
    let body = "exec 3>\"$BOUNDED_START_SCRATCH/holders\"\n\
                /bin/sh -c 'printf x >&3; exec /bin/sleep 300' &\nexec /bin/sleep 300\n";
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        let scratch = Scratch::new();
        let (mut holders, _) = scratch.holders("holders");
        scratch.stand_in("git", body);
        let args = ["--seconds", "90", "--bytes", "4096", "--", SCAN];
        let begun = Instant::now();
        let mut child = supervisor(&scratch, &DEFAULTS, &args)
            .stdin(Stdio::piped())
            .spawn()
            .expect("the supervisor starts");
        let input = child.stdin.take();
        assert!(holders.started(), "the stand-in's descendant runs");
        let pinned = Pinned::child(&child);
        assert!(pinned.signal(signal).expect("the signal is sent"));
        pinned.released();
        let run = finished(Tool::from(child));
        let elapsed = begun.elapsed();
        drop(input);
        refused(&run, &format!("took signal {signal}"));
        assert!(
            elapsed < Duration::from_secs(60),
            "the start took {elapsed:?}"
        );
        assert!(holders.ended(), "the tool's group is gone");
    }
}

/// The open, empty pipe is the control: its marker confirms that the stand-in records a start.
#[test]
fn a_standard_input_at_its_end_or_holding_a_byte_is_refused_ahead_of_any_start() {
    let closed = ["/bin/sh", "-c", "exec \"$0\" \"$@\" <&-"];
    let at_end = "standard input is at its end or holds a byte";
    for row in ["closed", "null", "byte", "ended", "open"] {
        let scratch = Scratch::new();
        scratch.stand_in("git", MARKING);
        let wrapper: &[&str] = if row == "closed" { &closed } else { &[] };
        let mut command = supervisor(&scratch, wrapper, &BOUNDED);
        let (reader, writer) = io::pipe().expect("the requester's pipe is made");
        let mut writer = Some(writer);
        match (row, writer.as_mut()) {
            ("byte", Some(writer)) => writer.write_all(b"x").expect("the byte is sent"),
            ("ended", _) => drop(writer.take()),
            _ => {}
        }
        match row {
            "null" => command.stdin(Stdio::null()),
            "closed" => &mut command,
            _ => command.stdin(reader),
        };
        let child = command.spawn().expect("the supervisor starts");
        drop(command);
        let run = finished(Tool::from(child));
        drop(writer);
        if row == "open" {
            assert_eq!(run.code, Some(2), "{run:?}");
        } else {
            refused(&run, at_end);
        }
        let starts = (row == "open").then_some("ran\n");
        assert_eq!(ran(&scratch, "ran").as_deref(), starts, "{row}");
    }
}

#[test]
fn a_byte_from_the_requester_while_the_tool_runs_ends_the_start() {
    let scratch = Scratch::new();
    let (mut holders, _) = scratch.holders("holders");
    let body = "exec 3>\"$BOUNDED_START_SCRATCH/holders\"\nprintf x >&3\nexec /bin/sleep 300\n";
    scratch.stand_in("git", body);
    let mut child = supervisor(&scratch, &[], &BOUNDED)
        .stdin(Stdio::piped())
        .spawn()
        .expect("the supervisor starts");
    let mut input = child.stdin.take().expect("standard input is a pipe");
    assert!(holders.started(), "the stand-in runs");
    input.write_all(b"x").expect("the byte is sent");
    let run = finished(Tool::from(child));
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
    let clock = "--seconds lies past the range of the monotonic clock: ";
    let rows: [(&[&str], i32, String); 14] = [
        (
            &["--seconds", "1", "--bytes", "1"],
            2,
            "the following arguments are required: TOOL".to_owned(),
        ),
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
            &["--bytes", "1", "--", SCAN],
            2,
            "the following arguments are required: --seconds".to_owned(),
        ),
        (
            &["--seconds", "1", "--bytes", "1", "extra", "--", SCAN],
            2,
            "unrecognized arguments: extra".to_owned(),
        ),
        (
            &["--seconds", "1", "--bytes", "1", SCAN],
            2,
            format!("unrecognized arguments: {SCAN}"),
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
            "--seconds is not above zero: 0".to_owned(),
        ),
        (
            &["--seconds=-3", "--bytes", "1", "--", SCAN],
            125,
            "--seconds is not above zero: -3".to_owned(),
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
            format!("{clock}18446744073709551615"),
        ),
        (
            &[
                "--seconds",
                "18446744073709551616",
                "--bytes",
                "1",
                "--",
                SCAN,
            ],
            125,
            format!("{clock}18446744073709551616"),
        ),
        (
            &["--seconds", "1", "--bytes=-1", "--", SCAN],
            125,
            "--bytes is below zero: -1".to_owned(),
        ),
        (
            &[
                "--seconds",
                "1",
                "--bytes",
                "9223372036854775807",
                "--",
                SCAN,
            ],
            125,
            "--bytes is more than a capture holds: 9223372036854775807".to_owned(),
        ),
    ];
    for (args, code, reason) in rows {
        let scratch = Scratch::new();
        scratch.stand_in("git", MARKING);
        let run = held(supervisor(&scratch, &[], args));
        assert_eq!(run.code, Some(code), "{args:?}: {run:?}");
        let text = if code == 2 {
            format!("{usage}bounded-start: error: {reason}\n")
        } else {
            format!("bounded-start: {reason}\n")
        };
        assert_eq!(run.stderr, text, "{args:?}");
        assert_eq!(run.stdout, "", "{args:?}");
        assert_eq!(ran(&scratch, "ran"), None, "{args:?} starts nothing");
    }
    let scratch = Scratch::new();
    scratch.stand_in("git", MARKING);
    let run = held(supervisor(&scratch, &[], &["--help"]));
    assert_eq!(run.code, Some(0), "{run:?}");
    assert!(run.stdout.starts_with(usage), "{run:?}");
    assert_eq!(ran(&scratch, "ran"), None, "the help starts nothing");
}

#[test]
fn the_supervisor_s_address_space_limit_reaches_the_tool_s_children() {
    let scratch = Scratch::new();
    let body = "/usr/bin/grep '^Max address space' /proc/self/limits > \
                \"$BOUNDED_START_SCRATCH/limits\"\nexit 1\n";
    scratch.stand_in("git", body);
    let bound = "68719476736";
    let wrapper = ["/usr/bin/prlimit", "--as=68719476736:68719476736"];
    let run = held(supervisor(&scratch, &wrapper, &BOUNDED));
    assert_eq!(run.code, Some(2), "{run:?}");
    let read = ran(&scratch, "limits").expect("the stand-in wrote its limit");
    let words: Vec<&str> = read.split_whitespace().collect();
    assert_eq!(words, ["Max", "address", "space", bound, bound, "bytes"]);
}

/// Standard output is a file at the soft file size limit of 0 bytes, with SIGXFSZ at its default
/// action at the supervisor's start, so the write of the tool's output fails with `EFBIG` only
/// where the supervisor catches the signal.
#[test]
fn a_write_past_the_file_size_limit_exits_125_with_the_supervisor_s_line() {
    let scratch = Scratch::new();
    let out = scratch.path().join("out");
    let file = File::create_new(&out).expect("the output file is made");
    let wrapper = [
        "/usr/bin/prlimit",
        "--fsize=0",
        "/usr/bin/env",
        "--default-signal=XFSZ",
    ];
    let args = ["--seconds", "30", "--bytes", "4096", "--", SCAN, "--help"];
    let mut command = supervisor(&scratch, &wrapper, &args);
    let run = held({
        command.stdout(file);
        command
    });
    let large = io::Error::from_raw_os_error(libc::EFBIG);
    refused(
        &run,
        &format!("a write of the tool's output failed: {large}"),
    );
    assert_eq!(ran(&scratch, "out").as_deref(), Some(""));
}

/// `caught` reads the `SigCgt` mask of the unreaped child `pid` and returns whether it holds any of
/// SIGHUP, SIGINT and SIGTERM.
fn caught(pid: u32) -> bool {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).expect("the status reads");
    let mask = status
        .lines()
        .find_map(|line| line.strip_prefix("SigCgt:"))
        .expect("the status holds SigCgt");
    let mask = u64::from_str_radix(mask.trim(), 16).expect("a hexadecimal mask");
    [libc::SIGHUP, libc::SIGINT, libc::SIGTERM]
        .into_iter()
        .any(|signal| mask & (1 << (signal - 1)) != 0)
}

fn waited_for(what: &str, deadline: Instant, mut holds: impl FnMut() -> bool) {
    while !holds() {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(1));
    }
}

/// The supervisor's standard error is a pipe the case filled and does not read, so the clean end's
/// write of the tool's line blocks. The stand-in `git` keeps the tool waiting until the case
/// closes the release FIFO after observing one of SIGHUP, SIGINT and SIGTERM in `SigCgt`. The case
/// sends SIGTERM once `SigCgt` holds none of the three, through the process descriptor of the
/// child it holds unreaped; while one of them stays in `SigCgt`, the wait for the reset fails.
#[test]
fn a_signal_behind_the_reset_ends_a_supervisor_that_waits_in_its_report() {
    let scratch = Scratch::new();
    let (mut holders, _) = scratch.holders("holders");
    let freed = scratch.fifo("release");
    let release = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&freed)
        .expect("the release FIFO opens");
    let body = "exec 4<\"$BOUNDED_START_SCRATCH/release\"\n\
                exec 3>\"$BOUNDED_START_SCRATCH/holders\"\nprintf x >&3\nexec 3>&-\n\
                read -r line <&4\nexit 1\n";
    scratch.stand_in("git", body);
    let (reader, mut writer) = io::pipe().expect("the report's pipe is made");
    // SAFETY: `writer` is an open pipe end, and `F_GETPIPE_SZ` returns the capacity as an integer.
    let capacity = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_GETPIPE_SZ) };
    let capacity = usize::try_from(capacity).expect("the pipe's capacity reads");
    writer
        .write_all(&vec![b'f'; capacity])
        .expect("the pipe is filled");
    let args = ["--seconds", "90", "--bytes", "4096", "--", SCAN];
    let mut command = supervisor(&scratch, &DEFAULTS, &args);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(writer);
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut child = command.spawn().expect("the supervisor starts");
    drop(command);
    let input = child.stdin.take();
    let pinned = Pinned::child(&child);
    assert!(holders.started(), "the stand-in runs");
    assert!(caught(child.id()), "the supervisor's handlers stand");
    drop(release);
    waited_for("the supervisor resets its handlers", deadline, || {
        !caught(child.id())
    });
    assert!(pinned.signal(libc::SIGTERM).expect("SIGTERM is sent"));
    waited_for("the supervisor ends", deadline, || pinned.ended());
    pinned.released();
    let status = child.wait().expect("the supervisor is reaped");
    drop((input, reader));
    assert_eq!(status.signal(), Some(libc::SIGTERM), "{status}");
}
