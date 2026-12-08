//! The tests run stand-ins through the library while the test case holds the requester pipe.

use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::bounded_start::{Ended, JOIN, REAP, REFUSED, report};

use super::stalled;
use super::support::{
    DESCRIPTORS_SPENT, Holders, Isolated, PIDFD_REFUSED, SIGNALLED, Scratch, THREADS_REFUSED,
    WAIT_BY_ID_REFUSED, WAIT_CHILDLESS, WAIT_INTERRUPTED, WAIT_REFUSED, WAIT_RUNNING,
    WAITPID_REFUSED, started,
};
use crate::restart::shell_word;

/// The opening of a stand-in whose first argument names the holders' FIFO and whose second names a
/// FIFO of its own: a descendant with both output streams on the null device writes the holders'
/// byte and then opens the second FIFO, and the leader's read of that FIFO returns once it has.
const HELD: &str = "exec 3>\"$1\"\n/bin/sh -c 'printf x >&3; : >\"$0\"; exec /bin/sleep 300' \"$2\" >/dev/null 2>&1 &\nread -r line <\"$2\"\n";

const STALL: &str = "exec /bin/sleep 300\n";

const REQUESTER: &str = "the requester's end of standard input closed or sent a byte";

/// Tests of requester, signal and held-stream stops use `LONG`, so the collector's 120-second
/// budget covers both the start's limit and the reap's bound.
const LONG: u64 = 90;

/// Early-stop tests require an elapsed time below `PROMPT`, which tells an early stop from expiry
/// at [`LONG`].
const PROMPT: Duration = Duration::from_secs(60);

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

/// The start returns after at least [`LONG`] seconds and before `LONG` seconds plus `REAP` plus 20
/// seconds for host load. The test waits for the descendant's byte before checking the stop reason
/// and elapsed time.
#[test]
fn a_descendant_that_outlives_its_leader_ends_with_the_leader_s_group_at_the_limit() {
    let mut staged = Staged::new();
    let mut isolated = staged.isolated(STALL, &[], LONG, 4096, Stdio::piped());
    let input = isolated.input();
    assert!(staged.holders.started(), "the leader's group runs");
    let (ended, elapsed) = isolated.timed();
    drop(input);
    let reason = format!("the limit of {LONG} seconds passed");
    assert_eq!(ended, stopped(&reason));
    let limit = Duration::from_secs(LONG);
    assert!(
        elapsed >= limit && elapsed < limit + REAP + Duration::from_secs(20),
        "the start took {elapsed:?}"
    );
    assert!(
        staged.holders.ended(),
        "neither the leader nor its descendant runs"
    );
}

/// The `splice` stand-in holds its standard-output pipe lock in `splice` while that pipe holds a
/// byte, so a read of the pipe returns only once the stand-in has ended. The control stand-in
/// waits in `pause` and runs first. Each stand-in writes the holders' byte as its last step ahead
/// of its call, under a limit of 10 seconds. Each start returns at or after the limit and before
/// the limit plus `REAP` plus 20 seconds for host load, ahead of the stand-in's own alarm at
/// [`stalled::ALARM`] seconds. The holders' FIFO reader sees EOF when the stop terminates the
/// stand-in.
#[test]
fn a_tool_that_holds_its_standard_output_s_lock_ends_at_the_limit() {
    let limit = Duration::from_secs(10);
    let bound = limit + REAP + Duration::from_secs(20);
    assert!(bound < Duration::from_secs(stalled::ALARM.into()));
    let reason = format!("the limit of {} seconds passed", limit.as_secs());
    for role in ["pause", "splice"] {
        let scratch = Scratch::new();
        let (mut holders, _) = scratch.holders(stalled::HOLDERS);
        let tool = stalled::stand_in(&scratch, role);
        let mut isolated = Isolated::new(&tool, &[], limit.as_secs(), 4096, Stdio::piped());
        let input = isolated.input();
        assert!(holders.started(), "{role}: the stand-in runs");
        let (ended, elapsed) = isolated.timed();
        drop(input);
        assert_eq!(ended, stopped(&reason), "{role}");
        assert!(
            elapsed >= limit && elapsed < bound,
            "{role}: the start took {elapsed:?}"
        );
        assert!(holders.ended(), "{role}: the stand-in is gone");
    }
}

/// `left_behind` starts a leader whose descendant, in a session of its own and so outside the
/// stop, plays the stand-in `role` on the leader's standard output until its own alarm. The start
/// ends at its limit, waits its join's bound for the reader that the descendant keeps inside the
/// kernel, and returns with the reason that names that reader, ahead of the alarm. The
/// supervising process then ends with the descendant: it waits for its reader thread before it
/// writes its end, so the whole case lasts at least the alarm's seconds.
fn left_behind(role: &str) {
    let limit = Duration::from_secs(10);
    let least = limit + JOIN;
    let most = least + REAP + Duration::from_secs(20);
    let alarm = Duration::from_secs(stalled::ALARM.into());
    assert!(most < alarm);
    let scratch = Scratch::new();
    let (mut holders, _) = scratch.holders(stalled::HOLDERS);
    let apart = stalled::stand_in(&scratch, role);
    let body = format!("/usr/bin/setsid \"$1\" </dev/null 2>/dev/null &\n{STALL}");
    let tool = scratch.stand_in("tool", &body);
    let args = [apart.to_str().expect("a UTF-8 path")];
    let begun = Instant::now();
    let mut isolated = Isolated::new(&tool, &args, limit.as_secs(), 4096, Stdio::piped());
    let input = isolated.input();
    assert!(holders.started(), "{role}: the descendant runs");
    let (ended, elapsed) = isolated.timed();
    let whole = begun.elapsed();
    drop(input);
    let reason = format!(
        "the limit of {} seconds passed; the reader of the tool's standard output did not end \
         within {} seconds",
        limit.as_secs(),
        JOIN.as_secs()
    );
    assert_eq!(ended, stopped(&reason), "{role}");
    assert!(
        elapsed >= least && elapsed < most,
        "{role}: the start took {elapsed:?}"
    );
    assert!(whole >= alarm, "{role}: the role ended after {whole:?}");
    assert!(holders.ended(), "{role}: the descendant is gone");
}

/// The descendant's `splice` holds the pipe's lock while the pipe holds a byte, so the reader
/// waits inside its read.
#[test]
fn a_writer_outside_the_stop_that_holds_a_read_leaves_a_named_reader_behind() {
    left_behind("splice");
}

/// The descendant's `splice` holds the pipe's lock and moves no byte, so the reader waits in
/// `poll` until the stop and then inside the last close of the pipe's read end.
#[test]
fn a_writer_outside_the_stop_that_holds_the_last_close_leaves_a_named_reader_behind() {
    left_behind("hold");
}

/// A descendant that leads a session of its own stands outside the stop: after the leader's group
/// is gone, the reader of the `apart` FIFO sees `WouldBlock` while the descendant holds the write
/// end. The case closes the requester once the `apart` FIFO holds the byte the descendant writes
/// behind `setsid`, and the descendant runs until the case closes the release FIFO it reads.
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
    let mut isolated = staged.isolated(&then, &paths, LONG, 4096, Stdio::piped());
    let input = isolated.input();
    assert!(staged.holders.started(), "the leader's group runs");
    assert!(apart.started(), "the session of its own runs");
    drop(input);
    let ended = isolated.ended();
    assert_eq!(ended, stopped(REQUESTER));
    assert!(staged.holders.ended(), "the leader's group is gone");
    assert!(apart.held(), "the session of its own still runs");
    drop(release);
    assert!(apart.ended(), "the released descendant ends by itself");
}

/// The leader redirects one stream ahead of its fork, so the descendant holds the other stream
/// alone after the leader exits. The start ends within [`PROMPT`], ahead of its limit.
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
        let args = [fifo.to_str().expect("a UTF-8 path")];
        let mut isolated = Isolated::new(&tool, &args, LONG, 4096, Stdio::piped());
        let input = isolated.input();
        let (ended, elapsed) = isolated.timed();
        drop(input);
        let reason = format!("the tool exited and a process it started holds its {name} open");
        assert_eq!(ended, Ended::Stopped(reason), "{redirect}");
        assert!(elapsed < PROMPT, "{redirect}: the start took {elapsed:?}");
        assert!(holders.ended(), "the descendant that holds {name} is gone");
    }
}

/// Closing the requester's write end or sending a byte through it stops the stalled tool, also
/// where the tool closed both of its output streams. The descendant writes `x` first; in the
/// `closed` rows the leader writes `y` behind closing both streams, so the second byte of the
/// holders' FIFO confirms the closing before the requester acts. The start ends within
/// [`PROMPT`], ahead of its limit. The control, an open and idle requester that runs to the
/// limit, is `a_descendant_that_outlives_its_leader_ends_with_the_leader_s_group_at_the_limit`.
#[test]
fn the_requester_s_close_or_byte_ends_a_stalled_tool_and_its_descendant() {
    let closed = "exec >&- 2>&-\nprintf y >&3\nexec /bin/sleep 300\n";
    let rows = [
        (false, STALL, 1),
        (true, STALL, 1),
        (false, closed, 2),
        (true, closed, 2),
    ];
    for (sends, then, bytes) in rows {
        let mut staged = Staged::new();
        let mut isolated = staged.isolated(then, &[], LONG, 4096, Stdio::piped());
        let mut input = isolated.input();
        assert!(staged.holders.reached(bytes), "the stand-in runs");
        match (sends, input.as_mut()) {
            (true, Some(input)) => input.write_all(b"x").expect("the byte is sent"),
            _ => drop(input.take()),
        }
        let (ended, elapsed) = isolated.timed();
        drop(input);
        assert_eq!(ended, stopped(REQUESTER), "{sends:?} {then}");
        assert!(elapsed < PROMPT, "{then}: the start took {elapsed:?}");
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
    let isolated = staged.isolated(STALL, &[], LONG, 4096, Stdio::from(reader));
    assert!(staged.holders.started(), "the stand-in runs");
    requesting.kill().expect("the requesting process is killed");
    requesting.wait().expect("the requesting process is reaped");
    let (ended, elapsed) = isolated.timed();
    assert_eq!(ended, stopped(REQUESTER));
    assert!(elapsed < PROMPT, "the start took {elapsed:?}");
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
        let mut isolated = staged.isolated(then, &[], LONG, bytes, Stdio::piped());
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

/// The stand-in writes a line, closes its standard output, waits a second and finds the
/// supervisor's read end of that pipe among the supervisor's descriptors. In the `writes` row it
/// opens a write end via the descriptor path, writes a second line, and closes the write end. In
/// the `holds` row a descendant keeps an inherited write end open across the leader's exit. The
/// control exits after the lookup. A clean end holds every line the stand-in wrote: the `writes`
/// row ends as a held stream, or clean with both lines where the reader had not yet read the
/// pipe's end at the second write.
///
/// `victim` makes a stale `target` observable: a write through the preset path would create the
/// file. Exit code 3 distinguishes a failed lookup from the `control` row's successful lookup.
#[test]
fn a_line_or_a_writer_behind_a_stream_s_end_is_never_lost_in_a_clean_end() {
    let found = |holder: &str| {
        format!(
            "pipe=$(/usr/bin/readlink /proc/$$/fd/1)\nprintf 'one\\n'\nexec 1>&-\n\
             /bin/sleep 1\ntarget=\nfor end in /proc/{holder}/fd/*; do\n\
             [ \"$(/usr/bin/readlink \"$end\")\" = \"$pipe\" ] && target=$end\ndone\n\
             [ -n \"$target\" ] || exit 3\n"
        )
    };
    let held = stopped("the tool exited and a process it started holds its standard output open");
    let clean = |code: u8, stdout: &[u8]| Ended::Clean {
        code,
        stdout: stdout.to_vec(),
        stderr: Vec::new(),
    };
    let rows = [
        ("writes", "$PPID", "printf 'two\\n' > \"$target\"\n"),
        ("holds", "$PPID", "exec 3> \"$target\"\n/bin/sleep 300 &\n"),
        ("control", "$PPID", "exit 0\n"),
        ("unmatched", "$$", "printf 'two\\n' > \"$target\"\n"),
    ];
    for (row, holder, then) in rows {
        let scratch = Scratch::new();
        let victim = scratch.path().join("victim");
        let preset = format!("target={}\n", shell_word(&victim));
        let tool = scratch.stand_in("tool", &format!("{preset}{}{then}", found(holder)));
        let ended = started(&tool, &[], 30, 4096);
        match row {
            "writes" => assert!(
                ended == held || ended == clean(0, b"one\ntwo\n"),
                "{ended:?}"
            ),
            "holds" => assert_eq!(ended, held),
            "control" => assert_eq!(ended, clean(0, b"one\n")),
            _ => assert_eq!(ended, clean(3, b"one\n")),
        }
        assert!(!victim.exists(), "{row}: the stand-in wrote {victim:?}");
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
/// missing marker shows that no command of the stand-in ran. The control holds the requester's
/// pipe open, and the marker stands.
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
            let clean = Ended::Clean {
                code: 0,
                stdout: Vec::new(),
                stderr: Vec::new(),
            };
            assert_eq!(ended, clean);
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

/// The stand-in is the start's direct child and writes its marker as its first command. The rows
/// differ from the control's in the role's settings: a signal its record holds ahead of the start;
/// a filter that fails `pidfd_open`, which the group stop needs; a filter that lets the open
/// through and fails `waitid` on a process descriptor, the stop's first wait; a soft limit of
/// descriptors that the role's open files fill, so the probe's open fails with `EMFILE`; and the
/// signal with the first filter, where the probe's refusal stands ahead of the last look at the
/// signal record.
///
/// The `wait-childless` row's filter answers `waitid` on a process descriptor with `ECHILD`, the
/// answer that the group stop reads as a reap by another waiter. The `wait-interrupted` row's
/// answers it with `EINTR` at every call, and the `wait-running` row's with success and no status.
/// The `waitpid-refused` row's filter fails `wait4`, the stop's reap, and the role's check that it
/// holds no child then shows the probe's other reap. The `threads-refused` row's filter fails
/// `clone3`, through which the C library starts a reader's thread.
#[test]
fn a_recorded_signal_or_a_refused_process_descriptor_starts_no_stand_in() {
    let scratch = Scratch::new();
    let tool = scratch.stand_in("tool", "printf ran > \"$1\"\n");
    let refused = io::Error::from_raw_os_error(libc::EPERM);
    let descriptor = format!(
        "a process descriptor cannot be opened, so no stop could signal the tool: {refused}"
    );
    let wait = format!(
        "waitid on a process descriptor failed, so no stop could signal the tool: {refused}"
    );
    let childless = "waitid on a process descriptor answered ECHILD for an ended child that is \
                     held unreaped, so no stop could signal the tool";
    let interrupted = format!(
        "waitid on a process descriptor failed, so no stop could signal the tool: {}",
        io::Error::from_raw_os_error(libc::EINTR)
    );
    let running = "waitid on a process descriptor reported a running child for an ended one, so \
                   no stop could signal the tool";
    let unreaped = format!("the probe's child cannot be reaped by waitpid: {refused}");
    let unasked = format!("the wait for the probe's child failed: {refused}");
    let unread = format!(
        "a reader of the tool's output cannot start: {}",
        io::Error::from_raw_os_error(libc::EAGAIN)
    );
    let full = io::Error::from_raw_os_error(libc::EMFILE);
    let full =
        format!("a process descriptor cannot be opened, so no stop could signal the tool: {full}");
    let rows: [(&str, &[&str], Option<String>); 12] = [
        ("control", &[], None),
        ("signalled", &[SIGNALLED], Some("took signal 15".to_owned())),
        ("refused", &[PIDFD_REFUSED], Some(descriptor.clone())),
        ("wait-refused", &[WAIT_REFUSED], Some(wait)),
        (
            "wait-childless",
            &[WAIT_CHILDLESS],
            Some(childless.to_owned()),
        ),
        ("wait-interrupted", &[WAIT_INTERRUPTED], Some(interrupted)),
        ("wait-running", &[WAIT_RUNNING], Some(running.to_owned())),
        ("waitpid-refused", &[WAITPID_REFUSED], Some(unreaped)),
        ("threads-refused", &[THREADS_REFUSED], Some(unread)),
        ("wait-by-id-refused", &[WAIT_BY_ID_REFUSED], Some(unasked)),
        ("spent", &[DESCRIPTORS_SPENT], Some(full)),
        (
            "signalled-and-refused",
            &[SIGNALLED, PIDFD_REFUSED],
            Some(descriptor),
        ),
    ];
    for (name, settings, reason) in rows {
        let marker = scratch.path().join(name);
        let args = [marker.to_str().expect("a UTF-8 path")];
        let mut isolated = Isolated::with(&tool, &args, 30, 4096, Stdio::piped(), settings);
        let held = isolated.input();
        let ended = isolated.ended();
        drop(held);
        let read = crate::process_support::marker(&marker);
        match reason {
            None => {
                let clean = Ended::Clean {
                    code: 0,
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                };
                assert_eq!(ended, clean);
                assert_eq!(read.expect("the marker reads"), b"ran");
            }
            Some(reason) => {
                assert_eq!(ended, Ended::Refused(reason), "{name}");
                let missing = read.map_err(|error| error.kind());
                assert_eq!(missing, Err(io::ErrorKind::NotFound), "{name}");
            }
        }
    }
}
