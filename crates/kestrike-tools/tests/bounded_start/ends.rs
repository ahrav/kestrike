//! The tests run stand-ins through the library while the test case holds the requester pipe.

use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::bounded_start::{Ended, REAP, REFUSED, report};

use super::support::{Holders, Isolated, Scratch, started};
use crate::process_support::Stat;

/// The opening of a stand-in whose first argument names the holders' FIFO and whose second names a
/// FIFO of its own: a descendant with both output streams on the null device writes the holders'
/// byte and then opens the second FIFO, and the leader's read of that FIFO returns once it has.
const HELD: &str = "exec 3>\"$1\"\n/bin/sh -c 'printf x >&3; : >\"$0\"; exec /bin/sleep 300' \"$2\" >/dev/null 2>&1 &\nread -r line <\"$2\"\n";

const STALL: &str = "exec /bin/sleep 300\n";

struct Staged {
    scratch: Scratch,
    holders: Holders,
    fifos: [String; 2],
}

impl Staged {
    fn new() -> Self {
        let scratch = Scratch::new();
        let (holders, held) = scratch.holders("holders");
        let text = |path: PathBuf| path.into_os_string().into_string().expect("a UTF-8 path");
        let fifos = [text(held), text(scratch.fifo("descendant"))];
        Self {
            scratch,
            holders,
            fifos,
        }
    }

    fn isolated(
        &self,
        then: &str,
        more: &[&str],
        seconds: u64,
        bytes: u64,
        input: Stdio,
    ) -> Isolated {
        let tool = self.scratch.stand_in("tool", &format!("{HELD}{then}"));
        let mut args: Vec<&str> = self.fifos.iter().map(String::as_str).collect();
        args.extend(more);
        Isolated::new(&tool, &args, seconds, bytes, input)
    }
}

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

/// The start returns no sooner than its limit and within the limit, the reap's bound and a
/// working allowance of 20 seconds for a loaded host.
#[test]
fn a_descendant_that_outlives_its_leader_ends_with_the_leader_s_group_at_the_limit() {
    let mut staged = Staged::new();
    let mut isolated = staged.isolated(STALL, &[], 2, 4096, Stdio::piped());
    let input = isolated.input();
    let (ended, elapsed) = isolated.timed();
    drop(input);
    assert_eq!(ended, stopped("the limit of 2 seconds passed"));
    let limit = Duration::from_secs(2);
    assert!(
        elapsed >= limit && elapsed < limit + REAP + Duration::from_secs(20),
        "the start took {elapsed:?}"
    );
    assert!(
        staged.holders.ended(),
        "neither the leader nor its descendant runs"
    );
}

/// A descendant that leads a session of its own stands outside the stop: after the leader's group
/// is gone, the reader of the `apart` FIFO sees `WouldBlock` while the descendant holds the write
/// end. The descendant runs until the case closes the release FIFO it reads.
#[test]
fn a_descendant_in_a_session_of_its_own_outlives_the_stop() {
    let mut staged = Staged::new();
    let (mut apart, alone) = staged.scratch.holders("apart");
    let freed = staged.scratch.fifo("release");
    let release = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&freed)
        .expect("the release FIFO opens");
    let then = format!(
        "/usr/bin/setsid /bin/sh -c 'exec 5<\"$1\" 4>\"$0\"; printf x >&4; read -r line <&5' \"$3\" \"$4\" </dev/null >/dev/null 2>&1 3>&- &\n{STALL}"
    );
    let paths = [&alone, &freed].map(|path| path.to_str().expect("a UTF-8 path"));
    let mut isolated = staged.isolated(&then, &paths, 1, 4096, Stdio::piped());
    let input = isolated.input();
    let ended = isolated.ended();
    drop(input);
    assert_eq!(ended, stopped("the limit of 1 seconds passed"));
    assert!(staged.holders.ended(), "the leader's group is gone");
    assert!(
        apart.started() && apart.held(),
        "the session of its own still runs"
    );
    drop(release);
    assert!(apart.ended(), "the released descendant ends by itself");
}

/// The leader redirects one stream ahead of its fork, so the descendant holds the other stream
/// alone after the leader exits.
#[test]
fn a_descendant_that_holds_a_stream_behind_the_leader_s_exit_ends_the_start() {
    let rows = [
        ("2>/dev/null", "standard output"),
        (">/dev/null", "standard error"),
    ];
    for (redirect, name) in rows {
        let scratch = Scratch::new();
        let (mut holders, fifo) = scratch.holders("holders");
        let body =
            format!("exec 3>\"$1\"\nprintf x >&3\nexec {redirect}\n/bin/sleep 300 &\nexit 0\n");
        let tool = scratch.stand_in("tool", &body);
        let ended = started(&tool, &[fifo.to_str().expect("a UTF-8 path")], 30, 4096);
        let reason = format!("the tool exited and a process it started holds its {name} open");
        assert_eq!(ended, Ended::Stopped(reason), "{redirect}");
        assert!(holders.ended(), "the descendant that holds {name} is gone");
    }
}

/// Closing the requester's write end or sending a byte through it stops the stalled tool, also
/// where the tool closed both of its output streams; the control keeps the write end open and
/// idle, and the start runs to its limit.
#[test]
fn the_requester_s_close_or_byte_ends_a_stalled_tool_and_its_descendant() {
    let requester = "the requester's end of standard input closed or sent a byte";
    let closed = "exec >&- 2>&-\nexec /bin/sleep 300\n";
    let rows = [
        (Some(false), STALL, requester, 300),
        (Some(true), STALL, requester, 300),
        (Some(false), closed, requester, 300),
        (Some(true), closed, requester, 300),
        (None, STALL, "the limit of 2 seconds passed", 2),
    ];
    for (sends, then, reason, limit) in rows {
        let mut staged = Staged::new();
        let mut isolated = staged.isolated(then, &[], limit, 4096, Stdio::piped());
        let mut input = isolated.input();
        assert!(staged.holders.started(), "the stand-in runs");
        match (sends, input.as_mut()) {
            (Some(true), Some(input)) => input.write_all(b"x").expect("the byte is sent"),
            (Some(false), _) => drop(input.take()),
            _ => {}
        }
        let ended = isolated.ended();
        drop(input);
        assert_eq!(ended, stopped(reason), "{sends:?} {then}");
        assert!(
            staged.holders.ended(),
            "the stand-in and its descendant are gone"
        );
    }
}

/// The requesting process holds the write end alone; the case kills it by the id of the child it
/// holds unreaped, and the start ends with the stand-in and its descendant.
#[test]
fn a_requester_killed_by_its_id_ends_a_stalled_tool_and_its_descendant() {
    let mut staged = Staged::new();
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
    let isolated = staged.isolated(STALL, &[], 300, 4096, Stdio::from(reader));
    assert!(staged.holders.started(), "the stand-in runs");
    requesting.kill().expect("the requesting process is killed");
    requesting.wait().expect("the requesting process is reaped");
    let ended = isolated.ended();
    let reason = "the requester's end of standard input closed or sent a byte";
    assert_eq!(ended, stopped(reason));
    assert!(
        staged.holders.ended(),
        "the stand-in and its descendant are gone"
    );
}

/// Each stand-in keeps running behind the byte that passes a bound, or ends itself by SIGKILL,
/// which no disposition it inherits catches; the holders' FIFO ends once the stop has ended the
/// descendant.
#[test]
fn a_bound_passed_by_a_running_tool_or_a_tool_s_signal_stops_the_group() {
    let rows = [
        (
            "while :; do printf aaaa; done\n",
            4,
            "standard output passed 4 bytes",
        ),
        (
            "printf 'a\\nb' >&2\nexec /bin/sleep 300\n",
            4096,
            "standard error held more than one line",
        ),
        (
            "while :; do printf aaaa >&2; done\n",
            4096,
            "standard error held a line of more than 4096 bytes",
        ),
        (
            "printf out\nkill -KILL $$\n",
            4096,
            "the tool was ended by signal 9",
        ),
    ];
    for (then, bytes, reason) in rows {
        let mut staged = Staged::new();
        let mut isolated = staged.isolated(then, &[], 300, bytes, Stdio::piped());
        let input = isolated.input();
        let ended = isolated.ended();
        drop(input);
        assert_eq!(ended, stopped(reason), "{then}");
        assert!(staged.holders.ended(), "the group is gone behind {then}");
        let (code, stdout, stderr) = reported(ended);
        assert_eq!((code, stdout), (REFUSED, Vec::new()), "{then}");
        assert_eq!(
            stderr,
            format!("bounded-start: {reason}\n").into_bytes(),
            "{then}"
        );
    }
}

/// The stderr cases use a 5,000-byte bound to isolate the single-line and line-length checks.
#[test]
fn a_stream_at_its_bound_is_whole_and_one_byte_past_it_ends_the_start() {
    let line = |count: usize, feed: bool| {
        let mut line = vec![b'a'; count];
        line.extend(feed.then_some(b'\n'));
        line
    };
    let printed = |count: usize, feed: bool| {
        let form = if feed { "'%s\\n'" } else { "%s" };
        format!("printf {form} {} >&2", "a".repeat(count))
    };
    let zeros = "/usr/bin/head -c 200000 /dev/zero".to_owned();
    let long = "standard error held a line of more than 4096 bytes";
    let lines = "standard error held more than one line";
    type Row = (String, u64, Result<(Vec<u8>, Vec<u8>), &'static str>);
    let rows: [Row; 12] = [
        (
            "printf 1234".to_owned(),
            4,
            Ok((b"1234".to_vec(), Vec::new())),
        ),
        (
            "printf 12345".to_owned(),
            4,
            Err("standard output passed 4 bytes"),
        ),
        ("exit 0".to_owned(), 0, Ok((Vec::new(), Vec::new()))),
        (
            "printf 1".to_owned(),
            0,
            Err("standard output passed 0 bytes"),
        ),
        (zeros.clone(), 200_000, Ok((vec![0; 200_000], Vec::new()))),
        (zeros, 199_999, Err("standard output passed 199999 bytes")),
        (
            printed(4096, false),
            5000,
            Ok((Vec::new(), line(4096, false))),
        ),
        (
            printed(4095, true),
            5000,
            Ok((Vec::new(), line(4095, true))),
        ),
        (printed(4097, false), 5000, Err(long)),
        (printed(4096, true), 5000, Err(long)),
        ("printf 'a\\nb' >&2".to_owned(), 5000, Err(lines)),
        ("printf 'a\\n\\n' >&2".to_owned(), 5000, Err(lines)),
    ];
    for (body, bytes, end) in rows {
        let scratch = Scratch::new();
        let tool = scratch.stand_in("tool", &format!("{body}\n"));
        let ended = started(&tool, &[], 30, bytes);
        let shown = &body[..body.len().min(40)];
        let expected = match end {
            Ok((stdout, stderr)) => Ended::Clean {
                code: 0,
                stdout,
                stderr,
            },
            Err(reason) => stopped(reason),
        };
        assert!(
            ended == expected,
            "{shown} under {bytes} bytes ended otherwise"
        );
    }
}

#[test]
fn a_tool_that_ends_by_itself_passes_its_exit_its_output_and_its_line_on() {
    for code in [0, 1, 2, 3, 120, 125] {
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

/// With one pipe as both streams, the bytes read show the order of the report's two writes.
#[test]
fn a_clean_end_s_line_is_written_ahead_of_its_standard_output() {
    let (mut read, write) = io::pipe().expect("a pipe");
    let clean = Ended::Clean {
        code: 3,
        stdout: b"out".to_vec(),
        stderr: b"line\n".to_vec(),
    };
    assert_eq!(report(clean, write.as_fd(), write.as_fd()), 3);
    drop(write);
    let mut bytes = Vec::new();
    read.read_to_end(&mut bytes).expect("the pipe reads");
    assert_eq!(bytes, b"line\nout");
}

/// Standard output is the read end of a pipe, so the write to it fails with `EBADF`.
#[test]
fn a_failed_write_of_a_clean_end_exits_125_and_adds_a_line_only_to_an_empty_standard_error() {
    let broken = io::Error::from_raw_os_error(libc::EBADF);
    let own = format!("bounded-start: a write of the tool's output failed: {broken}\n");
    for (stderr, left) in [("line\n", "line\n"), ("line", "line"), ("", own.as_str())] {
        let (out, _held) = io::pipe().expect("a pipe for standard output");
        let (mut read, err) = io::pipe().expect("a pipe for standard error");
        let clean = Ended::Clean {
            code: 0,
            stdout: b"out".to_vec(),
            stderr: stderr.as_bytes().to_vec(),
        };
        assert_eq!(
            report(clean, out.as_fd(), err.as_fd()),
            REFUSED,
            "{stderr:?}"
        );
        drop(err);
        let mut bytes = Vec::new();
        read.read_to_end(&mut bytes).expect("standard error reads");
        assert_eq!(String::from_utf8_lossy(&bytes), left, "{stderr:?}");
    }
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

/// The stand-in is the start's direct child and writes its marker as its first command, so the
/// missing marker shows that a requester on the null device starts no process. The control holds
/// the requester's pipe open, and the marker stands.
#[test]
fn a_requester_at_its_end_ahead_of_the_start_starts_no_process() {
    let scratch = Scratch::new();
    let tool = scratch.stand_in("tool", "printf ran > \"$1\"\n");
    for (name, piped) in [("refused", false), ("started", true)] {
        let marker = scratch.path().join(name);
        let input = if piped { Stdio::piped() } else { Stdio::null() };
        let args = [marker.to_str().expect("a UTF-8 path")];
        let mut isolated = Isolated::new(&tool, &args, 30, 4096, input);
        let held = isolated.input();
        let ended = isolated.ended();
        drop(held);
        let read = crate::process_support::marker(&marker);
        if piped {
            assert!(matches!(ended, Ended::Clean { code: 0, .. }), "{ended:?}");
            assert_eq!(read.expect("the marker reads"), b"ran");
        } else {
            let reason = "standard input is at its end or holds a byte";
            assert_eq!(ended, Ended::Refused(reason.to_owned()));
            assert_eq!(
                read.map_err(|error| error.kind()),
                Err(io::ErrorKind::NotFound)
            );
        }
    }
}

/// The role holds descriptor 9 open across `exec`, so the listing of 0, 1, 2 and its own 3 shows
/// that the start closed 9. Descriptor 7, which the control stand-in opens, confirms that the
/// listing shows a descriptor held across `exec`. The leader's id is its process group's and its
/// session's.
#[test]
fn the_started_process_leads_a_session_with_descriptors_0_1_and_2_alone_and_the_supervisor_s_limits()
 {
    let scratch = Scratch::new();
    let listed = |body: &str| match started(&scratch.stand_in("tool", body), &[], 30, 4096) {
        Ended::Clean {
            code: 0, stdout, ..
        } => String::from_utf8(stdout).expect("UTF-8 output"),
        ended => panic!("{body}: {ended:?}"),
    };
    assert_eq!(listed("exec /usr/bin/ls /proc/self/fd\n"), "0\n1\n2\n3\n");
    let control = "exec 7</dev/null\nexec /usr/bin/ls /proc/self/fd\n";
    assert_eq!(listed(control), "0\n1\n2\n3\n7\n");
    assert_eq!(
        listed("exec /usr/bin/readlink /proc/self/fd/0\n"),
        "/dev/null\n"
    );
    let ids = "read -r pid name state parent group session rest </proc/$$/stat\n\
               [ \"$pid\" = \"$$\" ] && printf '%s %s\\n' $((group - pid)) $((session - pid))\n";
    assert_eq!(listed(ids), "0 0\n");
    let limits = std::fs::read_to_string("/proc/self/limits").expect("the case's limits read");
    let own = limits
        .lines()
        .find(|line| line.starts_with("Max address space"))
        .expect("a line");
    let grep = "exec /usr/bin/grep '^Max address space' /proc/self/limits\n";
    assert_eq!(listed(grep), format!("{own}\n"));
}

/// The case holds the supervisor's role in a signal stop across the limit's instant, so the role's
/// first poll of the leader behind the limit is the one that follows SIGCONT. In the first row the
/// stand-in ends inside the stop, once the case closes the FIFO it reads; in the second it stalls.
#[test]
fn an_end_seen_complete_at_the_first_poll_past_the_limit_is_clean_and_a_running_tool_is_ended() {
    let limit = Duration::from_secs(2);
    let rows = [
        ("read -r line <\"$2\"\nprintf out\n", None),
        (
            "exec /bin/sleep 300\n",
            Some("the limit of 2 seconds passed"),
        ),
    ];
    for (then, reason) in rows {
        let scratch = Scratch::new();
        let (mut holders, fifo) = scratch.holders("holders");
        let freed = scratch.fifo("release");
        let release = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&freed)
            .expect("the release FIFO opens");
        let tool = scratch.stand_in("tool", &format!("exec 3>\"$1\"\nprintf x >&3\n{then}"));
        let paths = [&fifo, &freed].map(|path| path.to_str().expect("a UTF-8 path"));
        let begun = Instant::now();
        let mut isolated = Isolated::new(&tool, &paths, limit.as_secs(), 4096, Stdio::piped());
        let input = isolated.input();
        assert!(holders.started(), "the stand-in runs");
        let seen = Instant::now();
        let role = isolated.pinned();
        assert!(role.signal(libc::SIGSTOP).expect("the role is stopped"));
        let held = || Stat::read(role.pid).ok().flatten().map(|stat| stat.state) == Some(b'T');
        while !held() && begun.elapsed() < Duration::from_secs(60) {
            thread::sleep(Duration::from_millis(2));
        }
        assert!(held(), "the role stands in its signal stop");
        drop(release);
        if reason.is_none() {
            assert!(holders.ended(), "the stand-in ended inside the stop");
        }
        thread::sleep((limit + Duration::from_millis(500)).saturating_sub(seen.elapsed()));
        assert!(role.signal(libc::SIGCONT).expect("the role is continued"));
        role.released();
        let (ended, elapsed) = isolated.timed();
        drop(input);
        assert!(
            elapsed >= limit,
            "the start returned {elapsed:?} behind its begin"
        );
        match reason {
            Some(reason) => assert_eq!(ended, stopped(reason)),
            None => {
                let clean = Ended::Clean {
                    code: 0,
                    stdout: b"out".to_vec(),
                    stderr: Vec::new(),
                };
                assert_eq!(ended, clean);
            }
        }
        assert!(holders.ended(), "the stand-in is gone");
    }
}
