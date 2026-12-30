//! The supervisor credits only a child's completed one-test run and reaps
//! every child it starts. The cases run `a_control_child` of this
//! executable in a child, with the scenario its environment names.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::launch::{CREATING, UNWRITTEN, Word, Written, piped, raw, send, status, waits};
use super::{
    CUT, DRAINS, ExactChild, GRACE, KEPT_BYTES, Launch, Launched, Outcome, UNREAPED, credited,
    entered, enters, is_child, reap_unreaped, report, run, signals_sent,
};
use crate::detaches::detaches;
use crate::{Kept, forget_payload};

const CONTROL: &str = "child::tests::a_control_child";
const SCENARIO: &str = "EXACT_CHILD_SCENARIO";
const DEADLINE: Duration = Duration::from_secs(60);
/// Bounds a stalled control child's lifetime if its parent is killed.
const STRAY: Duration = Duration::from_secs(600);

/// An ordinary run passes `a_control_child` at once; its scenarios run only
/// under the supervisor.
#[test]
fn a_control_child() {
    if !is_child(CONTROL) {
        return;
    }
    report(&entered(CONTROL));
    match std::env::var(SCENARIO).as_deref() {
        Ok("pass") => report("passing"),
        Ok("release") => released(None),
        Ok("chatter") => released(Some(Duration::from_millis(1))),
        Ok("silent") => {
            report("silencing");
            silenced();
            released(None);
        }
        Ok("prompted") => prompted(),
        Ok("bears") => {
            let mut borne = std::process::Command::new("cat")
                .stdout(std::process::Stdio::null())
                .spawn()
                .expect("premise: `cat` starts");
            report(&format!("bore {}", borne.id()));
            let start = Instant::now();
            let ended = loop {
                let polled = borne
                    .try_wait()
                    .expect("premise: the child waits for `cat`");
                if let Some(ended) = polled {
                    break ended;
                }
                if start.elapsed() >= STRAY {
                    let _ = borne.kill();
                    let _ = borne.wait();
                    std::process::exit(6);
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            assert!(ended.success(), "premise: `cat` ends at its input's end");
            report("passing");
        }
        Ok("panic") => panic!("the control child's test fails"),
        Ok("stall") => {
            report("stalling");
            let start = Instant::now();
            while start.elapsed() < STRAY {
                std::thread::park_timeout(STRAY);
            }
            std::process::exit(4);
        }
        scenario => panic!("no scenario {scenario:?}"),
    }
}

/// `Watchdog` exits the process with code 5 when its bound elapses.
/// Dropping it cancels the bound and joins its thread.
struct Watchdog {
    cancel: Option<std::sync::mpsc::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Watchdog {
    fn start(bound: Duration) -> Self {
        let (cancel, cancelled) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            if cancelled.recv_timeout(bound) == Err(RecvTimeoutError::Timeout) {
                std::process::exit(5);
            }
        });
        Self {
            cancel: Some(cancel),
            thread: Some(thread),
        }
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        drop(self.cancel.take());
        if let Some(thread) = self.thread.take() {
            forget_payload(thread.join());
        }
    }
}

/// `silenced` points the child's standard output and standard error at
/// `/dev/null`, which closes the child's ends of both pipes while it runs.
fn silenced() {
    let null = fs::OpenOptions::new().write(true).open("/dev/null");
    let null = null.expect("premise: the child opens `/dev/null`");
    for target in [libc::STDOUT_FILENO, libc::STDERR_FILENO] {
        // SAFETY: `dup2` takes both descriptors by value, and `null` stays
        // open across the call.
        let placed = unsafe { libc::dup2(null.as_raw_fd(), target) };
        assert_eq!(
            placed, target,
            "premise: the child points {target} at `/dev/null`"
        );
    }
}

/// The child reports `passing` on stdin EOF and exits with code 5 if the
/// wait reaches [`STRAY`]. With `chatter` it reports a line at each period
/// while it waits.
/// The child also exits with code 5 if the reader disconnects before
/// delivering a result.
fn released(chatter: Option<Duration>) {
    let watchdog = Watchdog::start(STRAY);
    let (told, ended) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut held = Vec::new();
        let _ = told.send(io::stdin().read_to_end(&mut held));
    });
    let start = Instant::now();
    let read = loop {
        let left = STRAY.saturating_sub(start.elapsed());
        if left.is_zero() {
            std::process::exit(5);
        }
        match ended.recv_timeout(chatter.map_or(left, |period| period.min(left))) {
            Ok(read) => break read,
            Err(RecvTimeoutError::Disconnected) => std::process::exit(5),
            Err(RecvTimeoutError::Timeout) if chatter.is_some() => report("chattering"),
            Err(RecvTimeoutError::Timeout) => {}
        }
    };
    read.expect("premise: the child's standard input is a pipe");
    reader.join().unwrap();
    drop(watchdog);
    report(&format!("detached {}", detaches()));
    report("passing");
}

#[test]
fn a_released_control_child_detaches_no_thread() {
    let child =
        ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, OsStr::new("release"))]).unwrap();
    drop(HELD.take());
    let outcome = child.finish(Instant::now() + DEADLINE);
    let Outcome::Completed { reports } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        reports,
        [
            entered(CONTROL),
            "detached 0".to_owned(),
            "passing".to_owned()
        ]
    );
}

const PROMPTED: usize = 1024;

fn prompted_line(prompt: u8) -> String {
    format!("{} {}", char::from(prompt), "x".repeat(PROMPTED - 2))
}

fn prompted() {
    let watchdog = Watchdog::start(STRAY);
    let mut stdin = io::stdin().lock();
    let mut prompt = [0_u8; 1];
    loop {
        match stdin.read(&mut prompt) {
            Ok(0) => break,
            Ok(_) if prompt[0] == b'\n' => {
                let _ = writeln!(io::stderr());
            }
            Ok(_) => {
                let line = prompted_line(prompt[0]);
                report(&line);
                let _ = writeln!(io::stderr(), "{line}");
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => panic!("premise: the child reads its prompts: {error}"),
        }
    }
    drop(watchdog);
    report(&format!("detached {}", detaches()));
    report("passing");
}

fn control(scenario: &str) -> ExactChild {
    ExactChild::spawn(CONTROL, &[(SCENARIO, OsStr::new(scenario))]).unwrap()
}

/// A child that exits zero after its one test passed is credited, with the
/// lines it reported, in order.
#[test]
fn a_child_that_passes_its_one_test_is_credited_with_its_reports() {
    let outcome = control("pass").finish(Instant::now() + DEADLINE);
    assert!(credited(CONTROL, &outcome), "{outcome:?}");
    let Outcome::Completed { reports } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(reports, [entered(CONTROL), "passing".to_owned()]);
}

#[test]
fn the_selected_child_is_credited_even_with_a_conflicting_marker_entry() {
    let outcome = ExactChild::spawn(
        CONTROL,
        &[
            (SCENARIO, OsStr::new("pass")),
            (super::MARKER, OsStr::new("")),
        ],
    )
    .unwrap()
    .finish(Instant::now() + DEADLINE);
    assert!(credited(CONTROL, &outcome), "{outcome:?}");
}

/// A child whose one test fails is not credited, although it entered the
/// body: libtest exits 101, and the outcome carries the child's output.
#[test]
fn a_child_whose_test_fails_is_not_credited() {
    let outcome = control("panic").finish(Instant::now() + DEADLINE);
    assert!(!credited(CONTROL, &outcome), "{outcome:?}");
    let Outcome::Failed { status, stdout, .. } = &outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(status.code(), Some(101));
    assert!(stdout.iter().any(|line| line.contains(&entered(CONTROL))));
}

/// A child still running at its deadline is killed and reaped before
/// `finish` returns: the outcome is a stall that holds what the child
/// reported, it is not credited, and the child's process is gone.
#[test]
fn a_child_still_running_at_its_deadline_is_killed_and_reaped() {
    let mut child = control("stall");
    let id = child.id();
    let until = Instant::now() + DEADLINE;
    while child
        .next_report(until)
        .is_some_and(|line| line != "stalling")
    {}
    let outcome = child.finish(Instant::now());
    assert!(!credited(CONTROL, &outcome), "{outcome:?}");
    let Outcome::Stalled { reports, .. } = &outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(*reports, [entered(CONTROL), "stalling".to_owned()]);
    assert!(!Path::new(&format!("/proc/{id}")).exists());
}

/// A child that outlives its bound is killed and reaped at the bound: the
/// call returns well inside the minute the child would sleep, the outcome
/// is a stall, which nothing credits, and the child's process is gone.
#[test]
fn a_child_that_outlives_its_bound_is_killed_at_the_bound() {
    let id = "child::tests::a_child_that_outlives_its_bound_is_killed_at_the_bound";
    if is_child(id) {
        std::thread::sleep(Duration::from_secs(60));
        return;
    }
    let started = Instant::now();
    let child = ExactChild::spawn(id, &[]).unwrap();
    let process = child.id();
    let outcome = child.finish(Instant::now() + Duration::from_millis(500));
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_secs(30), "{elapsed:?}");
    assert!(matches!(outcome, Outcome::Stalled { .. }), "{outcome:?}");
    assert!(!credited(id, &outcome), "{outcome:?}");
    assert!(
        format!("{outcome:?}").starts_with("stalled\n"),
        "{outcome:?}"
    );
    assert!(!Path::new(&format!("/proc/{process}")).exists());
}

/// The threads that read a child's pipes are kept: the calling thread
/// detaches no thread across a child's start and its end.
#[test]
fn a_childs_start_and_end_detach_no_thread() {
    let before = detaches();
    let outcome = control("pass").finish(Instant::now() + DEADLINE);
    assert!(credited(CONTROL, &outcome), "{outcome:?}");
    assert_eq!(detaches() - before, 0);
}

/// `enters` is true in the child alone, where the marker names the case,
/// and false in the parent once the child's one test has passed.
#[test]
fn enters_is_true_in_the_child_alone() {
    let id = "child::tests::enters_is_true_in_the_child_alone";
    if !enters(id, DEADLINE) {
        assert!(!is_child(id));
        return;
    }
    assert!(is_child(id));
    report("the child entered");
}

/// `run` runs its body in the child alone, where the marker names the
/// case, and returns in the parent once the child's one test has passed.
#[test]
fn run_runs_its_body_in_the_child_alone() {
    let id = "child::tests::run_runs_its_body_in_the_child_alone";
    run(id, DEADLINE, || {
        assert!(is_child(id));
        report("the body ran");
    });
}

/// At its deadline, `drain_until` leaves any remaining queued lines for a
/// later drain.
#[test]
fn a_drain_ends_at_its_deadline() {
    let (send, lines) = std::sync::mpsc::channel();
    for line in ["one", "two", "three"] {
        send.send(line.to_owned()).unwrap();
    }
    let mut pipe = super::Lines::queued(lines);
    let began = Instant::now();
    let open = pipe.drain_until(began + Duration::from_millis(200));
    let took = began.elapsed();
    let queued = ["one", "two", "three"].map(str::to_owned).to_vec();
    assert_eq!(open, (queued, true));
    assert!(
        took >= Duration::from_millis(200) && took < Duration::from_secs(5),
        "{took:?}"
    );
    send.send("late".to_owned()).unwrap();
    let past = pipe.drain_until(Instant::now());
    assert_eq!(
        past,
        (Vec::new(), true),
        "a drain takes a line behind its deadline, or does not report the cut"
    );
    drop(send);
    let began = Instant::now();
    let closed = pipe.drain_until(began + Duration::from_secs(5));
    let took = began.elapsed();
    assert_eq!(
        closed,
        (vec!["late".to_owned()], false),
        "a drain's deadline loses a queued line, or a closed pipe reads as cut"
    );
    assert!(took < Duration::from_secs(5), "{took:?}");

    const QUEUED: usize = 1_000_000;
    let (send, lines) = std::sync::mpsc::channel();
    for _ in 0..QUEUED {
        send.send(String::new()).unwrap();
    }
    let mut flooded = super::Lines::queued(lines);
    let (taken, cut) = flooded.drain_until(Instant::now() + Duration::from_millis(1));
    assert!(
        taken.len() < QUEUED,
        "a drain bounded at a millisecond takes all {QUEUED} queued lines"
    );
    assert!(
        cut,
        "a drain that left lines queued does not report the cut"
    );
}

fn queued(lines: &[&str]) -> (std::sync::mpsc::Sender<String>, super::Lines) {
    let (send, receive) = std::sync::mpsc::channel();
    for line in lines {
        send.send((*line).to_owned()).unwrap();
    }
    (send, super::Lines::queued(receive))
}

#[test]
fn a_muted_pipes_lines_end_at_its_byte_budget() {
    let owned = |lines: &[&str]| {
        lines
            .iter()
            .map(|line| (*line).to_owned())
            .collect::<Vec<_>>()
    };
    let soon = || Instant::now() + Duration::from_secs(5);

    let (send, mut pipe) = queued(&["one", "two", "three", "four"]);
    pipe.mute(8);
    let began = Instant::now();
    let taken = pipe.drain_until(began + Duration::from_secs(5));
    let took = began.elapsed();
    assert_eq!(
        taken,
        (owned(&["one", "two"]), true),
        "a drain of 8 bytes takes another count of lines, or does not report the cut"
    );
    assert!(took < Duration::from_secs(5), "{took:?}");
    drop(send);
    assert_eq!(
        pipe.drain_until(soon()),
        (Vec::new(), true),
        "a later drain collects past the budget"
    );

    let (send, mut pipe) = queued(&["three", "x"]);
    pipe.mute(6);
    drop(send);
    assert_eq!(
        pipe.drain_until(soon()),
        (owned(&["three"]), true),
        "a line that fills the budget with its separator does not fit, or a line behind it does"
    );

    let (send, mut pipe) = queued(&["three"]);
    pipe.mute(5);
    drop(send);
    assert_eq!(
        pipe.drain_until(soon()),
        (Vec::new(), true),
        "a line of the budget's own length passes it with its separator"
    );

    let (send, mut pipe) = queued(&[""; 9]);
    pipe.mute(8);
    drop(send);
    assert_eq!(
        pipe.drain_until(soon()),
        (owned(&[""; 8]), true),
        "an empty line costs the budget nothing"
    );

    let (send, mut pipe) = queued(&["five"]);
    pipe.mute(8);
    drop(send);
    assert_eq!(
        pipe.drain_behind(owned(&["one", "two"])),
        owned(&["one", "two", CUT]),
        "the lines already seen do not count against the budget"
    );

    let (send, mut pipe) = queued(&["late"]);
    pipe.mute(5);
    drop(send);
    assert_eq!(
        pipe.drain_behind(owned(&["one", "two", "three"])),
        owned(&["one", CUT]),
        "the lines already seen pass the budget"
    );

    let (send, mut pipe) = queued(&["three"]);
    drop(send);
    assert_eq!(
        pipe.drain_behind(owned(&["one", "two"])),
        owned(&["one", "two", "three"]),
        "a pipe that is not muted cuts its lines"
    );
}

#[test]
fn a_muted_pipe_that_closes_names_its_cut_only_behind_a_discarded_line() {
    let (read, mut write) = io::pipe().expect("premise: the case makes a pipe");
    let mut pipe = super::Lines::of(Some(read));
    writeln!(write, "first").unwrap();
    assert_eq!(
        pipe.lines.recv_timeout(Duration::from_secs(20)).as_deref(),
        Ok("first"),
        "premise: the reader forwards a line"
    );
    pipe.mute(KEPT_BYTES);
    writeln!(write, "late").unwrap();
    drop(write);
    assert_eq!(
        pipe.drain(),
        [CUT],
        "a muted pipe that closes behind a discarded line names no cut, or keeps the line"
    );

    let (read, write) = io::pipe().expect("premise: the case makes a pipe");
    let mut pipe = super::Lines::of(Some(read));
    pipe.mute(KEPT_BYTES);
    drop(write);
    assert_eq!(
        pipe.drain(),
        Vec::<String>::new(),
        "a muted pipe that closes with nothing discarded names a cut"
    );
}

#[test]
fn a_muted_reader_reads_its_pipe_and_forwards_nothing_until_its_drop() {
    let id = "child::tests::a_muted_reader_reads_its_pipe_and_forwards_nothing_until_its_drop";
    run(id, DEADLINE, || {
        let (read, mut write) = io::pipe().expect("premise: the case makes a pipe");
        let mut pipe = super::Lines::of(Some(read));
        writeln!(write, "first").unwrap();
        assert_eq!(
            pipe.lines.recv_timeout(Duration::from_secs(20)).as_deref(),
            Ok("first"),
            "premise: the reader forwards a line"
        );
        pipe.mute(KEPT_BYTES);
        let line = "x".repeat(63);
        for _ in 0..4096 {
            writeln!(write, "{line}").expect("a muted reader stops reading its pipe");
        }
        assert_eq!(
            pipe.lines.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty),
            "a muted reader forwards a line"
        );
        drop(pipe);
        let closed = (0..16384).find_map(|_| writeln!(write, "{line}").err());
        assert_eq!(
            closed.map(|error| error.kind()),
            Some(io::ErrorKind::BrokenPipe),
            "the reader of a dropped pipe reads on"
        );

        let chunk = [b'x'; 64];
        for muted in [true, false] {
            let (read, mut write) = io::pipe().expect("premise: the case makes a pipe");
            let mut pipe = super::Lines::of(Some(read));
            if muted {
                pipe.mute(KEPT_BYTES);
            }
            for _ in 0..4096 {
                write
                    .write_all(&chunk)
                    .expect("a reader stops reading output that has no line feed");
            }
            assert_eq!(
                pipe.lines.try_recv(),
                Err(std::sync::mpsc::TryRecvError::Empty),
                "a reader forwards output that has no line feed (muted: {muted})"
            );
            drop(pipe);
            let closed = (0..16384).find_map(|_| write.write_all(&chunk).err());
            assert_eq!(
                closed.map(|error| error.kind()),
                Some(io::ErrorKind::BrokenPipe),
                "the reader of a dropped pipe reads on through output that has no line feed \
                 (muted: {muted})"
            );
        }
    });
}

/// A reader that is not muted forwards each line whole, whatever pieces
/// its reads return: a line longer than one read, an empty line, bytes
/// that are no UTF-8, and a last line that ends at the pipe's close.
#[test]
fn a_reader_joins_the_pieces_of_each_line() {
    let long = "y".repeat(3 * super::PIECE + 17);
    let exact = "z".repeat(super::PIECE - 1);
    let (read, mut write) = io::pipe().expect("premise: the case makes a pipe");
    let mut pipe = super::Lines::of(Some(read));
    let written = std::thread::spawn(move || {
        for part in [
            b"one\n\ntwo\n".as_slice(),
            long.as_bytes(),
            b"\n",
            exact.as_bytes(),
            b"\n",
            b"\xff\n",
            b"last",
        ] {
            write.write_all(part).expect("the reader reads the pipe");
        }
        (long, exact)
    });
    let lines = pipe.drain();
    let (long, exact) = written.join().expect("the writer ends");
    assert_eq!(
        lines,
        ["one", "", "two", &long, &exact, "\u{fffd}", "last"],
        "the reader's lines differ from the lines written"
    );
}

/// A line that the mute finds partly read is discarded whole, with the
/// lines behind it.
#[test]
fn a_mute_discards_the_line_it_cuts() {
    let (read, mut write) = io::pipe().expect("premise: the case makes a pipe");
    let mut pipe = super::Lines::of(Some(read));
    write.write_all(b"par").unwrap();
    pipe.mute(KEPT_BYTES);
    write.write_all(b"tial\nnext\n").unwrap();
    drop(write);
    assert_eq!(
        pipe.drain(),
        [CUT],
        "a muted reader forwards a line, or names no cut behind a discarded one"
    );
}

/// A child that has ended with both its pipes closed leaves no reader
/// thread unjoined: the supervisor joins each reader once the drain of its
/// pipe finds the reader gone. The case runs alone in a child process, so
/// the list of kept readers there holds this case's own and no other's.
#[test]
fn a_finished_childs_readers_are_joined_at_its_end() {
    let id = "child::tests::a_finished_childs_readers_are_joined_at_its_end";
    run(id, DEADLINE, || {
        let outcome = control("pass").finish(Instant::now() + DEADLINE);
        assert!(credited(CONTROL, &outcome), "{outcome:?}");
        assert_eq!(super::READERS.held(), 0);
    });
}

/// `answered` installs a seccomp filter on the calling thread. The filter
/// returns `verdict` for each system call in `calls` and allows every other
/// system call. If `prctl` or `seccomp` fails, `answered` panics with the
/// failing call's OS error.
fn answered(calls: &[libc::c_long], verdict: u32) {
    // `seccomp_data` holds the system call's number at offset 0. Each
    // comparison jumps to the last statement, which returns `verdict`, when
    // the number equals the comparison's `k` field.
    let mut filter = vec![statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0)];
    for (to_verdict, call) in (1..=calls.len()).rev().zip(calls) {
        filter.push(libc::sock_filter {
            jt: u8::try_from(to_verdict).unwrap(),
            k: u32::try_from(*call).unwrap(),
            ..statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 0)
        });
    }
    filter.push(statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW));
    filter.push(statement(libc::BPF_RET, verdict));
    install(&mut filter);
}

fn statement(code: u32, k: u32) -> libc::sock_filter {
    libc::sock_filter {
        code: u16::try_from(code).unwrap(),
        jt: 0,
        jf: 0,
        k,
    }
}

fn install(filter: &mut [libc::sock_filter]) {
    let installed = installed(filter, 0);
    assert_eq!(installed, 0, "premise: the installation returns 0");
}

fn installed(filter: &mut [libc::sock_filter], flags: libc::c_ulong) -> libc::c_long {
    let program = libc::sock_fprog {
        len: u16::try_from(filter.len()).unwrap(),
        filter: filter.as_mut_ptr(),
    };
    let (set, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    let mode = libc::c_long::from(u16::try_from(libc::SECCOMP_SET_MODE_FILTER).unwrap());
    let flags = libc::c_long::try_from(flags).unwrap();
    // SAFETY: `PR_SET_NO_NEW_PRIVS` takes its arguments by value.
    let unprivileged =
        unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, set, unused, unused, unused) };
    assert_eq!(
        unprivileged,
        0,
        "premise: this thread sets no_new_privs: {}",
        io::Error::last_os_error()
    );
    // SAFETY: `program.filter` points to the statements in `filter`'s
    // buffer. Both `program` and the buffer live through the `seccomp`
    // call, during which the kernel copies the statements.
    let installed = unsafe {
        raw(
            libc::SYS_seccomp,
            [mode, flags, (&raw const program) as usize as Word, 0, 0, 0],
        )
    };
    assert!(
        installed >= 0,
        "premise: this thread installs a seccomp filter: {}",
        io::Error::last_os_error()
    );
    installed
}

/// The filter answers `pidfd_send_signal` with `EPERM` where the low word
/// of the signal argument is 0 and allows every other system call.
fn refuses_signal_zero() {
    let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
    answered_where(libc::SYS_pidfd_send_signal, 1, 0, refusal);
}

/// The filter returns `verdict` for `call` where the low word of the
/// argument at `index`, counted from 0, equals `word`. It allows every
/// other system call.
fn answered_where(call: libc::c_long, index: u32, word: u32, verdict: u32) {
    compared(
        call,
        index,
        (libc::BPF_JEQ, word),
        verdict,
        libc::SECCOMP_RET_ALLOW,
    );
}

/// The filter returns `verdict` for `call` unless the low word of the
/// argument at `index`, counted from 0, equals `word`. It allows every
/// other system call.
fn answered_unless(call: libc::c_long, index: u32, word: u32, verdict: u32) {
    compared(
        call,
        index,
        (libc::BPF_JEQ, word),
        libc::SECCOMP_RET_ALLOW,
        verdict,
    );
}

fn compared(call: libc::c_long, index: u32, test: (u32, u32), same: u32, other: u32) {
    install(&mut comparison(call, index, test, same, other));
}

/// The filter returns `same` for `call` where `test` holds of the low word
/// of the argument at `index`, counted from 0, and `other` for `call`
/// elsewhere. It allows every other system call.
fn comparison(
    call: libc::c_long,
    index: u32,
    test: (u32, u32),
    same: u32,
    other: u32,
) -> [libc::sock_filter; 7] {
    let jump = |test: u32, k: u32, jf: u8| libc::sock_filter {
        jf,
        ..statement(libc::BPF_JMP | test | libc::BPF_K, k)
    };
    // `seccomp_data` holds each argument as 8 bytes from offset 16. A
    // big-endian target stores an argument's low word 4 bytes further.
    let low = if cfg!(target_endian = "big") { 4 } else { 0 };
    [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0),
        jump(libc::BPF_JEQ, u32::try_from(call).unwrap(), 4),
        statement(
            libc::BPF_LD | libc::BPF_W | libc::BPF_ABS,
            16 + 8 * index + low,
        ),
        jump(test.0, test.1, 1),
        statement(libc::BPF_RET, same),
        statement(libc::BPF_RET, other),
        statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW),
    ]
}

fn descriptor(child: &ExactChild) -> &OwnedFd {
    let started = child.started.as_ref();
    started
        .expect("premise: the supervisor holds its child")
        .descriptor()
}

fn opens(process: libc::pid_t) -> libc::c_long {
    // SAFETY: `pidfd_open` takes a process ID and flags by value.
    unsafe { raw(libc::SYS_pidfd_open, [Word::from(process), 0, 0, 0, 0, 0]) }
}

fn open_descriptors() -> BTreeSet<RawFd> {
    let table = Path::new("/proc/thread-self/fd");
    let listing = fs::canonicalize(table).expect("premise: `/proc` shows the thread's table");
    fs::read_dir(table)
        .expect("premise: `/proc` lists the thread's descriptors")
        .map(|entry| entry.expect("premise: the listing reads each entry"))
        .filter(|entry| {
            let names = fs::read_link(entry.path()).expect("premise: an entry names its file");
            names != listing
        })
        .map(|entry| {
            let name = entry.file_name();
            let number = name.to_str().and_then(|number| number.parse().ok());
            number.unwrap_or_else(|| panic!("premise: {name:?} is a descriptor's number"))
        })
        .collect()
}

const REAP: Duration = Duration::from_secs(20);

/// The kernel writes the line `Pid:\t<pid>` into the `fdinfo` record of a
/// process descriptor, where `<pid>` identifies the referenced process.
fn names_process(descriptor: RawFd, pid: libc::pid_t) {
    let record = fs::read_to_string(format!("/proc/thread-self/fdinfo/{descriptor}"))
        .expect("premise: `/proc` shows the descriptor's record");
    assert!(
        record.lines().any(|line| line == format!("Pid:\t{pid}")),
        "descriptor {descriptor} is no process descriptor of process {pid}: {record}"
    );
}

struct Unreaped {
    case: &'static str,
    pid: libc::pid_t,
    status: Option<libc::c_int>,
}

impl Unreaped {
    fn reap(&mut self) -> Result<libc::c_int, String> {
        if let Some(status) = self.status {
            return Ok(status);
        }
        let Self { case, pid, .. } = *self;
        let until = Instant::now() + REAP;
        loop {
            let mut status = 0;
            // SAFETY: `status` provides writable storage for one `c_int`
            // throughout the `waitpid` call.
            let waited = unsafe { libc::waitpid(pid, &raw mut status, libc::WNOHANG) };
            if waited == pid {
                self.status = Some(status);
                return Ok(status);
            }
            if waited != 0 {
                let error = io::Error::last_os_error();
                return Err(format!("{case}: the wait for child {pid} fails: {error}"));
            }
            if Instant::now() >= until {
                return Err(format!(
                    "{case}: child {pid} of a failed start still runs after {REAP:?}"
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Unreaped {
    fn drop(&mut self) {
        let Err(outstanding) = self.reap() else {
            return;
        };
        if std::thread::panicking() {
            eprintln!("{outstanding}");
        } else {
            panic!("{outstanding}");
        }
    }
}

fn descriptor_zero() -> (PathBuf, String) {
    (
        fs::read_link("/proc/thread-self/fd/0").expect("descriptor 0 is open"),
        fs::read_to_string("/proc/thread-self/fdinfo/0").expect("descriptor 0 is open"),
    )
}

fn held_at_zero(text: &[u8]) -> io::PipeWriter {
    let (read, mut write) = io::pipe().expect("premise: the case makes a pipe");
    write.write_all(text).unwrap();
    placed_at_zero(read.as_raw_fd());
    write
}

fn childless() -> bool {
    let mut status = 0;
    // SAFETY: `status` provides writable storage for one `c_int`
    // throughout the `waitpid` call.
    let waited = unsafe { libc::waitpid(-1, &raw mut status, libc::WNOHANG) };
    waited == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD)
}

/// `refused` attempts to spawn `CONTROL` under the caller's filter and
/// returns the start's error. It asserts that the descriptor table,
/// descriptor 0, its text and the signal-attempt count stay unchanged, and
/// that the process has no child.
fn refused() -> io::Error {
    let before = (open_descriptors(), descriptor_zero(), signals_sent());
    let started = ExactChild::spawn(CONTROL, &[(SCENARIO, OsStr::new("pass"))]);
    let after = (open_descriptors(), descriptor_zero(), signals_sent());
    let Err(error) = started else {
        panic!("a start owns a handle that no call of the kernel wrote");
    };
    assert_eq!(after, before, "{error}");
    assert_eq!(
        read_through_zero().map_err(|error| error.raw_os_error()),
        Ok(b"held".to_vec()),
        "{error}"
    );
    assert!(childless(), "a refused start left a child: {error}");
    error
}

const GOES_ON: &str = "the case's process goes on behind the refused start";

#[test]
fn a_start_behind_an_answered_creation_executes_nothing_and_owns_nothing() {
    let id = "child::tests::a_start_behind_an_answered_creation_executes_nothing_and_owns_nothing";
    if !is_child(id) {
        let outcome = ExactChild::spawn(id, &[])
            .unwrap()
            .finish(Instant::now() + DEADLINE);
        let Outcome::Completed { reports } = &outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(*reports, [entered(id), GOES_ON.to_owned()], "{outcome:?}");
        return;
    }
    report(&entered(id));
    let _held = held_at_zero(b"held");
    answered(&[libc::SYS_clone3], libc::SECCOMP_RET_ERRNO);
    // SAFETY: the kernel fails a `clone3` of a null block of size 0
    // with `EINVAL` and creates nothing.
    let answer = unsafe { raw(libc::SYS_clone3, [0; 6]) };
    assert_eq!(answer, 0, "premise: the filter answers `clone3` with 0");
    let error = refused();
    assert_eq!(
        (error.kind(), error.to_string().as_str()),
        (
            io::ErrorKind::InvalidData,
            "`clone3` returned 0 and left the descriptor word at -1 and the thread ID words at 0 \
             and 0"
        )
    );
    report(GOES_ON);
}

#[test]
fn a_start_behind_an_answered_pipe_owns_nothing() {
    let id = "child::tests::a_start_behind_an_answered_pipe_owns_nothing";
    run(id, DEADLINE, || {
        let _held = held_at_zero(b"held");
        answered(&[libc::SYS_pipe2], libc::SECCOMP_RET_ERRNO);
        let mut ends = [7, 7];
        // SAFETY: `ends` provides writable storage for two descriptor
        // numbers throughout the `pipe2` call.
        let answer = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) };
        assert_eq!(
            (answer, ends),
            (0, [7, 7]),
            "premise: the filter answers `pipe2` with 0 and nothing is written"
        );
        let error = refused();
        assert_eq!(
            (error.kind(), error.to_string().as_str()),
            (
                io::ErrorKind::InvalidData,
                "`pipe2` returned 0 and left its descriptor words at -1 and -1"
            )
        );
    });
}

#[test]
fn a_start_succeeds_where_the_null_signal_is_refused() {
    let id = "child::tests::a_start_succeeds_where_the_null_signal_is_refused";
    run(id, DEADLINE, || {
        let stalled = control("stall");
        refuses_signal_zero();
        let probed = send(descriptor(&stalled).as_fd(), 0).map_err(|error| error.raw_os_error());
        assert_eq!(
            probed,
            Err(Some(libc::EPERM)),
            "premise: the filter refuses signal 0"
        );

        let before = open_descriptors();
        let started = ExactChild::spawn(CONTROL, &[(SCENARIO, OsStr::new("pass"))]);
        let started = started.unwrap_or_else(|error| {
            panic!("a start fails where the filter refuses signal 0: {error}")
        });
        let outcome = started.finish(Instant::now() + DEADLINE);
        assert!(credited(CONTROL, &outcome), "{outcome:?}");
        assert_eq!(open_descriptors(), before);

        let outcome = stalled.kill();
        assert!(
            matches!(
                outcome,
                Outcome::Crashed {
                    signal: libc::SIGKILL,
                    ..
                }
            ),
            "{outcome:?}"
        );
    });
}

#[test]
fn a_start_refused_at_its_wait_owns_nothing_and_sends_no_kill() {
    let id = "child::tests::a_start_refused_at_its_wait_owns_nothing_and_sends_no_kill";
    run(id, DEADLINE, || {
        let stalled = control("stall");
        answered(
            &[libc::SYS_waitid],
            libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap(),
        );
        let probed = waits(descriptor(&stalled).as_raw_fd()).map_err(|error| error.raw_os_error());
        assert_eq!(
            probed,
            Err(Some(libc::EPERM)),
            "premise: the filter refuses `waitid`"
        );
        refused_at_its_wait(id, stalled, io::ErrorKind::PermissionDenied);
    });
}

fn wait_state(descriptor: RawFd) -> (libc::c_int, [libc::c_int; 3]) {
    // SAFETY: `siginfo_t` holds integers and pointers alone, so all-zero
    // bytes are a value of it.
    let mut state: libc::siginfo_t = unsafe { std::mem::zeroed() };
    (state.si_signo, state.si_errno, state.si_code) = (77, 78, 79);
    let id = libc::id_t::try_from(descriptor).unwrap();
    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: `waitid` takes the ID's kind, the ID and the options by
    // value and writes `state`, storage for one `siginfo_t`.
    let waited = unsafe { libc::waitid(libc::P_PIDFD, id, &raw mut state, options) };
    (waited, [state.si_signo, state.si_errno, state.si_code])
}

/// A `waitid` that returns 0 and writes nothing leaves the storage as the
/// caller set it, and `waits` reads that as a failed wait.
#[test]
fn a_start_fails_where_its_wait_returns_success_and_writes_nothing() {
    let id = "child::tests::a_start_fails_where_its_wait_returns_success_and_writes_nothing";
    run(id, DEADLINE, || {
        let stalled = control("stall");
        let descriptor = descriptor(&stalled).as_raw_fd();
        assert_eq!(
            wait_state(descriptor),
            (0, [0, 0, 0]),
            "premise: the kernel writes zeros for a running child"
        );
        answered(&[libc::SYS_waitid], libc::SECCOMP_RET_ERRNO);
        assert_eq!(
            wait_state(descriptor),
            (0, [77, 78, 79]),
            "premise: the filter answers `waitid` with 0 and nothing is written"
        );
        refused_at_its_wait(id, stalled, io::ErrorKind::InvalidData);
    });
}

fn refused_at_its_wait(id: &'static str, mut stalled: ExactChild, kind: io::ErrorKind) {
    {
        let before = (open_descriptors(), signals_sent());
        let started = ExactChild::spawn(CONTROL, &[(SCENARIO, OsStr::new("pass"))]);
        let Err(error) = started else {
            panic!("a start owns a descriptor through which its wait fails");
        };
        let after = (open_descriptors(), signals_sent());
        assert_eq!(error.kind(), kind, "{error}");
        let text = error.to_string();
        let (pid, returned): (libc::pid_t, RawFd) = text
            .strip_prefix("the creation of child ")
            .and_then(|rest| rest.split_once(" wrote the descriptor "))
            .and_then(|(pid, rest)| {
                let (number, _) = rest.split_once(", through which no wait finds the child: ")?;
                Some((pid.parse().ok()?, number.parse().ok()?))
            })
            .unwrap_or_else(|| panic!("{text}"));
        let mut unreaped = Unreaped {
            case: id,
            pid,
            status: None,
        };
        let mut held = before.0.clone();
        held.insert(returned);
        assert!(!before.0.contains(&returned), "{text}");
        assert_eq!(after, (held, before.1));
        names_process(returned, pid);
        let status = unreaped
            .reap()
            .unwrap_or_else(|outstanding| panic!("{outstanding}"));
        assert!(
            !(libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGKILL),
            "a `SIGKILL` ended the child of the refused start: wait status {status:#x}"
        );
        drop(unreaped);
        let mut again = 0;
        // SAFETY: `again` provides writable storage for one `c_int`
        // throughout the `waitpid` call.
        let waited = unsafe { libc::waitpid(pid, &raw mut again, libc::WNOHANG) };
        let absent = io::Error::last_os_error().raw_os_error();
        assert_eq!(
            (waited, absent),
            (-1, Some(libc::ECHILD)),
            "a second wait for child {pid} finds a child"
        );

        let refused = stalled.child().wait().map_err(|error| error.kind());
        assert_eq!(refused.err(), Some(kind), "a wait through the descriptor");
        let stalled_id = libc::pid_t::try_from(stalled.id()).unwrap();
        let sent = signals_sent();
        drop(stalled);
        assert_eq!(signals_sent() - sent, 1);
        let mut killed = Unreaped {
            case: id,
            pid: stalled_id,
            status: None,
        };
        let status = killed
            .reap()
            .unwrap_or_else(|outstanding| panic!("{outstanding}"));
        assert!(
            libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGKILL,
            "the drop's `SIGKILL` did not end child {stalled_id}: wait status {status:#x}"
        );
    }
}

fn first_wait_refused(id: &'static str, verdict: u32, kind: io::ErrorKind) {
    run(id, DEADLINE, || {
        let polled = u32::try_from(libc::WEXITED | libc::WNOHANG).unwrap();
        answered_where(libc::SYS_waitid, 3, polled, verdict);
        let before = (open_descriptors(), signals_sent());
        let started = ExactChild::spawn(CONTROL, &[(SCENARIO, OsStr::new("pass"))]);
        let after = (open_descriptors(), signals_sent());
        let Err(error) = started else {
            panic!("a start whose first wait fails returns a supervisor");
        };
        assert_eq!(error.kind(), kind, "{error}");
        let text = error.to_string();
        let pid = text
            .strip_prefix("make the first wait for child ")
            .and_then(|rest| rest.split_once(": "))
            .and_then(|(pid, _)| pid.parse().ok())
            .unwrap_or_else(|| panic!("{text}"));
        let mut reaped = Unreaped {
            case: id,
            pid,
            status: None,
        };
        assert_eq!(after.1, before.1, "{text}");
        assert_eq!(
            unreaped(),
            1,
            "the start drops the child whose first wait failed"
        );
        let kept: Vec<_> = after.0.difference(&before.0).collect();
        assert!(
            before.0.is_subset(&after.0) && kept.len() == 1,
            "the start keeps the descriptors {kept:?}: {text}"
        );
        let status = reaped
            .reap()
            .unwrap_or_else(|outstanding| panic!("{outstanding}"));
        assert!(
            !(libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGKILL),
            "a `SIGKILL` ended the child of the failed start: wait status {status:#x}"
        );
    });
}

#[test]
fn a_start_fails_where_its_first_wait_returns_success_and_writes_nothing() {
    first_wait_refused(
        "child::tests::a_start_fails_where_its_first_wait_returns_success_and_writes_nothing",
        libc::SECCOMP_RET_ERRNO,
        io::ErrorKind::InvalidData,
    );
}

#[test]
fn a_start_fails_where_its_first_wait_is_refused() {
    first_wait_refused(
        "child::tests::a_start_fails_where_its_first_wait_is_refused",
        libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap(),
        io::ErrorKind::PermissionDenied,
    );
}

/// A listener holds the start's first wait until the child has exited and
/// answers it with `EPERM`. The handoff's wait runs in the kernel and
/// reaps the child.
#[test]
fn a_start_whose_first_wait_fails_reaps_an_exited_child_at_its_handoff() {
    let id = "child::tests::a_start_whose_first_wait_fails_reaps_an_exited_child_at_its_handoff";
    run(id, DEADLINE, || {
        let polled = u64::try_from(libc::WEXITED | libc::WNOHANG).unwrap();
        let mut polls = 0;
        let attended = attending(id, listened(libc::SYS_waitid), move |notice| {
            if notice.data.args[3] != polled {
                return Ok(continued());
            }
            polls += 1;
            if polls > 1 {
                return Ok(continued());
            }
            let record = format!("/proc/self/fdinfo/{}", notice.data.args[1]);
            let record = fs::read_to_string(record)
                .map_err(|error| format!("the waited descriptor's record is unread: {error}"))?;
            let pid = record
                .lines()
                .find_map(|line| line.strip_prefix("Pid:"))
                .and_then(|pid| pid.trim().parse().ok())
                .ok_or_else(|| format!("the waited descriptor names no process: {record}"))?;
            exits(pid);
            Ok(failure(libc::EPERM))
        });
        let before = (open_descriptors(), signals_sent());
        let started = ExactChild::spawn(CONTROL, &[(SCENARIO, OsStr::new("pass"))]);
        let after = (open_descriptors(), signals_sent());
        let Err(error) = started else {
            panic!("a start whose first wait fails returns a supervisor");
        };
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
        let text = error.to_string();
        assert!(text.starts_with("make the first wait for child "), "{text}");
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(after, before, "{text}");
        assert_eq!(unreaped(), 0, "the handoff's wait reaped the child");
        assert!(childless(), "the start leaves its child unreaped: {text}");
    });
}

fn placed_at_zero(held: RawFd) {
    // SAFETY: `dup2` takes both descriptors by value. It makes descriptor
    // 0 a duplicate of `held`, which stays open across the call.
    let duplicated = unsafe { libc::dup2(held, 0) };
    assert_eq!(
        duplicated,
        0,
        "premise: descriptor 0 duplicates a held descriptor: {}",
        io::Error::last_os_error()
    );
}

fn read_through_zero() -> io::Result<Vec<u8>> {
    let mut bytes = [0_u8; 64];
    // SAFETY: `bytes` provides writable storage for 64 bytes throughout
    // the `read` call.
    let read = unsafe { libc::read(0, bytes.as_mut_ptr().cast(), bytes.len()) };
    let read = usize::try_from(read).map_err(|_| io::Error::last_os_error())?;
    Ok(bytes[..read].to_vec())
}

fn state_of(pid: u32) -> Option<char> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, state) = stat.rsplit_once(") ")?;
    state.chars().next()
}

/// `ended` tests whether `wait` can report the child's exit.
/// `ended` requires state `Z`, the third field of `stat`, and a thread
/// count of 1, the twentieth field.
/// The kernel shows `Z` once the leader thread ends, and a wait reports the
/// exit once every other thread of the group has ended.
fn ended(stat: &str) -> bool {
    let Some((_, fields)) = stat.rsplit_once(") ") else {
        return false;
    };
    let mut fields = fields.split_ascii_whitespace();
    fields.next() == Some("Z") && fields.nth(16) == Some("1")
}

fn exits(pid: u32) {
    let until = Instant::now() + REAP;
    while !fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| ended(&stat)) {
        assert!(
            Instant::now() < until,
            "premise: every thread of the released child {pid} ends inside {REAP:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn only_a_zombie_leader_that_is_its_groups_last_thread_reads_as_ended() {
    let record = |name: &str, state: &str, threads: &str| {
        format!("7 ({name}) {state} 1 7 7 0 -1 4194560 0 0 0 0 0 0 0 0 20 0 {threads} 0 100 0 0\n")
    };
    for (name, state, threads, whole) in [
        ("child", "Z", "1", true),
        ("a) R 1 (b", "Z", "1", true),
        ("child", "Z", "2", false),
        ("child", "Z", "0", false),
        ("child", "Z", "11", false),
        ("child", "S", "1", false),
        ("child", "R", "1", false),
        ("a) Z 1 (b", "S", "1", false),
    ] {
        let record = record(name, state, threads);
        assert_eq!(ended(&record), whole, "{record:?}");
    }
    for cut in [
        "",
        "7 (child",
        "7 (child) Z",
        "7 (child) Z 1 7 7 0 -1 4194560",
    ] {
        assert!(!ended(cut), "{cut:?}");
    }
}

fn unreaped() -> usize {
    UNREAPED.lock().unwrap().len()
}

/// After `pidfd_send_signal` returns `EPERM`, `finish`,
/// the drop during unwinding after `kill` panics, and a plain drop each wait [`GRACE`] for a child that keeps running.
/// Each cleanup leaves that child in [`UNREAPED`].
/// After each of the `finish` and `kill` cases, the next start reaps the child once it has exited.
/// After a refused kill, `finish` returns [`Outcome::Stalled`] when the child exits within [`GRACE`].
/// When `wait4` and `waitid` return `EPERM`, `reap_unreaped` keeps an exited child in [`UNREAPED`].
/// The calling thread retains the seccomp filters until it exits.
#[test]
fn a_cleanup_behind_a_refused_kill_returns_inside_its_bound() {
    let id = "child::tests::a_cleanup_behind_a_refused_kill_returns_inside_its_bound";
    run(id, DEADLINE, || {
        let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
        answered(&[libc::SYS_pidfd_send_signal], refusal);
        let slack = Duration::from_secs(5);
        let held_as = |scenario: &str| {
            let child =
                ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, OsStr::new(scenario))])
                    .unwrap_or_else(|error| {
                        panic!("a start fails where signals are refused: {error}")
                    });
            let release = HELD.take().expect("the start made the child's pipe");
            (child, release)
        };
        let held_child = || held_as("release");

        let (child, release) = held_as("chatter");
        let pid = child.id();
        let probed = send(descriptor(&child).as_fd(), 0).map_err(|error| error.raw_os_error());
        assert_eq!(
            probed,
            Err(Some(libc::EPERM)),
            "premise: the filter refuses a signal through the descriptor"
        );
        let (sent, began) = (signals_sent(), Instant::now());
        let outcome = child.finish(began);
        let took = began.elapsed();
        let Outcome::Unreaped { stdout, .. } = &outcome else {
            let told = format!("{outcome:?}");
            panic!("{}", told.lines().next().unwrap_or_default());
        };
        assert_eq!(
            stdout.last().map(String::as_str),
            Some(CUT),
            "the outcome of a child that still writes does not name the cut"
        );
        let chatter = stdout
            .iter()
            .filter(|line| line.ends_with("chattering"))
            .count();
        assert!(
            chatter > 100,
            "premise: the child wrote while the cleanup ran: {chatter} lines"
        );
        assert!(!credited(CONTROL, &outcome), "{outcome:?}");
        assert!(
            format!("{outcome:?}").starts_with("left unreaped behind its kill\n"),
            "{outcome:?}"
        );
        assert!(took >= GRACE && took < GRACE + DRAINS + slack, "{took:?}");
        assert_eq!(signals_sent() - sent, 1);
        assert!(
            state_of(pid).is_some_and(|state| state != 'Z'),
            "the child ended ahead of its release"
        );
        assert_eq!(unreaped(), 1);
        drop(release);
        exits(pid);

        let (prompt, release) = held_child();
        assert_eq!(
            state_of(pid),
            None,
            "a later start leaves child {pid} unreaped"
        );
        assert_eq!(unreaped(), 0);
        let prompt_pid = prompt.id();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            drop(release);
        });
        let began = Instant::now();
        let outcome = prompt.finish(began);
        let took = began.elapsed();
        releaser.join().unwrap();
        assert!(matches!(outcome, Outcome::Stalled { .. }), "{outcome:?}");
        assert!(took < GRACE, "{took:?}");
        assert_eq!(
            state_of(prompt_pid),
            None,
            "the cleanup leaves its child unreaped"
        );
        assert_eq!(unreaped(), 0);

        let (child, release) = held_child();
        let pid = child.id();
        let began = Instant::now();
        let killed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| child.kill()));
        let took = began.elapsed();
        let told = killed
            .err()
            .and_then(|payload| payload.downcast_ref::<String>().cloned());
        let eperm = io::Error::from_raw_os_error(libc::EPERM);
        assert_eq!(told, Some(format!("kill child {pid}: {eperm}")));
        assert!(took >= GRACE && took < GRACE + slack, "{took:?}");
        assert!(
            state_of(pid).is_some_and(|state| state != 'Z'),
            "the child ended ahead of its release"
        );
        assert_eq!(unreaped(), 1);
        drop(release);
        exits(pid);
        let outcome = control("pass").finish(Instant::now() + DEADLINE);
        assert!(credited(CONTROL, &outcome), "{outcome:?}");
        assert_eq!(
            state_of(pid),
            None,
            "a later start leaves child {pid} unreaped"
        );
        assert_eq!(unreaped(), 0);

        let (child, release) = held_child();
        let (unpolled, held_past) = held_child();
        let pid = child.id();
        let began = Instant::now();
        drop(child);
        let took = began.elapsed();
        assert!(took >= GRACE && took < GRACE + slack, "{took:?}");
        assert_eq!(unreaped(), 1);
        drop(release);
        exits(pid);
        let wait_refused = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
        answered(&[libc::SYS_wait4, libc::SYS_waitid], wait_refused);
        reap_unreaped(None);
        assert_eq!(unreaped(), 1, "a refused wait drops a kept child");
        assert_eq!(state_of(pid), Some('Z'));

        let pid = unpolled.id();
        let began = Instant::now();
        drop(unpolled);
        let took = began.elapsed();
        assert!(took < GRACE, "{took:?}");
        assert_eq!(unreaped(), 2, "a failed poll drops the child it polled");
        assert!(
            state_of(pid).is_some_and(|state| state != 'Z'),
            "the child ended ahead of its release"
        );
        drop(held_past);
        exits(pid);
        reap_unreaped(None);
        assert_eq!(unreaped(), 2);
    });
}

#[test]
fn a_cleanup_keeps_the_child_that_stands_behind_a_kill_answered_with_no_such_process() {
    let id = "child::tests::a_cleanup_keeps_the_child_that_stands_behind_a_kill_answered_with_no_such_process";
    run(id, DEADLINE, || {
        let gone = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::ESRCH).unwrap();
        let kill = u32::try_from(libc::SIGKILL).unwrap();
        answered_where(libc::SYS_pidfd_send_signal, 1, kill, gone);
        let slack = Duration::from_secs(5);
        let held_child = || {
            let child =
                ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, OsStr::new("release"))])
                    .unwrap_or_else(|error| panic!("a start fails behind the filter: {error}"));
            let release = HELD.take().expect("the start made the child's pipe");
            (child, release)
        };
        let stands = |pid: u32| {
            assert!(
                state_of(pid).is_some_and(|state| state != 'Z'),
                "the child ended ahead of its release"
            );
        };
        let esrch = io::Error::from_raw_os_error(libc::ESRCH);
        let panicked = |killed: std::thread::Result<Outcome>| {
            let payload = killed.err();
            payload.and_then(|payload| payload.downcast_ref::<String>().cloned())
        };

        let (child, release) = held_child();
        let pid = child.id();
        let probed = send(descriptor(&child).as_fd(), libc::SIGKILL);
        assert_eq!(
            probed.map_err(|error| error.raw_os_error()),
            Err(Some(libc::ESRCH)),
            "premise: the filter answers a `SIGKILL` through the descriptor with `ESRCH`"
        );
        let sent = signals_sent();
        let took = Cleanup::Finish.ends(child);
        assert!(took >= GRACE && took < GRACE + DRAINS + slack, "{took:?}");
        assert_eq!(signals_sent() - sent, 1);
        stands(pid);
        reaped_behind_its_release(pid, release);

        let (child, release) = held_child();
        let pid = child.id();
        let began = Instant::now();
        let killed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| child.kill()));
        let took = began.elapsed();
        assert_eq!(panicked(killed), Some(format!("kill child {pid}: {esrch}")));
        assert!(took >= GRACE && took < GRACE + slack, "{took:?}");
        stands(pid);
        reaped_behind_its_release(pid, release);

        let (child, release) = held_child();
        let pid = child.id();
        let took = Cleanup::Drop.ends(child);
        assert!(took >= GRACE && took < GRACE + slack, "{took:?}");
        stands(pid);
        reaped_behind_its_release(pid, release);

        let (child, release) = held_child();
        let pid = child.id();
        drop(release);
        exits(pid);
        let (sent, began) = (signals_sent(), Instant::now());
        let killed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| child.kill()));
        let took = began.elapsed();
        assert_eq!(panicked(killed), Some(format!("kill child {pid}: {esrch}")));
        assert!(took < GRACE, "{took:?}");
        assert_eq!(
            signals_sent() - sent,
            1,
            "the unwind signals a child that the kill's wait reaped"
        );
        assert_eq!(
            (unreaped(), state_of(pid)),
            (0, None),
            "a kill answered with `ESRCH` leaves child {pid}, which has exited, unreaped"
        );
    });
}

/// The refused-sleep cleanup case waits for each held child's entry report
/// before starting cleanup, and the child writes that report after both
/// sleeps. When cleanup begins before an entry report, the first sleep
/// widens the window for cleanup to drop the supervisor before the shell
/// writes `late`, and the second widens the window for the reader that
/// ends at `late` to close its pipe before the shell runs `exec "$@"`. The
/// test program then starts with the read end of its standard output
/// closed. The harness's first write fails, and the child exits before
/// release.
const LATE: &str = "sleep 0.2; echo late; sleep 0.2; exec \"$@\"";

#[test]
fn a_cleanup_whose_sleeps_are_refused_keeps_the_child_that_stands_behind_a_refused_kill() {
    let id = "child::tests::a_cleanup_whose_sleeps_are_refused_keeps_the_child_that_stands_behind_a_refused_kill";
    run(id, DEADLINE, || {
        let held_child = || {
            let late = ["-c", LATE, "sh"];
            let env = [(SCENARIO, OsStr::new("release"))];
            let child = ExactChild::spawn_under_through(held, "/bin/sh", &late, CONTROL, &env)
                .unwrap_or_else(|error| panic!("premise: the case starts a held child: {error}"));
            let release = HELD.take().expect("the start made the child's pipe");
            (child, release)
        };
        let (mut killed, release) = held_child();
        let (mut finished, held_past) = held_child();
        let until = Instant::now() + REAP;
        for child in [&mut killed, &mut finished] {
            assert_eq!(
                child.next_report(until),
                Some(entered(CONTROL)),
                "premise: child {} reports its entry, its last write until its release, ahead of its cleanup",
                child.id()
            );
        }
        let pids = [killed.id(), finished.id()];
        let sent = signals_sent();
        let cleanups = std::thread::spawn(move || {
            let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
            let kill = u32::try_from(libc::SIGKILL).unwrap();
            answered_where(libc::SYS_pidfd_send_signal, 1, kill, refusal);
            answered(&[libc::SYS_nanosleep, libc::SYS_clock_nanosleep], refusal);
            let began = Instant::now();
            let killed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| killed.kill()));
            let kill_took = began.elapsed();
            let told = killed
                .err()
                .and_then(|payload| payload.downcast_ref::<String>().cloned());
            let began = Instant::now();
            let outcome = finished.finish(began + DEADLINE);
            let ended = format!("{outcome:?}");
            let ended = ended.lines().next().unwrap_or_default().to_owned();
            (told, kill_took, ended, began.elapsed(), signals_sent())
        });
        let (told, kill_took, ended, finish_took, signals) = cleanups
            .join()
            .expect("a cleanup behind a refused sleep panics outside its `kill`");
        let eperm = io::Error::from_raw_os_error(libc::EPERM);
        assert_eq!(told, Some(format!("kill child {}: {eperm}", pids[0])));
        assert!(kill_took < GRACE, "{kill_took:?}");
        assert_eq!(ended, "left unreaped behind its kill");
        assert!(finish_took < DRAINS + GRACE, "{finish_took:?}");
        assert_eq!(
            signals, 3,
            "the kill, its unwind and the finish each attempt one `SIGKILL`"
        );
        assert_eq!(sent, signals_sent(), "premise: each thread counts its own");
        for pid in pids {
            assert!(
                state_of(pid).is_some_and(|state| state != 'Z'),
                "child {pid} ended ahead of its release"
            );
        }
        assert_eq!(unreaped(), 2);
        drop((release, held_past));
        for pid in pids {
            exits(pid);
        }
        reap_unreaped(None);
        assert_eq!(
            (unreaped(), pids.map(state_of)),
            (0, [None; 2]),
            "a later sweep keeps a child that has exited, or leaves it unreaped"
        );
    });
}

fn prompted_child() -> (ExactChild, io::PipeWriter) {
    let child = ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, OsStr::new("prompted"))])
        .unwrap_or_else(|error| panic!("a start of the prompted child fails: {error}"));
    let prompts = HELD.take().expect("the start made the child's pipe");
    (child, prompts)
}

fn kept_transcripts(outcome: &Outcome) -> [(&'static str, &[String]); 2] {
    let Outcome::Unreaped { stdout, stderr, .. } = outcome else {
        let told = format!("{outcome:?}");
        panic!("{}", told.lines().next().unwrap_or_default());
    };
    [("stdout", stdout), ("stderr", stderr)].map(|(pipe, lines)| {
        let (cut, kept) = lines
            .split_last()
            .expect("a kept child's transcript is cut");
        assert_eq!(cut, CUT, "the {pipe} transcript does not name its cut");
        (pipe, kept)
    })
}

fn reaped_behind_its_release(pid: u32, prompts: io::PipeWriter) {
    assert_eq!(unreaped(), 1, "premise: the cleanup lists its child");
    drop(prompts);
    exits(pid);
    let outcome = control("pass").finish(Instant::now() + DEADLINE);
    assert!(credited(CONTROL, &outcome), "{outcome:?}");
    assert_eq!(
        (unreaped(), state_of(pid)),
        (0, None),
        "a later start keeps child {pid}, which has exited, or leaves it unreaped"
    );
}

#[test]
fn a_child_kept_behind_a_refused_kill_returns_each_pipe_inside_its_byte_budget() {
    let id =
        "child::tests::a_child_kept_behind_a_refused_kill_returns_each_pipe_inside_its_byte_budget";
    run(id, DEADLINE, || {
        let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
        answered(&[libc::SYS_pidfd_send_signal], refusal);
        let (mut child, mut prompts) = prompted_child();
        let pid = child.id();
        prompts.write_all(&[b'e'; 128]).unwrap();
        let until = Instant::now() + REAP;
        assert_eq!(child.next_report(until), Some(entered(CONTROL)));
        for _ in 0..32 {
            assert_eq!(
                child.next_report(until),
                Some(prompted_line(b'e')),
                "premise: the child reports a line for each prompt"
            );
        }
        let began = Instant::now();
        let outcome = child.finish(began);
        let took = began.elapsed();
        assert!(!credited(CONTROL, &outcome), "a kept child is credited");
        for (pipe, kept) in kept_transcripts(&outcome) {
            let bytes: usize = kept.iter().map(|line| line.len() + 1).sum();
            let longest = kept.iter().map(String::len).max().unwrap_or_default();
            assert!(
                bytes <= KEPT_BYTES,
                "the {pipe} transcript of a kept child holds {bytes} bytes of lines"
            );
            assert!(
                bytes + longest + 1 > KEPT_BYTES,
                "premise: the child's {pipe} backlog passes the budget: {bytes} bytes of lines"
            );
            if pipe == "stderr" {
                assert_eq!(kept.len(), KEPT_BYTES / (PROMPTED + 1), "{pipe}");
                assert!(
                    kept.iter().all(|line| *line == prompted_line(b'e')),
                    "{pipe}"
                );
            }
        }
        assert!(took >= GRACE && took < GRACE + DRAINS, "{took:?}");
        reaped_behind_its_release(pid, prompts);
    });
}

#[test]
fn a_kept_childs_empty_lines_are_cut_at_the_budget() {
    let id = "child::tests::a_kept_childs_empty_lines_are_cut_at_the_budget";
    run(id, DEADLINE, || {
        let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
        answered(&[libc::SYS_pidfd_send_signal], refusal);
        let (child, mut prompts) = prompted_child();
        let pid = child.id();
        prompts.write_all(&[b'\n'; 70_000]).unwrap();
        let outcome = child.finish(Instant::now());
        for (pipe, kept) in kept_transcripts(&outcome) {
            let rendered: usize = kept.iter().map(|line| line.len() + 1).sum();
            assert!(
                rendered <= KEPT_BYTES,
                "the {pipe} transcript of a kept child renders {rendered} bytes ahead of its cut"
            );
            if pipe == "stderr" {
                assert!(
                    kept.iter().all(String::is_empty),
                    "premise: {pipe} holds empty lines"
                );
                assert_eq!(
                    kept.len(),
                    KEPT_BYTES,
                    "premise: the backlog passes the budget"
                );
            }
        }
        reaped_behind_its_release(pid, prompts);
    });
}

#[test]
fn a_kept_childs_drains_end_at_their_deadline_below_the_byte_budget() {
    let id = "child::tests::a_kept_childs_drains_end_at_their_deadline_below_the_byte_budget";
    run(id, DEADLINE, || {
        let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
        answered(&[libc::SYS_pidfd_send_signal], refusal);
        let (child, mut prompts) = prompted_child();
        let pid = child.id();
        prompts.write_all(b"eeee").unwrap();
        let began = Instant::now();
        let late = std::thread::spawn(move || {
            let inside = Duration::from_secs(2);
            for behind in [GRACE + inside, GRACE + DRAINS / 2 + inside] {
                std::thread::sleep((began + behind).saturating_duration_since(Instant::now()));
                prompts.write_all(b"l").unwrap();
            }
            prompts
        });
        let outcome = child.finish(began);
        let took = began.elapsed();
        let prompts = late.join().unwrap();
        assert!(!credited(CONTROL, &outcome), "a kept child is credited");
        for (pipe, kept) in kept_transcripts(&outcome) {
            let count = |prompt| {
                let line = prompted_line(prompt);
                kept.iter().filter(|kept| kept.ends_with(&line)).count()
            };
            assert_eq!(
                (count(b'e'), count(b'l')),
                (4, 0),
                "the {pipe} transcript loses a line written ahead of the refusal, or holds one \
                 written behind it"
            );
            let bytes: usize = kept.iter().map(String::len).sum();
            assert!(
                bytes < KEPT_BYTES,
                "premise: {pipe} stays below the budget: {bytes}"
            );
        }
        assert!(
            took >= GRACE + DRAINS && took < GRACE + DRAINS + Duration::from_secs(5),
            "{took:?}"
        );
        reaped_behind_its_release(pid, prompts);
    });
}

#[test]
fn a_child_that_is_not_kept_keeps_its_whole_transcript_past_the_budget() {
    let (child, mut prompts) = prompted_child();
    let asked: Vec<u8> = (b'a'..=b'z').cycle().take(128).collect();
    prompts.write_all(&asked).unwrap();
    drop(prompts);
    let outcome = child.finish(Instant::now() + DEADLINE);
    let Outcome::Completed { reports } = outcome else {
        let told = format!("{outcome:?}");
        panic!("{}", told.lines().next().unwrap_or_default());
    };
    let mut expected = vec![entered(CONTROL)];
    expected.extend(asked.iter().map(|prompt| prompted_line(*prompt)));
    expected.extend(["detached 0".to_owned(), "passing".to_owned()]);
    let bytes: usize = reports.iter().map(String::len).sum();
    assert!(
        bytes > KEPT_BYTES,
        "premise: the reports pass the budget: {bytes}"
    );
    assert_eq!(reports.len(), expected.len());
    let differs = reports
        .iter()
        .zip(&expected)
        .position(|(told, asked)| told != asked);
    assert_eq!(
        differs, None,
        "a completed child's report differs at this position"
    );

    let (mut child, mut prompts) = prompted_child();
    prompts.write_all(&[b'e'; 129]).unwrap();
    let until = Instant::now() + REAP;
    assert_eq!(child.next_report(until), Some(entered(CONTROL)));
    for _ in 0..129 {
        assert_eq!(
            child.next_report(until),
            Some(prompted_line(b'e')),
            "premise: the child reports a line for each prompt"
        );
    }
    let outcome = child.finish(Instant::now());
    drop(prompts);
    let Outcome::Stalled {
        reports,
        stdout,
        stderr,
    } = outcome
    else {
        let told = format!("{outcome:?}");
        panic!("{}", told.lines().next().unwrap_or_default());
    };
    assert_eq!(reports.len(), 130, "a stalled child's reports are cut");
    for (pipe, lines) in [("stdout", &stdout), ("stderr", &stderr)] {
        let line = prompted_line(b'e');
        let whole = lines.iter().filter(|told| told.ends_with(&line)).count();
        assert!(
            whole >= 128 && lines.last().map(String::as_str) != Some(CUT),
            "the {pipe} transcript of a stalled child holds {whole} of its lines, or is cut"
        );
    }
}

/// The kernel automatically reaps a child on exit when its parent ignores
/// `SIGCHLD`. A kept child reaped that way leaves the list at a later
/// start, whose wait through the child's process descriptor fails with
/// `ECHILD`.
#[test]
fn a_kept_child_the_kernel_released_leaves_the_list_at_a_later_start() {
    let id = "child::tests::a_kept_child_the_kernel_released_leaves_the_list_at_a_later_start";
    run(id, DEADLINE, || {
        let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
        answered(&[libc::SYS_pidfd_send_signal], refusal);
        let child = ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, OsStr::new("release"))])
            .unwrap_or_else(|error| panic!("a start fails where signals are refused: {error}"));
        let release = HELD.take().expect("the start made the child's pipe");
        let pid = child.id();
        drop(child);
        assert_eq!(unreaped(), 1, "premise: the cleanup lists its child");
        assert!(
            state_of(pid).is_some_and(|state| state != 'Z'),
            "the child ended ahead of its release"
        );

        // SAFETY: `signal` takes the signal and the disposition by value.
        // The disposition holds for this process, which runs only this
        // case. The case waits for a child only under the default
        // disposition, which it restores below.
        let earlier = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
        assert_eq!(
            earlier,
            libc::SIG_DFL,
            "premise: the case ignores `SIGCHLD`: {}",
            io::Error::last_os_error()
        );
        drop(release);
        let until = Instant::now() + REAP;
        while state_of(pid).is_some() {
            assert!(
                Instant::now() < until,
                "premise: the kernel releases child {pid} inside {REAP:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        // SAFETY: `signal` takes the signal and the disposition by value.
        let ignored = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_DFL) };
        assert_eq!(
            ignored,
            libc::SIG_IGN,
            "premise: the case restores the default disposition: {}",
            io::Error::last_os_error()
        );
        assert_eq!(unreaped(), 1, "premise: no start ran since the release");

        let outcome = control("pass").finish(Instant::now() + DEADLINE);
        assert!(credited(CONTROL, &outcome), "{outcome:?}");
        assert_eq!(
            unreaped(),
            0,
            "a later start keeps child {pid}, which the kernel released"
        );

        let child = ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, OsStr::new("release"))])
            .unwrap_or_else(|error| panic!("a start fails where signals are refused: {error}"));
        let release = HELD.take().expect("the start made the child's pipe");
        let pid = child.id();
        drop(child);
        assert_eq!(unreaped(), 1, "premise: the cleanup lists its child");
        drop(release);
        exits(pid);
        answered(&[libc::SYS_wait4], refusal);
        answered_unless(libc::SYS_waitid, 0, libc::P_PIDFD, refusal);
        let mut status = 0;
        let numbered = libc::pid_t::try_from(pid).unwrap();
        // SAFETY: `status` provides writable storage for one `c_int`
        // throughout the `waitpid` call.
        let waited = unsafe { libc::waitpid(numbered, &raw mut status, libc::WNOHANG) };
        assert_eq!(
            (waited, io::Error::last_os_error().raw_os_error()),
            (-1, Some(libc::EPERM)),
            "premise: the filter refuses a wait by process ID"
        );
        let started =
            ExactChild::spawn_through(starts_nothing, CONTROL, &[(SCENARIO, OsStr::new("pass"))]);
        assert_eq!(
            started.err().map(|error| error.to_string()),
            Some("the case starts no child".to_owned())
        );
        assert_eq!(
            (unreaped(), state_of(pid)),
            (0, None),
            "a later start keeps child {pid}, which has exited, or leaves it unreaped"
        );
    });
}

#[test]
fn a_child_that_exits_ahead_of_its_handoff_is_reaped_and_not_kept() {
    let id = "child::tests::a_child_that_exits_ahead_of_its_handoff_is_reaped_and_not_kept";
    run(id, DEADLINE, || {
        let launched = Launch::of("true").spawn().expect("premise: `true` starts");
        let pid = launched.id();
        exits(pid);
        let kept = reap_unreaped(Some(launched));
        assert!(!kept, "the handoff reports a child it reaped as kept");
        assert_eq!(
            (unreaped(), state_of(pid)),
            (0, None),
            "the handoff lists child {pid}, which has exited, or leaves it unreaped"
        );
    });
}

fn starts_nothing(_: &mut Launch) -> io::Result<Launched> {
    Err(io::Error::other("the case starts no child"))
}

/// A stop of a kept child that the caller traces reaches the list's wait
/// as a `SIGCHLD` record, and the entry stays in the list.
#[test]
fn a_kept_child_stopped_under_the_callers_trace_stays_in_the_list() {
    let id = "child::tests::a_kept_child_stopped_under_the_callers_trace_stays_in_the_list";
    run(id, DEADLINE, || {
        let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
        answered(&[libc::SYS_pidfd_send_signal], refusal);
        let child = ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, OsStr::new("release"))])
            .unwrap_or_else(|error| panic!("a start fails where signals are refused: {error}"));
        let release = HELD.take().expect("the start made the child's pipe");
        let pid = child.id();
        drop(child);
        assert_eq!(unreaped(), 1, "premise: the cleanup lists its child");
        let traced = Word::from(libc::pid_t::try_from(pid).unwrap());
        let ptrace = |request| {
            // SAFETY: each request of the case takes the process ID by
            // value. `PTRACE_SEIZE` requires a zero address and takes zero
            // as an empty option mask. `PTRACE_INTERRUPT` ignores both
            // words. `PTRACE_DETACH` ignores the address and takes zero to
            // suppress signal injection.
            let done = unsafe {
                raw(
                    libc::SYS_ptrace,
                    [
                        Word::from(u16::try_from(request).unwrap()),
                        traced,
                        0,
                        0,
                        0,
                        0,
                    ],
                )
            };
            (done, io::Error::last_os_error())
        };
        let later_start = || {
            ExactChild::spawn_through(starts_nothing, CONTROL, &[(SCENARIO, OsStr::new("pass"))])
                .err()
                .map(|error| error.to_string())
        };
        let (seized, refusal) = ptrace(libc::PTRACE_SEIZE);
        if seized != 0 && refusal.raw_os_error() == Some(libc::EPERM) {
            eprintln!("not run: this host refuses the trace of a child: {refusal}");
            return;
        }
        assert_eq!(seized, 0, "premise: the case traces child {pid}: {refusal}");
        let (interrupted, refusal) = ptrace(libc::PTRACE_INTERRUPT);
        assert_eq!(
            interrupted, 0,
            "premise: the case stops child {pid}: {refusal}"
        );
        let until = Instant::now() + REAP;
        while state_of(pid) != Some('t') {
            assert!(
                Instant::now() < until,
                "premise: child {pid} stops under the trace inside {REAP:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(later_start().as_deref(), Some("the case starts no child"));
        assert_eq!(
            unreaped(),
            1,
            "a later start takes out child {pid}, which a trace stopped"
        );

        let (detached, refusal) = ptrace(libc::PTRACE_DETACH);
        assert_eq!(
            detached, 0,
            "premise: the case ends its trace of child {pid}: {refusal}"
        );
        drop(release);
        exits(pid);
        assert_eq!(later_start().as_deref(), Some("the case starts no child"));
        assert_eq!(
            (unreaped(), state_of(pid)),
            (0, None),
            "a later start keeps child {pid}, which has exited, or leaves it unreaped"
        );
    });
}

/// The kernel automatically reaps a child on exit when its parent ignores
/// `SIGCHLD`. If the kernel refuses the supervisor's `SIGKILL` and reaps
/// the child inside [`GRACE`], `finish` returns `Outcome::Stalled` and the
/// list of kept children stays empty.
#[test]
fn a_child_the_kernel_reaps_inside_the_grace_ends_the_cleanup() {
    let id = "child::tests::a_child_the_kernel_reaps_inside_the_grace_ends_the_cleanup";
    run(id, DEADLINE, || {
        let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
        answered(&[libc::SYS_pidfd_send_signal], refusal);
        // SAFETY: `signal` takes the signal and the disposition by value.
        // The disposition holds for this process, which runs only this
        // case.
        let earlier = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
        assert_eq!(
            earlier,
            libc::SIG_DFL,
            "premise: the case ignores `SIGCHLD`: {}",
            io::Error::last_os_error()
        );
        let child = ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, OsStr::new("release"))])
            .unwrap_or_else(|error| panic!("a start fails where signals are refused: {error}"));
        let release = HELD.take().expect("the start made the child's pipe");
        let pid = child.id();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            drop(release);
        });
        let began = Instant::now();
        let outcome = child.finish(began);
        let took = began.elapsed();
        releaser.join().unwrap();
        let told = format!("{outcome:?}");
        assert!(
            matches!(outcome, Outcome::Stalled { .. }),
            "a child that ended inside the grace reads as: {}",
            told.lines().next().unwrap_or_default()
        );
        assert!(took < GRACE, "{took:?}");
        assert_eq!(
            (unreaped(), state_of(pid)),
            (0, None),
            "the cleanup lists child {pid}, which the kernel reaped"
        );
    });
}

#[test]
fn only_an_exit_record_takes_a_kept_child_out_of_the_list() {
    let written = |signal, code| Written {
        signal,
        code,
        status: 7,
    };
    let ended = |signal, code| written(signal, code).exit().is_some();
    for code in [libc::CLD_EXITED, libc::CLD_KILLED, libc::CLD_DUMPED] {
        assert!(
            ended(libc::SIGCHLD, code),
            "a `SIGCHLD` record with the exit code {code} keeps a kept child"
        );
        assert!(!ended(0, code), "signal 0 with the code {code}");
        assert!(
            !ended(UNWRITTEN, code),
            "an unwritten signal number with the code {code}"
        );
    }
    for code in [libc::CLD_TRAPPED, libc::CLD_STOPPED, libc::CLD_CONTINUED, 0] {
        assert!(
            !ended(libc::SIGCHLD, code),
            "a `SIGCHLD` record with the code {code} takes a kept child out"
        );
    }
}

/// The kernel writes a `SIGCHLD` record's status at byte offset `0x18` of
/// `siginfo_t` on 64-bit ABIs and at `0x14` on 32-bit ABIs, x32 included.
const KERNELS_STATUS: usize = if cfg!(target_pointer_width = "64") {
    0x18
} else {
    0x14
};

const _: () = {
    // SAFETY: `siginfo_t` holds integers and pointers alone, so all-zero
    // bytes are a value of it.
    let mut state: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let word = (&raw mut state).cast::<u8>();
    // SAFETY: each Linux ABI's `siginfo_t` spans 128 bytes or more, and
    // `KERNELS_STATUS` is a multiple of `c_int`'s alignment.
    unsafe { word.add(KERNELS_STATUS).cast::<libc::c_int>().write(7) };
    // SAFETY: zeroing `state` initializes every byte of the status word
    // that `status` reads.
    let read = unsafe { status(&state) };
    assert!(
        read == 7,
        "the status is read from another word than the kernel writes"
    );
};

#[test]
fn a_wait_and_a_poll_give_a_childs_exit_code_and_signal() {
    for (script, code, signal) in [
        ("exit 7", Some(7), None),
        ("kill -KILL $$", None, Some(libc::SIGKILL)),
    ] {
        let mut launch = Launch::of("sh");
        launch.args(["-c", script]);
        let mut waited = launch.spawn().expect("premise: `sh` starts");
        let status = waited.wait().expect("premise: the case waits for `sh`");
        assert_eq!((status.code(), status.signal()), (code, signal), "{script}");
        let mut polled = launch.spawn().expect("premise: `sh` starts");
        exits(polled.id());
        let status = polled.try_wait().expect("premise: the case polls `sh`");
        let status = status.expect("an ended child polls as ended");
        assert_eq!((status.code(), status.signal()), (code, signal), "{script}");
    }
}

#[test]
fn an_exit_record_gives_the_status_a_wait_by_process_id_gives() {
    let status = |code, status| {
        let written = Written {
            signal: libc::SIGCHLD,
            code,
            status,
        };
        written.exit().expect("an exit record gives a status")
    };
    let exited = status(libc::CLD_EXITED, 7);
    assert_eq!((exited.code(), exited.signal()), (Some(7), None));
    assert!(status(libc::CLD_EXITED, 0).success());
    let killed = status(libc::CLD_KILLED, libc::SIGKILL);
    assert_eq!(
        (killed.code(), killed.signal(), killed.core_dumped()),
        (None, Some(libc::SIGKILL), false)
    );
    let dumped = status(libc::CLD_DUMPED, libc::SIGSEGV);
    assert_eq!(
        (dumped.code(), dumped.signal(), dumped.core_dumped()),
        (None, Some(libc::SIGSEGV), true)
    );
}

#[test]
fn a_descriptor_signals_and_waits_for_its_child_until_the_kernel_releases_it() {
    let child = control("stall");
    let kept = descriptor(&child).try_clone().unwrap();
    send(kept.as_fd(), 0).unwrap();
    waits(kept.as_raw_fd()).unwrap();
    let own = opens(libc::pid_t::try_from(std::process::id()).unwrap());
    let own = RawFd::try_from(own).unwrap();
    assert!(
        own > 0,
        "premise: this process opens a process descriptor for itself: {}",
        io::Error::last_os_error()
    );
    // SAFETY: `own` is the new descriptor that the `pidfd_open` above
    // returned, and this value alone owns it.
    let own = unsafe { OwnedFd::from_raw_fd(own) };
    send(own.as_fd(), 0).unwrap();
    let no_child = waits(own.as_raw_fd()).unwrap_err();
    assert_eq!(no_child.raw_os_error(), Some(libc::ECHILD), "{no_child}");
    let outcome = child.kill();
    assert!(
        matches!(
            outcome,
            Outcome::Crashed {
                signal: libc::SIGKILL,
                ..
            }
        ),
        "{outcome:?}"
    );
    let released = send(kept.as_fd(), 0).unwrap_err();
    assert_eq!(released.raw_os_error(), Some(libc::ESRCH), "{released}");
    let reaped = waits(kept.as_raw_fd()).unwrap_err();
    assert_eq!(reaped.raw_os_error(), Some(libc::ECHILD), "{reaped}");
}

thread_local! {
    static HELD: RefCell<Option<io::PipeWriter>> = const { RefCell::new(None) };
}

fn held(launch: &mut Launch) -> io::Result<Launched> {
    let (read, write) = io::pipe()?;
    HELD.set(Some(write));
    launch.stdin(read).spawn()
}

/// Starts the launch's child and returns once every thread of it has
/// ended, so the supervisor's first wait reaps it.
fn exited(launch: &mut Launch) -> io::Result<Launched> {
    let launched = launch.spawn()?;
    exits(launched.id());
    Ok(launched)
}

/// A term request goes through the child's process descriptor: a running
/// child ends by `SIGTERM`. A supervisor whose first wait reaped its child
/// makes no call, although the child's report still waits in its pipe:
/// behind a filter that answers every signal through a descriptor with
/// `EPERM`, its request reads `ESRCH`.
#[test]
fn a_term_request_ends_a_running_child_and_a_settled_supervisor_sends_none() {
    let id =
        "child::tests::a_term_request_ends_a_running_child_and_a_settled_supervisor_sends_none";
    run(id, DEADLINE, || {
        let until = Instant::now() + DEADLINE;
        let mut running = control("stall");
        while running
            .next_report(until)
            .is_some_and(|line| line != "stalling")
        {}
        running
            .terminate()
            .expect("a term request to a running child");
        let outcome = running.finish(until);
        let ended = matches!(
            outcome,
            Outcome::Crashed {
                signal: libc::SIGTERM,
                ..
            }
        );
        assert!(ended, "{outcome:?}");

        let mut reaped =
            ExactChild::spawn_through(exited, CONTROL, &[(SCENARIO, OsStr::new("pass"))])
                .expect("premise: the control child starts");
        let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
        answered(&[libc::SYS_pidfd_send_signal], refusal);
        let told = std::iter::from_fn(|| reaped.next_report(until)).any(|line| line == "passing");
        assert!(told, "premise: the reaped child's report waits in its pipe");
        let refused = reaped.terminate().map_err(|error| error.raw_os_error());
        assert_eq!(
            refused,
            Err(Some(libc::ESRCH)),
            "a settled supervisor made the call"
        );
    });
}

#[test]
fn a_wait_through_a_descriptor_leaves_the_exit_status() {
    let child =
        ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, OsStr::new("release"))]).unwrap();
    drop(HELD.take());
    let fd = descriptor(&child).as_raw_fd();
    exits(child.id());
    waits(fd).unwrap();
    waits(fd).unwrap();
    let outcome = child.finish(Instant::now() + DEADLINE);
    assert!(credited(CONTROL, &outcome), "{outcome:?}");
}

#[test]
fn a_start_opens_no_process_by_number_and_no_record_of_the_process_file_system() {
    let id =
        "child::tests::a_start_opens_no_process_by_number_and_no_record_of_the_process_file_system";
    run(id, DEADLINE, || {
        let absent = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::ENOSYS).unwrap();
        answered(&[libc::SYS_openat2, libc::SYS_fstatfs], absent);
        let path = u32::try_from(libc::O_PATH).unwrap();
        let held = (libc::BPF_JSET, path);
        compared(libc::SYS_openat, 2, held, absent, libc::SECCOMP_RET_ALLOW);
        answered(&[libc::SYS_pidfd_open], libc::SECCOMP_RET_KILL_PROCESS);
        let root = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
            .open("/proc");
        assert_eq!(
            root.err().and_then(|error| error.raw_os_error()),
            Some(libc::ENOSYS),
            "premise: the filter refuses an open of `/proc` as a path"
        );
        let before = open_descriptors();
        let outcome = control("pass").finish(Instant::now() + DEADLINE);
        assert!(credited(CONTROL, &outcome), "{outcome:?}");
        assert_eq!(open_descriptors(), before);
    });
}

/// The filter ends the process at each open of a file by name. The child
/// of a start, which inherits the filter, ends at its loader's first open,
/// and the start behind the filter returns, waits for and classifies that
/// child, so it opens no file by name.
#[test]
fn a_start_opens_no_file_by_name() {
    let id = "child::tests::a_start_opens_no_file_by_name";
    run(id, DEADLINE, || {
        #[cfg(target_arch = "x86_64")]
        let opens = [libc::SYS_openat, libc::SYS_openat2, libc::SYS_open];
        #[cfg(not(target_arch = "x86_64"))]
        let opens = [libc::SYS_openat, libc::SYS_openat2];
        answered(&opens, libc::SECCOMP_RET_KILL_PROCESS);
        let outcome = control("pass").finish(Instant::now() + DEADLINE);
        assert!(
            matches!(
                outcome,
                Outcome::Crashed {
                    signal: libc::SIGSYS,
                    ..
                }
            ),
            "premise: the filter ends the child at its loader's first open: {outcome:?}"
        );
    });
}

fn listened(call: libc::c_long) -> OwnedFd {
    let mut filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0),
        libc::sock_filter {
            jf: 1,
            ..statement(
                libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
                u32::try_from(call).unwrap(),
            )
        },
        statement(libc::BPF_RET, libc::SECCOMP_RET_USER_NOTIF),
        statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW),
    ];
    listener(&mut filter)
}

fn filters() -> usize {
    let status = fs::read_to_string("/proc/thread-self/status")
        .expect("premise: `/proc` shows the thread's status");
    let counted = status
        .lines()
        .find_map(|line| line.strip_prefix("Seccomp_filters:"));
    counted
        .and_then(|counted| counted.trim().parse().ok())
        .unwrap_or_else(|| panic!("premise: the thread's status counts its filters: {status}"))
}

/// The test matches this prefix to tell a failed listener check from other
/// panics.
const NO_LISTENER: &str = "premise: the installation adds one filter and returns its listener";

/// `listener` installs `filter` with a user-notification listener and owns
/// the number the installation returns only when the thread holds one more
/// filter and the number names a seccomp listener. Otherwise it panics and
/// leaves the descriptor at that number to its present owner.
fn listener(filter: &mut [libc::sock_filter]) -> OwnedFd {
    let before = filters();
    let flags =
        libc::SECCOMP_FILTER_FLAG_NEW_LISTENER | libc::SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV;
    let listener = installed(filter, flags);
    let added = filters();
    let listener = RawFd::try_from(listener).unwrap();
    let names = fs::read_link(format!("/proc/thread-self/fd/{listener}"));
    let listens = names
        .as_ref()
        .is_ok_and(|names| names.as_os_str() == "anon_inode:seccomp notify");
    assert!(
        before.checked_add(1) == Some(added) && listens,
        "{NO_LISTENER}: {before} filters before, {added} after, and {listener} names {names:?}"
    );
    // SAFETY: `listener` names a seccomp listener, which the `seccomp`
    // call above created with the one filter it added, and this value
    // alone owns it.
    unsafe { OwnedFd::from_raw_fd(listener) }
}

/// An earlier filter answers the installation of a listener with 0, where
/// descriptor 0 holds a pipe. `listener` panics and leaves the pipe open.
#[test]
fn a_listener_that_no_installation_returned_stays_unowned() {
    let id = "child::tests::a_listener_that_no_installation_returned_stays_unowned";
    run(id, DEADLINE, || {
        let _held = held_at_zero(b"held");
        answered(&[libc::SYS_seccomp], libc::SECCOMP_RET_ERRNO);
        let adopted =
            std::panic::catch_unwind(|| listened(libc::SYS_getppid).as_raw_fd()).map_err(|told| {
                told.downcast_ref::<String>()
                    .is_some_and(|told| told.starts_with(NO_LISTENER))
            });
        assert_eq!(
            adopted,
            Err(true),
            "the fixture owns a listener it was not given"
        );
        assert_eq!(
            read_through_zero().map_err(|error| error.raw_os_error()),
            Ok(b"held".to_vec())
        );
    });
}

#[test]
fn a_child_that_executes_nothing_inside_the_bound_is_killed_and_reaped() {
    let id = "child::tests::a_child_that_executes_nothing_inside_the_bound_is_killed_and_reaped";
    run(id, DEADLINE, || {
        let listener = listened(libc::SYS_execve);
        let before = (open_descriptors(), signals_sent());
        let bound = Duration::from_millis(300);
        let began = Instant::now();
        let held = Launch::of("/bin/sh").spawn_within(bound);
        let took = began.elapsed();
        let Err(error) = held else {
            panic!("a launch returns a child whose `execve` the listener holds");
        };
        assert_eq!(
            (error.kind(), error.to_string()),
            (
                io::ErrorKind::TimedOut,
                format!("the child executed no program inside {bound:?}")
            )
        );
        let slack = Duration::from_secs(2);
        assert!(took >= bound && took < bound + slack, "{took:?}");
        assert_eq!(
            (open_descriptors(), signals_sent()),
            (before.0, before.1 + 1)
        );
        assert!(childless(), "the launch left the child it killed unreaped");
        drop(listener);
    });
}

#[test]
fn a_launch_keeps_the_child_whose_kill_at_the_bound_is_refused() {
    stands_behind_a_kill(
        "child::tests::a_launch_keeps_the_child_whose_kill_at_the_bound_is_refused",
        failure(libc::EPERM),
        "`EPERM`",
        Duration::ZERO,
    );
}

static MARKED: AtomicI32 = AtomicI32::new(-1);

extern "C" fn marks(_: libc::c_int) {
    let mark = b"m";
    // SAFETY: `write` reads one byte of `mark`, which lives through the
    // call.
    unsafe { libc::write(MARKED.load(Ordering::SeqCst), mark.as_ptr().cast(), 1) };
}

fn marked(marks: &io::PipeReader) -> io::Result<Vec<u8>> {
    let mut read = [0_u8; 8];
    // SAFETY: `read` provides writable storage for 8 bytes throughout the
    // `read` call.
    let got = unsafe { libc::read(marks.as_raw_fd(), read.as_mut_ptr().cast(), read.len()) };
    let got = usize::try_from(got).map_err(|_| io::Error::last_os_error())?;
    Ok(read[..got].to_vec())
}

#[test]
fn a_launchs_child_runs_no_handler_of_its_parent_ahead_of_its_program() {
    let id = "child::tests::a_launchs_child_runs_no_handler_of_its_parent_ahead_of_its_program";
    run(id, DEADLINE, || {
        let (marks_read, marks_write) = io::pipe().expect("premise: the case makes a pipe");
        // SAFETY: `fcntl` takes its arguments by value.
        let nonblocking =
            unsafe { libc::fcntl(marks_read.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
        assert_eq!(nonblocking, 0, "premise: the case reads its marks at once");
        MARKED.store(marks_write.as_raw_fd(), Ordering::SeqCst);
        // SAFETY: all-zero bytes are a value of `sigaction`, with an empty
        // mask and no flags.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = marks as extern "C" fn(libc::c_int) as libc::sighandler_t;
        // SAFETY: `sigaction` reads `action`, which lives through the call.
        // The handler calls one `write`.
        let handled =
            unsafe { libc::sigaction(libc::SIGUSR1, &raw const action, std::ptr::null_mut()) };
        assert_eq!(handled, 0, "premise: the case installs a handler");
        // SAFETY: `raise` takes the signal by value.
        assert_eq!(unsafe { libc::raise(libc::SIGUSR1) }, 0);
        assert_eq!(
            marked(&marks_read).map_err(|error| error.kind()),
            Ok(b"m".to_vec()),
            "premise: the handler marks the pipe"
        );

        let signaller = answering(
            id,
            listened(libc::SYS_execve),
            libc::SYS_execve,
            1,
            |notice| {
                let child = libc::pid_t::try_from(notice.pid).map_err(|error| error.to_string())?;
                // SAFETY: `kill` takes the process ID and the signal by value.
                if unsafe { libc::kill(child, libc::SIGUSR1) } != 0 {
                    return Err(format!(
                        "the signal is refused: {}",
                        io::Error::last_os_error()
                    ));
                }
                std::thread::sleep(Duration::from_millis(300));
                Ok(Some(failure(libc::ENOENT)))
            },
        );
        let launched = Launch::of("/bin/sh").spawn();
        let answered = signaller.join().unwrap();
        let ended = launched
            .map(|mut child| child.wait().map(|status| status.signal()))
            .map_err(|error| error.kind());
        assert_eq!(
            marked(&marks_read).map_err(|error| error.kind()),
            Err(io::ErrorKind::WouldBlock),
            "the child ran its parent's handler"
        );
        assert_eq!(
            ended.map(|waited| waited.map_err(|error| error.kind())),
            Ok(Ok(Some(libc::SIGUSR1))),
            "{answered:?}"
        );
    });
}

fn blocked_signals() -> Vec<libc::c_int> {
    // SAFETY: all-zero bytes are a value of `sigset_t`.
    let mut current: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: `pthread_sigmask` takes a null new set and writes `current`,
    // storage for one `sigset_t`.
    let read =
        unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, std::ptr::null(), &raw mut current) };
    assert_eq!(read, 0, "premise: the case reads its mask");
    (1..=libc::SIGRTMAX())
        // SAFETY: `sigismember` reads `current`, which the call above
        // wrote.
        .filter(|signal| unsafe { libc::sigismember(&raw const current, *signal) } == 1)
        .collect()
}

#[test]
fn a_launchs_program_starts_with_its_launchers_mask_and_the_launcher_keeps_it() {
    let id =
        "child::tests::a_launchs_program_starts_with_its_launchers_mask_and_the_launcher_keeps_it";
    run(id, DEADLINE, || {
        assert_eq!(
            blocked_signals(),
            [],
            "the case's process starts with its launcher's empty mask"
        );
        // SAFETY: all-zero bytes are a value of `sigset_t`.
        let mut usr2: libc::sigset_t = unsafe { std::mem::zeroed() };
        // SAFETY: each call writes or reads `usr2`, which lives through it.
        unsafe {
            libc::sigemptyset(&raw mut usr2);
            libc::sigaddset(&raw mut usr2, libc::SIGUSR2);
            libc::pthread_sigmask(libc::SIG_BLOCK, &raw const usr2, std::ptr::null_mut());
        }
        let before = blocked_signals();
        assert_eq!(
            before,
            [libc::SIGUSR2],
            "premise: the case blocks `SIGUSR2`"
        );
        let mut launch = Launch::of("sh");
        launch.args(["-c", "grep -E '^Sig(Blk|Ign):' /proc/self/status"]);
        let usr2 = 1_u64 << (libc::SIGUSR2 - 1);
        // The program keeps each signal the case's process ignores but
        // `SIGPIPE`, and ignores glibc's two reserved signals, 32 and 33,
        // as glibc's spawn makes its child do.
        let status = fs::read_to_string("/proc/thread-self/status")
            .expect("premise: `/proc` shows the thread's status");
        let own = status
            .lines()
            .find_map(|line| line.strip_prefix("SigIgn:\t"))
            .and_then(|set| u64::from_str_radix(set, 16).ok())
            .expect("premise: the status names the ignored signals");
        let ignored = (own & !(1_u64 << (libc::SIGPIPE - 1))) | (0b11_u64 << 31);
        assert_eq!(
            output_of(&mut launch),
            format!("SigBlk:\t{usr2:016x}\nSigIgn:\t{ignored:016x}\n")
        );
        assert_eq!(blocked_signals(), before);
    });
}

#[test]
fn a_child_whose_pipe_signal_keeps_its_action_executes_nothing() {
    let id = "child::tests::a_child_whose_pipe_signal_keeps_its_action_executes_nothing";
    run(id, DEADLINE, || {
        let refused = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
        let pipe = u32::try_from(libc::SIGPIPE).unwrap();
        answered_where(libc::SYS_rt_sigaction, 0, pipe, refused);
        assert_eq!(refusal(&mut Launch::of("true")), os(libc::EPERM));
        assert!(childless(), "a launch left the child whose setup failed");
    });
}

fn refusal(launch: &mut Launch) -> (io::ErrorKind, Option<i32>) {
    let Err(error) = launch.spawn() else {
        panic!("the launch returns a child");
    };
    (error.kind(), error.raw_os_error())
}

#[test]
fn a_program_that_cannot_execute_fails_its_launch_and_leaves_no_child() {
    let id = "child::tests::a_program_that_cannot_execute_fails_its_launch_and_leaves_no_child";
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent());
        let os = |errno: i32| {
            let error = io::Error::from_raw_os_error(errno);
            (error.kind(), Some(errno))
        };
        let mut unsearched = Launch::of("sh");
        unsearched.env("PATH", "/kept-threads/no/such/directory:");
        let mut overlong = Launch::of("sh");
        overlong.env("PATH", "/d".repeat(2100));
        let mut denied = Launch::of("passwd");
        denied.env("PATH", "/etc:/kept-threads/no/such/directory");
        for (launch, told) in [
            (Launch::of("/kept-threads/no/such/program"), libc::ENOENT),
            (Launch::of("kept-threads-no-such-program"), libc::ENOENT),
            (Launch::of("/"), libc::EACCES),
            (unsearched, libc::ENOENT),
            (denied, libc::EACCES),
            (overlong, libc::ENAMETOOLONG),
        ] {
            let mut launch = launch;
            assert_eq!(refusal(&mut launch), os(told));
            assert!(childless(), "a launch left the child whose setup failed");
            assert_eq!((open_descriptors(), signals_sent()), before);
        }
    });
}

#[test]
fn a_launchs_search_passes_a_candidate_on_a_device_error() {
    let id = "child::tests::a_launchs_search_passes_a_candidate_on_a_device_error";
    run(id, DEADLINE, || {
        let mut answers = [failure(libc::ENODEV), continued()].into_iter();
        let searcher = answering(
            id,
            listened(libc::SYS_execve),
            libc::SYS_execve,
            2,
            move |_| Ok(answers.next()),
        );
        let mut launch = Launch::of("true");
        launch.env("PATH", "/kept-threads/no/such/directory:/usr/bin:/bin");
        let launched = launch.spawn().map_err(|error| error.raw_os_error());
        assert_eq!(searcher.join().unwrap(), Ok(()));
        let mut launched =
            launched.unwrap_or_else(|errno| panic!("the search stops at errno {errno:?}"));
        let status = launched.wait().expect("premise: the case waits for `true`");
        assert!(status.success(), "{status}");
    });
}

/// The filter ends the process at a launch's `clone3`, so a row that
/// reached its creation would end the case.
#[test]
fn a_launch_refuses_words_the_kernel_cannot_take_and_creates_nothing() {
    let id = "child::tests::a_launch_refuses_words_the_kernel_cannot_take_and_creates_nothing";
    run(id, DEADLINE, refuses_words_the_kernel_cannot_take);
}

fn refuses_words_the_kernel_cannot_take() {
    let block = u32::try_from(CREATION_BLOCK).unwrap();
    answered_where(libc::SYS_clone3, 1, block, libc::SECCOMP_RET_KILL_PROCESS);
    let invalid = (io::ErrorKind::InvalidInput, None);
    let mut named = Launch::of("true");
    named.env("A=B", "value");
    let mut unnamed = Launch::of("true");
    unnamed.env("", "value");
    let mut valued = Launch::of("true");
    valued.env("KEY", "a\0b");
    let mut argued = Launch::of("true");
    argued.args(["a\0b"]);
    for launch in [
        Launch::of(""),
        Launch::of("a\0b"),
        named,
        unnamed,
        valued,
        argued,
    ] {
        let mut launch = launch;
        assert_eq!(refusal(&mut launch), invalid);
    }
}

fn os(errno: i32) -> (io::ErrorKind, Option<i32>) {
    (io::Error::from_raw_os_error(errno).kind(), Some(errno))
}

const CREATION_BLOCK: usize = size_of::<[u64; 8]>();

#[test]
fn a_launch_refuses_a_searched_name_longer_than_a_file_name_before_its_creation() {
    let id = "child::tests::a_launch_refuses_a_searched_name_longer_than_a_file_name_before_its_creation";
    run(id, DEADLINE, || {
        let block = u32::try_from(CREATION_BLOCK).unwrap();
        let refused = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
        answered_where(libc::SYS_clone3, 1, block, refused);
        let longest = usize::try_from(libc::NAME_MAX).unwrap();
        let mut named = Launch::of("k".repeat(longest));
        assert_eq!(
            refusal(&mut named),
            os(libc::EPERM),
            "premise: a launch reaches its creation"
        );
        let mut longer = Launch::of("k".repeat(longest + 1));
        assert_eq!(refusal(&mut longer), os(libc::ENAMETOOLONG));
    });
}

fn output_of(launch: &mut Launch) -> String {
    let mut launched = launch
        .spawn()
        .expect("premise: the launch's program starts");
    let (stdout, _stderr) = launched.pipes();
    let mut text = String::new();
    stdout
        .expect("a launched child holds its output pipe")
        .read_to_string(&mut text)
        .expect("premise: the case reads the child's output");
    let status = launched
        .wait()
        .expect("premise: the case waits for the child");
    assert!(status.success(), "{status}: {text}");
    text
}

#[test]
fn a_launch_runs_a_searched_program_with_its_variables_and_input() {
    let script = "printf '%s\\n' \"$KEPT_THREADS_CASE\"; cat; echo end";
    let mut launch = Launch::of("sh");
    launch.args(["-c", script]);
    launch
        .env("KEPT_THREADS_CASE", "first")
        .env("KEPT_THREADS_CASE", "second");
    assert_eq!(output_of(&mut launch), "second\nend\n");
    let (read, mut write) = io::pipe().expect("premise: the case makes a pipe");
    write.write_all(b"given\n").unwrap();
    drop(write);
    launch.stdin(read);
    assert_eq!(output_of(&mut launch), "second\ngiven\nend\n");
    assert_eq!(output_of(&mut launch), "second\nend\n");
}

/// The case's process holds the marker in its environment, which the
/// launch adds to no command, and ignores `SIGPIPE`, as the standard
/// library's runtime sets it. The launched shell prints the inherited
/// marker, and a `SIGPIPE` it sends itself ends it.
#[test]
fn a_launch_passes_the_callers_environment_and_the_pipe_signals_default() {
    let id = "child::tests::a_launch_passes_the_callers_environment_and_the_pipe_signals_default";
    run(id, DEADLINE, || {
        let mut launch = Launch::of("sh");
        launch.args(["-c", "printf '%s\\n' \"$EXACT_CHILD\"; kill -PIPE $$"]);
        let mut launched = launch.spawn().expect("premise: `sh` starts");
        let (stdout, _stderr) = launched.pipes();
        let mut text = String::new();
        stdout
            .expect("a launched child holds its output pipe")
            .read_to_string(&mut text)
            .expect("premise: the case reads the child's output");
        let status = launched.wait().expect("premise: the case waits for `sh`");
        assert_eq!(
            (text.as_str(), status.signal()),
            (format!("{id}\n").as_str(), Some(libc::SIGPIPE))
        );
    });
}

fn closed(descriptor: RawFd) -> bool {
    // SAFETY: `fcntl` with `F_GETFD` takes its arguments by value.
    let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFD) };
    flags == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::EBADF)
}

#[test]
fn a_launchs_pipes_take_no_standard_descriptors_number() {
    let id = "child::tests::a_launchs_pipes_take_no_standard_descriptors_number";
    run(id, DEADLINE, || {
        // SAFETY: `close` takes a descriptor number by value. No value of
        // the case owns descriptor 0, the child's standard input.
        let freed = unsafe { libc::close(libc::STDIN_FILENO) };
        assert_eq!(freed, 0, "premise: the case closes its standard input");
        let mut standard = Vec::new();
        let (read, write) = piped(&mut standard).expect("premise: the case makes a pipe");
        assert!(
            read.as_raw_fd() > libc::STDERR_FILENO && write.as_raw_fd() > libc::STDERR_FILENO,
            "{read:?} {write:?}"
        );
        assert!(
            !closed(libc::STDIN_FILENO),
            "the pipe's making holds 0 for its caller"
        );
        drop((read, write, standard));
        assert!(closed(libc::STDIN_FILENO), "a pipe's making left 0 open");
        let child = control("release");
        assert!(
            descriptor(&child).as_raw_fd() > libc::STDERR_FILENO && closed(libc::STDIN_FILENO),
            "a live supervisor holds 0"
        );
        let outcome = child.finish(Instant::now() + DEADLINE);
        assert!(credited(CONTROL, &outcome), "{outcome:?}");
        assert!(closed(libc::STDIN_FILENO), "a start left 0 open");

        // SAFETY: `fcntl` takes its arguments by value and returns a new
        // descriptor above 2 that duplicates descriptor 2.
        let saved = unsafe { libc::fcntl(libc::STDERR_FILENO, libc::F_DUPFD_CLOEXEC, 3) };
        assert!(
            saved > libc::STDERR_FILENO,
            "premise: the case keeps its standard error"
        );
        // SAFETY: `saved` is the new descriptor of the call above, and
        // this value alone owns it.
        let saved = unsafe { OwnedFd::from_raw_fd(saved) };
        // SAFETY: `close` takes a descriptor number by value. No value of
        // the case owns descriptor 2, which `saved` duplicates.
        let freed = unsafe { libc::close(libc::STDERR_FILENO) };
        let mut standard = Vec::new();
        let made = piped(&mut standard).map(|(read, write)| (read.as_raw_fd(), write.as_raw_fd()));
        let held = !closed(libc::STDERR_FILENO);
        drop(standard);
        let left = closed(libc::STDERR_FILENO);
        // SAFETY: `dup2` takes both descriptors by value and makes 2 a
        // duplicate of `saved`, which stays open across the call.
        let restored = unsafe { libc::dup2(saved.as_raw_fd(), libc::STDERR_FILENO) };
        assert_eq!(
            (freed, restored),
            (0, libc::STDERR_FILENO),
            "premise: the case frees and restores 2"
        );
        let made = made.expect("premise: the case makes a pipe");
        assert!(
            made.0 > libc::STDERR_FILENO && made.1 > libc::STDERR_FILENO,
            "{made:?}"
        );
        assert!(
            held && left,
            "the pipe's making held 2 {held}, then left it closed {left}"
        );
    });
}

/// A response to one reported call, or `None` for a call that gets none.
type Answer = Result<Option<libc::seccomp_notif_resp>, String>;

/// A response that ends the reported call with `val` as its result.
fn value(val: i64) -> libc::seccomp_notif_resp {
    libc::seccomp_notif_resp {
        id: 0,
        val,
        error: 0,
        flags: 0,
    }
}

/// `Thread::this` captures the calling thread's `pthread_t` so another
/// thread in the process can signal the captured thread through
/// [`Thread::interrupt`].
#[derive(Clone, Copy)]
struct Thread(libc::pthread_t);

// SAFETY: a `pthread_t` names its thread to every thread of the process,
// and each of them may pass it to `pthread_kill`.
unsafe impl Send for Thread {}

impl Thread {
    fn this() -> Self {
        // SAFETY: any thread may call `pthread_self` to obtain its own ID.
        Self(unsafe { libc::pthread_self() })
    }

    /// # Safety
    ///
    /// The captured thread is live through the call.
    unsafe fn interrupt(self) -> libc::c_int {
        // SAFETY: the caller keeps the thread of `self.0` live.
        unsafe { libc::pthread_kill(self.0, libc::SIGUSR1) }
    }
}

/// A response that fails the reported call with `errno`.
fn failure(errno: libc::c_int) -> libc::seccomp_notif_resp {
    libc::seccomp_notif_resp {
        error: -errno,
        ..value(0)
    }
}

/// A response that lets the kernel run the reported call as it was made.
fn continued() -> libc::seccomp_notif_resp {
    libc::seccomp_notif_resp {
        flags: u32::from(u8::try_from(libc::SECCOMP_USER_NOTIF_FLAG_CONTINUE).unwrap()),
        ..value(0)
    }
}

/// `answering` starts a thread that receives, one at a time, the next
/// `times` calls that `listener` reports. Each must be a call of number
/// `call`; the thread sends the response `answer` gives for it. At a
/// reported call of another number the thread sends nothing and returns
/// an error, which closes `listener`, and the kernel fails the call with
/// `ENOSYS`. Each error of the thread begins with `case`.
fn answering(
    case: &str,
    listener: OwnedFd,
    call: libc::c_long,
    times: usize,
    mut answer: impl FnMut(&libc::seccomp_notif) -> Answer + Send + 'static,
) -> std::thread::JoinHandle<Result<(), String>> {
    let case = case.to_owned();
    let mut answered = move || {
        for _ in 0..times {
            let notice = match noticed(&listener, REAP) {
                Ok(Some(notice)) => notice,
                Ok(None) => {
                    return Err("the listener reports no call inside its bound".to_owned());
                }
                Err(error) => return Err(format!("the listener gives no call: {error}")),
            };
            if libc::c_long::from(notice.data.nr) != call {
                return Err(format!(
                    "the listener reports call {}, not {call}",
                    notice.data.nr
                ));
            }
            let Some(mut response) = answer(&notice)? else {
                continue;
            };
            response.id = notice.id;
            responded(&listener, &mut response)
                .map_err(|error| format!("the listener takes no answer: {error}"))?;
        }
        Ok(())
    };
    std::thread::spawn(move || answered().map_err(|told: String| format!("{case}: {told}")))
}

const STOPS: [(libc::c_short, &str); 3] = [
    (libc::POLLERR, "POLLERR"),
    (libc::POLLHUP, "POLLHUP"),
    (libc::POLLNVAL, "POLLNVAL"),
];

/// `noticed` receives the next call `listener` reports. `noticed` returns
/// `None` when `wait` passes before a report.
///
/// # Errors
///
/// `noticed` returns the error of the poll or of the receive. When the
/// poll reports an event of [`STOPS`], the error names each such event.
/// For any remaining event mask with the `POLLIN` bit clear, the error
/// reports the mask in hexadecimal.
fn noticed(listener: &OwnedFd, wait: Duration) -> io::Result<Option<libc::seccomp_notif>> {
    let mut reported = libc::pollfd {
        fd: listener.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let wait = libc::c_int::try_from(wait.as_millis()).unwrap();
    // SAFETY: `reported` provides storage for one `pollfd` throughout the
    // `poll` call.
    match unsafe { libc::poll(&raw mut reported, 1, wait) } {
        0 => return Ok(None),
        1 => {}
        _ => return Err(io::Error::last_os_error()),
    }
    let events = reported.revents;
    let stops: Vec<&str> = STOPS
        .iter()
        .filter(|(event, _)| events & event != 0)
        .map(|(_, name)| *name)
        .collect();
    if !stops.is_empty() {
        let stops = stops.join(" and ");
        return Err(io::Error::other(format!(
            "the listener's poll reports {stops}"
        )));
    }
    if events & libc::POLLIN == 0 {
        return Err(io::Error::other(format!(
            "the listener's poll reports the events {events:#x}, which hold no call"
        )));
    }
    // SAFETY: the record holds integers alone, so all-zero bytes are a
    // value of it, and the kernel takes a zeroed `seccomp_notif`.
    let mut notice: libc::seccomp_notif = unsafe { std::mem::zeroed() };
    // SAFETY: the `ioctl` writes `notice`, storage for one
    // `seccomp_notif`, and `listener` stays open across it.
    let received = unsafe {
        libc::ioctl(
            listener.as_raw_fd(),
            libc::SECCOMP_IOCTL_NOTIF_RECV,
            &raw mut notice,
        )
    };
    if received != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Some(notice))
}

fn responded(listener: &OwnedFd, response: &mut libc::seccomp_notif_resp) -> io::Result<()> {
    // SAFETY: the `ioctl` reads `response`, which lives through the call,
    // and `listener` stays open across it.
    let sent = unsafe {
        libc::ioctl(
            listener.as_raw_fd(),
            libc::SECCOMP_IOCTL_NOTIF_SEND,
            &raw mut *response,
        )
    };
    if sent != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `Attended` guards a worker that answers a listener's calls. Dropping
/// the guard requests a stop.
struct Attended {
    case: String,
    bound: Duration,
    stop: Option<std::sync::mpsc::Sender<()>>,
    finished: std::sync::mpsc::Receiver<()>,
    thread: Option<std::thread::JoinHandle<Result<(), String>>>,
}

/// `ATTENDANTS` keeps the handle of each worker that ran past its guard's
/// bound, so the worker's thread stays joinable.
static ATTENDANTS: Kept<Result<(), String>> = Kept::new();

impl Attended {
    fn ended(mut self) -> Result<(), String> {
        self.joined()
    }

    /// `joined` requests a stop and returns the worker's result if the
    /// thread finishes within `bound`.
    fn joined(&mut self) -> Result<(), String> {
        drop(self.stop.take());
        let Some(thread) = self.thread.take() else {
            return Ok(());
        };
        let Self {
            case,
            bound,
            finished,
            ..
        } = self;
        if finished.recv_timeout(*bound) == Err(RecvTimeoutError::Timeout) {
            ATTENDANTS.keep([thread]);
            return Err(format!(
                "{case}: the listener's worker still runs {bound:?} after its stop"
            ));
        }
        thread.join().unwrap_or_else(|payload| {
            forget_payload::<()>(Err(payload));
            Err(format!("{case}: the listener's worker panicked"))
        })
    }
}

impl Drop for Attended {
    fn drop(&mut self) {
        let Err(outstanding) = self.joined() else {
            return;
        };
        if std::thread::panicking() {
            eprintln!("{outstanding}");
        } else {
            panic!("{outstanding}");
        }
    }
}

/// `attending` starts a worker that answers each call `listener` reports
/// with the response `answer` gives. Dropping the returned guard requests
/// a stop.
fn attending(
    case: &str,
    listener: OwnedFd,
    mut answer: impl FnMut(&libc::seccomp_notif) -> Result<libc::seccomp_notif_resp, String>
    + Send
    + 'static,
) -> Attended {
    serving(
        case,
        move || listener,
        move |_, notice| notice.map(&mut answer).transpose(),
    )
}

fn attending_after(
    case: &str,
    mut filter: Vec<libc::sock_filter>,
    mut answer: impl FnMut(&libc::seccomp_notif) -> Result<libc::seccomp_notif_resp, String>
    + Send
    + 'static,
) -> Attended {
    serving(
        case,
        move || listener(&mut filter),
        move |_, notice| notice.map(&mut answer).transpose(),
    )
}

fn serving(
    case: &str,
    install: impl FnOnce() -> OwnedFd,
    mut serve: impl FnMut(&OwnedFd, Option<&libc::seccomp_notif>) -> Answer + Send + 'static,
) -> Attended {
    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    let (finishing, finished) = std::sync::mpsc::channel::<()>();
    let mut attended = Attended {
        case: case.to_owned(),
        bound: REAP,
        stop: Some(stop),
        finished,
        thread: None,
    };
    let (installed, installs) = std::sync::mpsc::channel::<OwnedFd>();
    let mut served = move || {
        let listener = installs
            .recv()
            .map_err(|_| "the case installed no listener".to_owned())?;
        while stopped.try_recv() == Err(std::sync::mpsc::TryRecvError::Empty) {
            let notice = match noticed(&listener, Duration::from_millis(20)) {
                Ok(notice) => notice,
                Err(error) if gone(&error) => continue,
                Err(error) => return Err(format!("the listener gives no call: {error}")),
            };
            let response = serve(&listener, notice.as_ref())?;
            if let (Some(notice), Some(mut response)) = (notice, response) {
                response.id = notice.id;
                sent(&listener, &mut response)?;
            }
        }
        Ok(())
    };
    let named = case.to_owned();
    attended.thread = Some(std::thread::spawn(move || {
        let _finishing = finishing;
        served().map_err(|told: String| format!("{named}: {told}"))
    }));
    let _ = installed.send(install());
    attended
}

fn gone(error: &io::Error) -> bool {
    error.raw_os_error() == Some(libc::ENOENT)
}

fn sent(listener: &OwnedFd, response: &mut libc::seccomp_notif_resp) -> Result<(), String> {
    match responded(listener, response) {
        Err(error) if !gone(&error) => Err(format!("the listener takes no answer: {error}")),
        _ => Ok(()),
    }
}

/// `holding` installs a listener on the calling thread for `execve` and
/// the system calls in `calls`.
fn holding(
    case: &str,
    calls: &[Reported<'_>],
    stall: Duration,
    mut answer: impl FnMut(&libc::seccomp_notif) -> Result<libc::seccomp_notif_resp, String>
    + Send
    + 'static,
) -> (Attended, std::sync::mpsc::Sender<()>) {
    let this = caller().cast_unsigned();
    let mut reported: Vec<Reported<'_>> = vec![(libc::SYS_execve, &[])];
    reported.extend_from_slice(calls);
    let mut filter = reporting(&reported);
    let (release, released) = std::sync::mpsc::channel::<()>();
    let (mut held, mut met, mut early) = (None::<(u64, Instant)>, false, Vec::new());
    let attended = serving(
        case,
        || listener(&mut filter),
        move |listener, notice| {
            let Some(notice) = notice else {
                let due = |since: Instant| {
                    released.try_recv() == Err(std::sync::mpsc::TryRecvError::Disconnected)
                        || since.elapsed() >= stall
                };
                if let Some((id, _)) = held.take_if(|(_, since)| due(*since)) {
                    sent(
                        listener,
                        &mut libc::seccomp_notif_resp {
                            id,
                            ..failure(libc::ENOENT)
                        },
                    )?;
                }
                return Ok(None);
            };
            if met {
                return answer(notice).map(Some);
            }
            if notice.pid == this {
                early.push(*notice);
                return Ok(None);
            }
            if libc::c_long::from(notice.data.nr) != libc::SYS_execve {
                return answer(notice).map(Some);
            }
            (held, met) = (Some((notice.id, Instant::now())), true);
            for early in early.drain(..) {
                let mut response = answer(&early)?;
                response.id = early.id;
                sent(listener, &mut response)?;
            }
            Ok(None)
        },
    );
    (attended, release)
}

enum Arg {
    Low { index: u32, word: u32 },
    LowDiffers { index: u32, word: u32 },
    High { index: u32, word: u32 },
}

type Reported<'w> = (libc::c_long, &'w [Arg]);

fn reporting(kinds: &[Reported<'_>]) -> Vec<libc::sock_filter> {
    let (low, high) = if cfg!(target_endian = "big") {
        (4, 0)
    } else {
        (0, 4)
    };
    let loaded = |offset: u32| statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, offset);
    let equal = |k: u32, jt: u8, jf: u8| libc::sock_filter {
        jt,
        jf,
        ..statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, k)
    };
    let mut filter = Vec::new();
    for (call, words) in kinds {
        let mut left = u8::try_from(2 * words.len() + 1).unwrap();
        filter.push(loaded(0));
        filter.push(equal(u32::try_from(*call).unwrap(), 0, left));
        for test in *words {
            left -= 2;
            let (index, half, word, jt, jf) = match *test {
                Arg::Low { index, word } => (index, low, word, 0, left),
                Arg::LowDiffers { index, word } => (index, low, word, left, 0),
                Arg::High { index, word } => (index, high, word, 0, left),
            };
            filter.push(loaded(16 + 8 * index + half));
            filter.push(equal(word, jt, jf));
        }
        filter.push(statement(libc::BPF_RET, libc::SECCOMP_RET_USER_NOTIF));
    }
    filter.push(statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW));
    filter
}

const MASK_WITH_A_FORMER_SET: [Arg; 2] = [
    Arg::Low {
        index: 0,
        word: libc::SIG_SETMASK.cast_unsigned(),
    },
    Arg::LowDiffers { index: 2, word: 0 },
];

fn status_word(name: &str) -> u64 {
    let status = fs::read_to_string("/proc/thread-self/status")
        .expect("premise: `/proc` shows the thread's status");
    let word = status
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(":\t"))
        .and_then(|word| u64::from_str_radix(word, 16).ok());
    word.unwrap_or_else(|| panic!("premise: the thread's status holds the word {name}: {status}"))
}

/// `forging` answers a `clone3` of the thread `caller` of this process
/// with `pid`. It writes `descriptor` into the descriptor word that the
/// call's block addresses and, with `thread`, `pid` into the parent's
/// thread ID word. The child's thread ID word keeps its value.
fn forging(
    caller: libc::pid_t,
    pid: u32,
    descriptor: RawFd,
    thread: bool,
) -> impl FnMut(&libc::seccomp_notif) -> Answer + Send + 'static {
    move |notice| {
        if notice.pid != caller.cast_unsigned() {
            return Err(format!(
                "thread {}, not the case's thread {caller}, made the call",
                notice.pid
            ));
        }
        let block = notice.data.args[0] as usize as *const u64;
        let pid_word = libc::pid_t::try_from(pid).map_err(|error| error.to_string())?;
        // SAFETY: `answering` checked that the call is a `clone3`, and
        // `notice.pid` names the thread `caller` of this process. The
        // listener's filter waits killably once a call is received, so
        // that thread stays in its `clone3` until the answer, or until a
        // fatal signal, which also ends this thread. The call's block and
        // the words it addresses live in that thread's frame through the
        // call.
        unsafe {
            (block.add(1).read() as usize as *mut libc::c_int).write(descriptor);
            if thread {
                (block.add(3).read() as usize as *mut libc::pid_t).write(pid_word);
            }
        }
        Ok(Some(value(i64::from(pid))))
    }
}

/// `caller` is the calling thread's ID.
fn caller() -> libc::pid_t {
    // SAFETY: `gettid` takes no argument and returns the caller's ID.
    unsafe { libc::gettid() }
}

/// A listener that expects a `clone3` sends no answer to a reported
/// `getppid`, writes nothing and closes, and the call fails with
/// `ENOSYS`. A signal that the reported thread takes after the listener
/// received its call leaves the call waiting for its answer.
#[test]
fn a_listener_answers_its_own_call_alone_and_holds_it_past_a_signal() {
    let id = "child::tests::a_listener_answers_its_own_call_alone_and_holds_it_past_a_signal";
    run(id, DEADLINE, || {
        handling(libc::SIGUSR1);
        let forger = answering(
            id,
            listened(libc::SYS_getppid),
            libc::SYS_clone3,
            1,
            forging(caller(), 1, 0, true),
        );
        // SAFETY: `getppid` takes no argument.
        let answered = unsafe { raw(libc::SYS_getppid, [0; 6]) };
        let errno = io::Error::last_os_error().raw_os_error();
        assert_eq!(
            forger.join().unwrap(),
            Err(format!(
                "{id}: the listener reports call {}, not {}",
                libc::SYS_getppid,
                libc::SYS_clone3
            ))
        );
        assert_eq!((answered, errno), (-1, Some(libc::ENOSYS)));

        let this = Thread::this();
        let holder = answering(
            id,
            listened(libc::SYS_getpgid),
            libc::SYS_getpgid,
            1,
            move |_| {
                // SAFETY: this case's thread joins the holder, so `this`
                // names a live thread through `pthread_kill`.
                let sent = unsafe { this.interrupt() };
                if sent != 0 {
                    return Err(format!("the signal is refused: {sent}"));
                }
                std::thread::sleep(Duration::from_millis(300));
                Ok(Some(value(42)))
            },
        );
        // SAFETY: `getpgid` takes a process ID by value; 0 names the caller.
        let answered = unsafe { raw(libc::SYS_getpgid, [0; 6]) };
        assert_eq!(holder.join().unwrap(), Ok(()));
        assert_eq!(answered, 42, "{}", io::Error::last_os_error());
        assert_eq!(
            INTERRUPTS.load(Ordering::SeqCst),
            1,
            "premise: the handler ran"
        );
    });
}

#[test]
fn a_pipe_whose_answer_names_one_descriptor_twice_owns_neither() {
    let id = "child::tests::a_pipe_whose_answer_names_one_descriptor_twice_owns_neither";
    run(id, DEADLINE, || {
        let (read, _write) = io::pipe().expect("premise: the case makes a pipe");
        let held = read.as_raw_fd();
        let before = open_descriptors();
        let doubler = answering(
            id,
            listened(libc::SYS_pipe2),
            libc::SYS_pipe2,
            1,
            move |notice| {
                let ends = notice.data.args[0] as usize as *mut libc::c_int;
                // SAFETY: `answering` checked that the call is a `pipe2`,
                // whose first argument addresses two `c_int` words. The
                // reported thread stays in the call until the answer, and
                // the words live in its frame through the call.
                unsafe {
                    ends.write(held);
                    ends.add(1).write(held);
                }
                Ok(Some(value(0)))
            },
        );
        let made = piped(&mut Vec::new());
        assert_eq!(doubler.join().unwrap(), Ok(()));
        match made {
            Err(error) => assert_eq!(
                (error.kind(), error.to_string()),
                (
                    io::ErrorKind::InvalidData,
                    format!(
                        "`pipe2` returned 0 and left its descriptor words at {held} and {held}"
                    )
                )
            ),
            Ok(ends) => {
                let numbers = (ends.0.as_raw_fd(), ends.1.as_raw_fd());
                std::mem::forget(ends);
                panic!("a pipe owns the descriptor numbers {numbers:?}");
            }
        }
        assert!(!closed(held), "the refused pipe closed descriptor {held}");
        assert_eq!(open_descriptors(), before);
    });
}

/// Another thread starts a launch, whose child a listener holds at its
/// `execve`, while a listener holds this thread's launch inside its
/// creation. This launch's child executes at once, and the launch returns
/// it inside its bound: the other child inherited none of this launch's
/// pipe ends.
#[test]
fn a_launch_waits_for_no_child_that_another_launch_created() {
    let id = "child::tests::a_launch_waits_for_no_child_that_another_launch_created";
    run(id, DEADLINE, || {
        let (go, went) = std::sync::mpsc::channel::<()>();
        let (held, holds) = std::sync::mpsc::channel::<()>();
        let other = std::thread::spawn(move || {
            let (done, ended) = std::sync::mpsc::channel::<()>();
            let holder = answering(
                id,
                listened(libc::SYS_execve),
                libc::SYS_execve,
                1,
                move |_| {
                    let _ = held.send(());
                    let _ = ended.recv_timeout(REAP);
                    Ok(None)
                },
            );
            went.recv().expect("premise: this thread's creation starts");
            let launched = Launch::of("/bin/sh").spawn_within(Duration::from_secs(3));
            drop(done);
            let launched = launched.map(|_| ()).map_err(|error| error.kind());
            (launched, holder.join().unwrap())
        });
        let block = u32::try_from(CREATION_BLOCK).unwrap();
        let mut filter = comparison(
            libc::SYS_clone3,
            1,
            (libc::BPF_JEQ, block),
            libc::SECCOMP_RET_USER_NOTIF,
            libc::SECCOMP_RET_ALLOW,
        );
        let creation = answering(id, listener(&mut filter), libc::SYS_clone3, 1, move |_| {
            go.send(()).map_err(|error| error.to_string())?;
            let _ = holds.recv_timeout(Duration::from_millis(500));
            Ok(Some(continued()))
        });
        let bound = Duration::from_secs(1);
        let launched = Launch::of("true").spawn_within(bound);
        assert_eq!(creation.join().unwrap(), Ok(()));
        let mut launched = launched
            .unwrap_or_else(|error| panic!("a launch waits for another launch's child: {error}"));
        let status = launched.wait().expect("premise: the case waits for `true`");
        assert!(status.success(), "{status}");
        let (other, holder) = other.join().unwrap();
        assert_eq!(
            other,
            Err(io::ErrorKind::TimedOut),
            "premise: the listener holds the other child"
        );
        assert_eq!(holder, Ok(()));
        assert!(childless(), "a launch left a child unreaped");
    });
}

/// Each variant specifies the report outcome the start observes in
/// [`forged_start`].
#[derive(Clone, Copy, PartialEq)]
enum Forged {
    /// The start's poll finds the report ended.
    Ended,
    /// After the start's polls fail, a report read returns EOF.
    Refused,
    /// After the start's polls fail, a report read returns a whole thread
    /// ID other than the creation's result.
    Retold,
}

/// `forged_start` answers a start's `clone3` through a listener with the
/// process ID of another supervised child and writes that child's
/// descriptor number into the call's descriptor word, and with `thread`
/// the ID into the parent's thread ID word. Under `Forged::Refused` and
/// `Forged::Retold`, a filter returns `EPERM` for each call in [`POLLS`]
/// that the starting thread makes, so the start's read of the thread ID
/// fails. Under `Forged::Retold`, the listener also answers the starting
/// thread's `pid_t`-sized `read` with that thread's own ID. The start fails
/// with `kind` and the text `told` gives for the ID and the number. The
/// descriptor table, the signal count and the count of [`unreaped`]
/// children are unchanged, and the other
/// supervisor still kills and reaps its child through its own descriptor.
fn forged_start(
    id: &str,
    thread: bool,
    report: Forged,
    kind: io::ErrorKind,
    told: fn(u32, RawFd) -> String,
) {
    run(id, DEADLINE, || {
        let stalled = control("stall");
        let (pid, held) = (stalled.id(), descriptor(&stalled).as_raw_fd());
        let before = (open_descriptors(), signals_sent(), unreaped());
        let this = caller();
        let block = u32::try_from(CREATION_BLOCK).unwrap();
        let size = u32::try_from(size_of::<libc::pid_t>()).unwrap();
        let mut filter = reporting(&[
            (
                libc::SYS_clone3,
                &[Arg::Low {
                    index: 1,
                    word: block,
                }],
            ),
            (
                libc::SYS_read,
                &[Arg::Low {
                    index: 2,
                    word: size,
                }],
            ),
        ]);
        let answers = Arc::new([AtomicUsize::new(0), AtomicUsize::new(0)]);
        let counted = Arc::clone(&answers);
        let mut forge = forging(this, pid, held, thread);
        let attended = serving(
            id,
            || listener(&mut filter),
            move |_, notice| {
                let Some(notice) = notice else {
                    return Ok(None);
                };
                let [creations, reads] = &*counted;
                let retold = report == Forged::Retold && notice.pid == this.cast_unsigned();
                match libc::c_long::from(notice.data.nr) {
                    libc::SYS_clone3 => {
                        creations.fetch_add(1, Ordering::SeqCst);
                        forge(notice)
                    }
                    libc::SYS_read if retold => {
                        reads.fetch_add(1, Ordering::SeqCst);
                        let room = notice.data.args[1] as usize as *mut libc::pid_t;
                        // SAFETY: the case's thread stays in its `read`
                        // until the answer, and the call's second
                        // argument addresses the four bytes of a thread
                        // ID in its frame.
                        unsafe { room.write_unaligned(this) };
                        Ok(Some(value(i64::from(size))))
                    }
                    _ => Ok(Some(continued())),
                }
            },
        );
        if report != Forged::Ended {
            let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
            answered(POLLS, refusal);
        }

        let started = ExactChild::spawn(CONTROL, &[(SCENARIO, OsStr::new("pass"))]);
        assert_eq!(
            attended.ended(),
            Ok(()),
            "premise: the listener answers the start"
        );
        let Err(error) = started else {
            panic!("a start owns descriptor {held}, which another supervisor owns");
        };
        let after = (open_descriptors(), signals_sent(), unreaped());
        assert_eq!((error.kind(), error.to_string()), (kind, told(pid, held)));
        assert_eq!(after, before, "{error}");
        assert_eq!(
            answers.each_ref().map(|count| count.load(Ordering::SeqCst)),
            [1, usize::from(report == Forged::Retold)],
            "premise: the listener answers one creation, and one read where the case forges it"
        );
        let outcome = stalled.kill();
        assert!(
            matches!(
                outcome,
                Outcome::Crashed {
                    signal: libc::SIGKILL,
                    ..
                }
            ),
            "{outcome:?}"
        );
    });
}

#[test]
fn a_start_owns_no_descriptor_that_an_answer_wrote_without_the_childs_thread_id() {
    forged_start(
        "child::tests::a_start_owns_no_descriptor_that_an_answer_wrote_without_the_childs_thread_id",
        false,
        Forged::Ended,
        io::ErrorKind::InvalidData,
        |pid, held| {
            format!(
                "`clone3` returned {pid} and left the descriptor word at {held} and the thread \
                 ID words at 0 and 0"
            )
        },
    );
}

/// The answer writes both the descriptor word and the parent's thread ID
/// word. No child of the creation exists to report its thread ID, so the
/// start still owns nothing.
#[test]
fn a_start_owns_no_descriptor_that_an_answer_wrote_with_the_childs_thread_id() {
    forged_start(
        "child::tests::a_start_owns_no_descriptor_that_an_answer_wrote_with_the_childs_thread_id",
        true,
        Forged::Ended,
        io::ErrorKind::InvalidData,
        |pid, held| {
            format!(
                "the creation of child {pid} wrote the descriptor {held}, and no child of it \
                 reported its thread ID: the report ended after 0 bytes"
            )
        },
    );
}

/// The answer writes the descriptor word and the parent's thread ID word,
/// and the start's first poll of the report returns `EPERM`. The start
/// fails with `PermissionDenied` and preserves the descriptor table and
/// the signal count. The other supervisor then kills and reaps its child.
#[test]
fn a_start_whose_thread_id_read_fails_kills_no_child_through_a_descriptor_that_an_answer_wrote() {
    forged_start(
        "child::tests::a_start_whose_thread_id_read_fails_kills_no_child_through_a_descriptor_that_an_answer_wrote",
        true,
        Forged::Refused,
        io::ErrorKind::PermissionDenied,
        unread,
    );
}

fn unread(pid: u32, held: RawFd) -> String {
    let eperm = io::Error::from_raw_os_error(libc::EPERM);
    format!(
        "the creation of child {pid} wrote the descriptor {held}, and the read of its child's \
         thread ID failed: {eperm}"
    )
}

/// The answer writes the descriptor word and the parent's thread ID word,
/// and the start's report polls fail. The start's
/// `pid_t`-sized read returns the starting thread's own ID, which differs
/// from the creation's result. The start fails with `PermissionDenied` and
/// owns nothing.
#[test]
fn a_start_whose_second_read_returns_another_thread_id_owns_no_descriptor_that_an_answer_wrote() {
    forged_start(
        "child::tests::a_start_whose_second_read_returns_another_thread_id_owns_no_descriptor_that_an_answer_wrote",
        true,
        Forged::Retold,
        io::ErrorKind::PermissionDenied,
        unread,
    );
}

/// The filter ends the process at each signal call that takes a process or
/// thread ID, at `pidfd_open`, at `wait4` and at a `waitid` that names its
/// process by anything but a descriptor. Behind it a started child is
/// credited, and of three more a kill, a deadline and a drop each send one
/// `SIGKILL` and reap their child, so each start, each signal and each
/// wait goes through the child's process descriptor. A wait through a copy
/// of each descriptor then finds no child.
#[test]
fn a_supervisor_signals_and_reaps_its_child_by_no_process_id() {
    let id = "child::tests::a_supervisor_signals_and_reaps_its_child_by_no_process_id";
    run(id, DEADLINE, || {
        answered(
            &[
                libc::SYS_kill,
                libc::SYS_tkill,
                libc::SYS_tgkill,
                libc::SYS_rt_sigqueueinfo,
                libc::SYS_rt_tgsigqueueinfo,
                libc::SYS_pidfd_open,
                libc::SYS_wait4,
            ],
            libc::SECCOMP_RET_KILL_PROCESS,
        );
        answered_unless(
            libc::SYS_waitid,
            0,
            libc::P_PIDFD,
            libc::SECCOMP_RET_KILL_PROCESS,
        );
        let outcome = control("pass").finish(Instant::now() + DEADLINE);
        assert!(credited(CONTROL, &outcome), "{outcome:?}");
        let [killed, stalled, dropped] = [(); 3].map(|()| control("stall"));
        let running = [killed.id(), stalled.id(), dropped.id()];
        let kept = [&killed, &stalled, &dropped].map(|child| {
            descriptor(child)
                .try_clone()
                .expect("premise: the case copies a supervisor's descriptor")
        });

        let sent = signals_sent();
        let outcome = killed.kill();
        assert!(
            matches!(
                outcome,
                Outcome::Crashed {
                    signal: libc::SIGKILL,
                    ..
                }
            ),
            "{outcome:?}"
        );
        let outcome = stalled.finish(Instant::now());
        assert!(matches!(outcome, Outcome::Stalled { .. }), "{outcome:?}");
        drop(dropped);
        assert_eq!(signals_sent() - sent, 3);
        let reaped = kept.map(|kept| waits(kept.as_raw_fd()).map_err(|error| error.raw_os_error()));
        assert_eq!(
            reaped,
            [Err(Some(libc::ECHILD)); 3],
            "a child of {running:?} stays unreaped behind its supervisor's end"
        );
    });
}

static INTERRUPTS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn interrupted(_: libc::c_int) {
    INTERRUPTS.fetch_add(1, Ordering::SeqCst);
}

fn handling(signal: libc::c_int) {
    // SAFETY: all-zero bytes are a value of `sigaction`, with an empty
    // mask and no flags.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = interrupted as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: `sigaction` reads `action`, which lives through the call,
    // and takes a null pointer for the former action. The handler calls
    // one atomic add.
    let handled = unsafe { libc::sigaction(signal, &raw const action, std::ptr::null_mut()) };
    assert_eq!(handled, 0, "premise: the case installs a handler");
}

/// The calls in which a thread blocks in `poll`: glibc makes `poll` on
/// x86-64 and `ppoll` elsewhere.
#[cfg(target_arch = "x86_64")]
const POLLS: &[libc::c_long] = &[libc::SYS_poll, libc::SYS_ppoll];
#[cfg(not(target_arch = "x86_64"))]
const POLLS: &[libc::c_long] = &[libc::SYS_ppoll];

const WAITS: &[libc::c_long] = &[libc::SYS_waitid];

const SLEEPS: &[libc::c_long] = &[libc::SYS_nanosleep, libc::SYS_clock_nanosleep];

/// Runs `during` on the calling thread while a scoped sender signals the
/// calling thread each time `/proc` shows that thread blocked in one of
/// `calls`, at most once every 100 ms. After the `after`th signal the
/// sender runs `then`. Returning or unwinding from `during` requests a
/// stop, and [`joining`] joins the sender before `interrupting` returns or
/// resumes the panic. Returns what `during` returned and the sender's count
/// of signals or an error if the sender detects [`REAP`] expiry or
/// `target.interrupt()` returns a nonzero value.
fn interrupting<R>(
    calls: &'static [libc::c_long],
    after: usize,
    then: impl FnOnce() + Send,
    during: impl FnOnce() -> R,
) -> (R, Result<usize, String>) {
    let target = Thread::this();
    let thread = caller();
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let stopped = &stop;
        let sender = scope.spawn(move || {
            let (mut then, mut sent) = (Some(then), 0);
            let until = Instant::now() + REAP;
            while !stopped.load(Ordering::SeqCst) {
                if Instant::now() >= until {
                    return Err(format!(
                        "the case's thread runs past {REAP:?} after {sent} signals"
                    ));
                }
                let record = fs::read_to_string(format!("/proc/self/task/{thread}/syscall"));
                let number = record.ok().and_then(|record| {
                    let number = record.split_ascii_whitespace().next()?;
                    number.parse::<libc::c_long>().ok()
                });
                if !number.is_some_and(|number| calls.contains(&number)) {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                // SAFETY: `joining` joins this thread before the calling
                // thread leaves `interrupting`, on return and on unwind, so
                // `target` names a live thread through `pthread_kill`.
                let refused = unsafe { target.interrupt() };
                if refused != 0 {
                    return Err(format!("the signal is refused: {refused}"));
                }
                sent += 1;
                if sent == after
                    && let Some(then) = then.take()
                {
                    then();
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Ok(sent)
        });
        joining(sender, || {
            let _stopping = Stopping(&stop);
            during()
        })
    })
}

/// Runs `during` on the calling thread and then joins `worker`, on return
/// and on unwind. A panic of `during` resumes behind the join, with a panic
/// payload of `worker` forgotten; a panic of `worker` alone resumes with
/// its payload.
fn joining<R, W>(
    worker: std::thread::ScopedJoinHandle<'_, W>,
    during: impl FnOnce() -> R,
) -> (R, W) {
    let returned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(during));
    match (returned, worker.join()) {
        (Ok(returned), Ok(worked)) => (returned, worked),
        (Err(panic), worked) => {
            forget_payload(worked);
            std::panic::resume_unwind(panic)
        }
        (Ok(_), Err(panic)) => std::panic::resume_unwind(panic),
    }
}

struct Stopping<'a>(&'a AtomicBool);

impl Drop for Stopping<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[test]
fn an_interrupting_sender_ends_before_a_panic_of_its_target_leaves_the_helper() {
    let id =
        "child::tests::an_interrupting_sender_ends_before_a_panic_of_its_target_leaves_the_helper";
    run(id, DEADLINE, || {
        handling(libc::SIGUSR1);
        let threads = || fs::read_dir("/proc/self/task").map(Iterator::count).ok();
        let before = threads();
        let detached = detaches();
        let ended = AtomicBool::new(false);
        let guard = Stopping(&ended);
        let raised = std::cell::Cell::new(None);
        let left = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            interrupting(
                SLEEPS,
                0,
                move || drop(guard),
                || -> () {
                    let until = Instant::now() + REAP;
                    while INTERRUPTS.load(Ordering::SeqCst) == 0 && Instant::now() < until {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    raised.set(Some(Instant::now()));
                    std::panic::resume_unwind(Box::new("the target's own panic"))
                },
            )
        }));
        let unwound = raised.get().map(|raised| raised.elapsed());
        let ended = ended.load(Ordering::SeqCst);
        let detached = detaches() - detached;
        let until = Instant::now() + Duration::from_secs(1);
        let mut after = threads();
        while after != before && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
            after = threads();
        }
        let payload = left
            .err()
            .and_then(|payload| payload.downcast_ref::<&str>().copied());
        assert_eq!(payload, Some("the target's own panic"));
        assert!(
            INTERRUPTS.load(Ordering::SeqCst) > 0,
            "premise: the sender signals the target ahead of the panic"
        );
        assert!(ended, "the sender ended ahead of the panic");
        assert!(
            unwound.is_some_and(|unwound| unwound < REAP / 4),
            "the panic left the helper {unwound:?} after the target raised it"
        );
        assert_eq!(detached, 0, "the unwind detached no thread");
        assert!(before.is_some(), "premise: the case lists its threads");
        assert_eq!(
            after, before,
            "the sender's thread left the task list inside a second"
        );
    });
}

/// Under a handler installed without `SA_RESTART`, a signal fails a blocked
/// `waitid` and a blocked `poll` with `EINTR`. A sender signals the case's
/// thread each time it finds the thread blocked in the call. The wait
/// through a child's descriptor still returns the child's status, and a
/// launch whose child's `execve` a listener holds ends at its bound
/// through signals that arrive throughout it.
#[test]
fn a_wait_and_a_launch_repeat_a_call_that_a_signal_interrupts() {
    let id = "child::tests::a_wait_and_a_launch_repeat_a_call_that_a_signal_interrupts";
    run(id, DEADLINE, || {
        handling(libc::SIGUSR1);

        let (read, write) = io::pipe().expect("premise: the case makes a pipe");
        let mut launch = Launch::of("cat");
        launch.stdin(read);
        let mut reading = launch.spawn().expect("premise: `cat` starts");
        let (waited, sent) = interrupting(
            WAITS,
            2,
            move || drop(write),
            || reading.wait().map_err(|error| error.kind()),
        );
        assert_eq!(waited.map(|status| status.code()), Ok(Some(0)));
        assert!(
            sent.as_ref().is_ok_and(|sent| *sent >= 2),
            "premise: the signals reach the blocked wait: {sent:?}"
        );
        let mut handled = sent.unwrap_or_default();
        assert_eq!(INTERRUPTS.load(Ordering::SeqCst), handled);

        let listener = listened(libc::SYS_execve);
        let bound = Duration::from_secs(1);
        let ((held, took), sent) = interrupting(
            POLLS,
            0,
            || {},
            || {
                let began = Instant::now();
                let held = Launch::of("/bin/sh").spawn_within(bound);
                (held, began.elapsed())
            },
        );
        assert!(
            sent.as_ref().is_ok_and(|sent| *sent >= 2),
            "premise: the signals reach the blocked poll: {sent:?}"
        );
        handled += sent.unwrap_or_default();
        assert_eq!(INTERRUPTS.load(Ordering::SeqCst), handled);
        assert_eq!(
            held.map(|_| ()).map_err(|error| error.kind()),
            Err(io::ErrorKind::TimedOut)
        );
        let slack = Duration::from_secs(2);
        assert!(took >= bound && took < bound + slack, "{took:?}");
        assert!(childless(), "the launch left the child it killed unreaped");
        drop(listener);
    });
}

const UNREAD_SIGNAL_CALL: &str = "a signal call returned 0 and wrote no former mask or action";

#[test]
fn a_launch_behind_an_answered_signal_block_creates_nothing_and_keeps_its_mask() {
    let id =
        "child::tests::a_launch_behind_an_answered_signal_block_creates_nothing_and_keeps_its_mask";
    run(id, DEADLINE, || {
        // SAFETY: all-zero bytes are a value of `sigset_t`.
        let mut usr2: libc::sigset_t = unsafe { std::mem::zeroed() };
        // SAFETY: each call writes or reads `usr2`, which lives through it.
        unsafe {
            libc::sigemptyset(&raw mut usr2);
            libc::sigaddset(&raw mut usr2, libc::SIGUSR2);
            libc::pthread_sigmask(libc::SIG_BLOCK, &raw const usr2, std::ptr::null_mut());
        }
        let before = (status_word("SigBlk"), open_descriptors(), signals_sent());
        assert_eq!(
            before.0,
            1_u64 << (libc::SIGUSR2 - 1),
            "premise: the case blocks `SIGUSR2` alone"
        );
        answered_unless(libc::SYS_rt_sigprocmask, 2, 0, libc::SECCOMP_RET_ERRNO);
        let (set, mut former) = (0_u64, 7_u64);
        // SAFETY: `rt_sigprocmask` reads `set` and writes `former`, each
        // storage for one kernel signal set of 8 bytes, and both live
        // through the call.
        let answer = unsafe {
            raw(
                libc::SYS_rt_sigprocmask,
                [
                    Word::from(libc::SIG_SETMASK),
                    (&raw const set) as usize as Word,
                    (&raw mut former) as usize as Word,
                    8,
                    0,
                    0,
                ],
            )
        };
        assert_eq!(
            (answer, former, status_word("SigBlk")),
            (0, 7, before.0),
            "premise: the filter answers a mask call that gives a former set with 0"
        );
        let Err(error) = Launch::of("true").spawn() else {
            panic!("a launch creates a child behind a block the kernel never made");
        };
        assert_eq!(
            (error.kind(), error.to_string().as_str()),
            (io::ErrorKind::InvalidData, UNREAD_SIGNAL_CALL)
        );
        assert_eq!(
            (status_word("SigBlk"), open_descriptors(), signals_sent()),
            before,
            "{error}"
        );
        assert!(childless(), "the refused launch left a child");
    });
}

fn answered_action(id: &'static str, sets: bool) {
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent());
        if sets {
            answered_unless(libc::SYS_rt_sigaction, 1, 0, libc::SECCOMP_RET_ERRNO);
        } else {
            answered_where(libc::SYS_rt_sigaction, 1, 0, libc::SECCOMP_RET_ERRNO);
        }
        let ignore = [libc::SIG_IGN, 0, 0, 0, 0];
        let mut former = [usize::MAX; 5];
        let new = if sets {
            ignore.as_ptr()
        } else {
            std::ptr::null()
        };
        // SAFETY: `rt_sigaction` reads one kernel `sigaction` record
        // through a given `new` and writes one to `former`. Each array
        // holds the 32 bytes of that record or more and lives through the
        // call.
        let answer = unsafe {
            raw(
                libc::SYS_rt_sigaction,
                [
                    Word::from(libc::SIGUSR1),
                    new as usize as Word,
                    former.as_mut_ptr() as usize as Word,
                    8,
                    0,
                    0,
                ],
            )
        };
        assert_eq!(
            (answer, former),
            (0, [usize::MAX; 5]),
            "premise: the filter answers the call with 0 and the kernel writes nothing"
        );
        let Err(error) = Launch::of("true").spawn() else {
            panic!("a launch returns a child whose signal actions no call of the kernel gave");
        };
        assert_eq!(
            (error.kind(), error.to_string().as_str()),
            (io::ErrorKind::InvalidData, UNREAD_SIGNAL_CALL)
        );
        assert_eq!((open_descriptors(), signals_sent()), before, "{error}");
        assert!(childless(), "a launch left the child whose setup failed");
    });
}

#[test]
fn a_child_whose_signal_action_an_answer_set_executes_nothing() {
    answered_action(
        "child::tests::a_child_whose_signal_action_an_answer_set_executes_nothing",
        true,
    );
}

#[test]
fn a_child_whose_signal_action_an_answer_read_executes_nothing() {
    answered_action(
        "child::tests::a_child_whose_signal_action_an_answer_read_executes_nothing",
        false,
    );
}

#[test]
fn a_child_whose_signal_query_is_refused_executes_nothing() {
    let id = "child::tests::a_child_whose_signal_query_is_refused_executes_nothing";
    run(id, DEADLINE, || {
        let refused = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EINVAL).unwrap();
        answered_where(libc::SYS_rt_sigaction, 1, 0, refused);
        assert_eq!(refusal(&mut Launch::of("true")), os(libc::EINVAL));
        assert!(childless(), "a launch left the child whose setup failed");
    });
}

#[test]
fn a_launch_keeps_the_child_whose_reap_behind_a_setup_error_fails() {
    let id = "child::tests::a_launch_keeps_the_child_whose_reap_behind_a_setup_error_fails";
    run(id, DEADLINE, || {
        let polling = u32::try_from(libc::WEXITED | libc::WNOHANG).unwrap();
        let mut filter = reporting(&[(
            libc::SYS_waitid,
            &[Arg::Low {
                index: 3,
                word: polling,
            }],
        )]);
        let mut first = true;
        let attended = attending(id, listener(&mut filter), move |_| {
            Ok(if std::mem::take(&mut first) {
                failure(libc::EPERM)
            } else {
                continued()
            })
        });
        let sent = signals_sent();
        let mut missing = Launch::of("/kept-threads/no/such/program");
        assert_eq!(refusal(&mut missing), os(libc::ENOENT));
        assert_eq!(
            (unreaped(), signals_sent()),
            (1, sent),
            "a launch whose reap failed inside its deadline left its child to no later wait, or signalled it"
        );
        let until = Instant::now() + REAP;
        while unreaped() > 0 {
            assert!(
                Instant::now() < until,
                "premise: the child whose setup failed exits inside {REAP:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
            reap_unreaped(None);
        }
        assert_eq!(attended.ended(), Ok(()));
        assert!(
            childless(),
            "a later sweep left the child whose reap failed unreaped"
        );
    });
}

const BOUND: Duration = Duration::from_secs(3);

/// `Late` selects the call whose error response [`failing_wait`] delays by
/// at least [`BOUND`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Late {
    /// The first poll after the launch's first wait.
    Poll,
    /// The launch's second wait.
    Wait,
}

/// `Script` holds the launch's count of polling waits, whether its first
/// poll after its first wait arrived, and the arrival time of the late call.
type Script = (AtomicUsize, AtomicBool, std::sync::OnceLock<Instant>);

/// `failing_wait` installs a listener on the calling thread. The listener
/// holds the child's first `exit_group` until the returned sender is
/// dropped. It answers the launch's first poll after its first wait with
/// `EINTR` and the launch's second wait with `EPERM`. It sends the error
/// response of the call `late` selects at least [`BOUND`] after that call
/// arrives.
fn failing_wait(
    id: &str,
    late: Option<Late>,
) -> (Attended, Arc<Script>, std::sync::mpsc::Sender<()>) {
    let this = caller().cast_unsigned();
    let polling = u32::try_from(libc::WEXITED | libc::WNOHANG).unwrap();
    let wait: &[Arg] = &[Arg::Low {
        index: 3,
        word: polling,
    }];
    let mut reported: Vec<Reported<'_>> =
        vec![(libc::SYS_exit_group, &[]), (libc::SYS_waitid, wait)];
    reported.extend(POLLS.iter().map(|call| (*call, &[][..])));
    let mut filter = reporting(&reported);
    let (returned, returns) = std::sync::mpsc::channel::<()>();
    let script: Arc<Script> = Arc::default();
    let seen = Arc::clone(&script);
    let (mut exit, mut held) = (None::<u64>, None::<(u64, Instant, libc::c_int)>);
    let mut exited = false;
    let attended = serving(
        id,
        || listener(&mut filter),
        move |listener, notice| {
            let (waits, interrupted, arrived) = &*seen;
            let Some(notice) = notice else {
                if let Some((id, _, errno)) = held.take_if(|(_, since, _)| since.elapsed() >= BOUND)
                {
                    let mut answer = libc::seccomp_notif_resp {
                        id,
                        ..failure(errno)
                    };
                    sent(listener, &mut answer)?;
                }
                let over = returns.try_recv() == Err(std::sync::mpsc::TryRecvError::Disconnected);
                if let Some(id) = exit.take_if(|_| over) {
                    sent(
                        listener,
                        &mut libc::seccomp_notif_resp { id, ..continued() },
                    )?;
                }
                return Ok(None);
            };
            let call = libc::c_long::from(notice.data.nr);
            if notice.pid != this {
                let first = call == libc::SYS_exit_group && !std::mem::replace(&mut exited, true);
                exit = first.then_some(notice.id).or(exit);
                return Ok((!first).then(continued));
            }
            let failed = if call == libc::SYS_waitid {
                (waits.fetch_add(1, Ordering::SeqCst) == 1).then_some((Late::Wait, libc::EPERM))
            } else {
                let first = POLLS.contains(&call)
                    && waits.load(Ordering::SeqCst) == 1
                    && !interrupted.swap(true, Ordering::SeqCst);
                first.then_some((Late::Poll, libc::EINTR))
            };
            let Some((kind, errno)) = failed else {
                return Ok(Some(continued()));
            };
            if late != Some(kind) {
                return Ok(Some(failure(errno)));
            }
            let now = Instant::now();
            let _ = arrived.set(now);
            held = Some((notice.id, now, errno));
            Ok(None)
        },
    );
    (attended, script, returned)
}

fn kills_at_a_wait_that_fails_past_the_bound(id: &'static str, late: Late) {
    run(id, DEADLINE, move || {
        let before = (open_descriptors(), signals_sent());
        let (attended, script, returned) = failing_wait(id, Some(late));
        let began = Instant::now();
        let launched = Launch::of("/kept-threads/no/such/program").spawn_within(BOUND);
        let took = began.elapsed();
        let (waits, interrupted, arrived) = &*script;
        let scripted = (
            waits.load(Ordering::SeqCst),
            interrupted.load(Ordering::SeqCst),
            arrived.get().map(|arrived| arrived.duration_since(began)),
        );
        drop(returned);
        let refused = launched.map(|_| ()).map_err(|error| error.raw_os_error());
        assert_eq!(refused, Err(Some(libc::ENOENT)));
        assert!(
            scripted.0 >= 2
                && scripted.1
                && scripted.2.is_some_and(|arrived| arrived < BOUND)
                && took >= BOUND,
            "premise: the launch's second wait fails past the bound, behind a call answered late \
             that began inside it ({late:?}): {scripted:?} in {took:?}"
        );
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(
            (open_descriptors(), signals_sent(), unreaped()),
            (before.0, before.1 + 1, 0),
            "the launch sent the child whose wait failed past the bound other than one `SIGKILL`, \
             or kept it"
        );
        assert!(childless(), "the launch left the child it killed unreaped");
    });
}

#[test]
fn a_launch_whose_wait_fails_past_its_bound_behind_an_interrupted_poll_kills_its_child() {
    kills_at_a_wait_that_fails_past_the_bound(
        "child::tests::\
         a_launch_whose_wait_fails_past_its_bound_behind_an_interrupted_poll_kills_its_child",
        Late::Poll,
    );
}

/// With `Late::Wait`, [`failing_wait`] holds the second wait's `EPERM`
/// response for at least [`BOUND`] from arrival.
#[test]
fn a_launch_whose_wait_begins_inside_its_bound_and_fails_past_it_kills_its_child() {
    kills_at_a_wait_that_fails_past_the_bound(
        "child::tests::\
         a_launch_whose_wait_begins_inside_its_bound_and_fails_past_it_kills_its_child",
        Late::Wait,
    );
}

#[test]
fn a_launch_whose_mask_restore_is_refused_kills_and_reaps_its_child() {
    let id = "child::tests::a_launch_whose_mask_restore_is_refused_kills_and_reaps_its_child";
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent());
        let this = caller().cast_unsigned();
        let polling = u32::try_from(libc::WEXITED | libc::WNOHANG).unwrap();
        let mut filter = reporting(&[
            (libc::SYS_rt_sigprocmask, &MASK_WITH_A_FORMER_SET),
            (
                libc::SYS_waitid,
                &[Arg::Low {
                    index: 3,
                    word: polling,
                }],
            ),
        ]);
        let launching = Arc::new(AtomicBool::new(true));
        let refusing = Arc::clone(&launching);
        let mut calls = 0;
        let attended = attending(id, listener(&mut filter), move |notice| {
            if libc::c_long::from(notice.data.nr) == libc::SYS_waitid {
                return Ok(if refusing.load(Ordering::SeqCst) {
                    failure(libc::EPERM)
                } else {
                    continued()
                });
            }
            if notice.pid != this {
                return Ok(continued());
            }
            calls += 1;
            Ok(if calls == 2 {
                failure(libc::EPERM)
            } else {
                continued()
            })
        });
        let (input, open) = io::pipe().expect("premise: the case makes a pipe");
        let mut launch = Launch::of("cat");
        launch.stdin(input);
        let launched = launch.spawn();
        launching.store(false, Ordering::SeqCst);
        let Err(error) = launched else {
            panic!("a launch returns a child behind a refused restore of its mask");
        };
        let told = error.to_string();
        assert!(
            error.kind() == io::ErrorKind::PermissionDenied
                && told.starts_with(
                    "the restore of the launcher's signal mask behind the creation of child "
                )
                && told.contains("the calling thread keeps all blockable signals blocked"),
            "{told}"
        );
        let kept = UNREAPED.lock().unwrap().pop();
        let mut kept = kept.expect("the launch dropped the child whose wait the filter refused");
        let until = Instant::now() + REAP;
        let status = loop {
            match kept.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                waited => panic!("the launch left its child running: {waited:?}"),
            }
        };
        assert_eq!(
            status.signal(),
            Some(libc::SIGKILL),
            "the launch's `cat`, whose input the case holds open, ended by another cause: {status}"
        );
        drop((kept, open));
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(
            (open_descriptors(), signals_sent(), unreaped()),
            (before.0, before.1 + 1, 0),
            "{told}"
        );
        assert!(childless(), "the launch left its child unreaped: {told}");
        let kill_and_stop = (1_u64 << (libc::SIGKILL - 1)) | (1_u64 << (libc::SIGSTOP - 1));
        assert_eq!(
            status_word("SigBlk"),
            !kill_and_stop,
            "premise: the kernel refused the restore"
        );
    });
}

#[test]
fn a_handoff_whose_wait_stalls_leaves_the_list_to_other_threads() {
    let id = "child::tests::a_handoff_whose_wait_stalls_leaves_the_list_to_other_threads";
    run(id, DEADLINE, || {
        let (input, hold) = io::pipe().expect("premise: the case makes a pipe");
        let mut launch = Launch::of("cat");
        launch.stdin(input);
        let launched = launch.spawn().expect("premise: the case launches `cat`");
        let pid = launched.id();
        let (stalled, stalls) = std::sync::mpsc::channel::<()>();
        let prober = std::thread::spawn(move || {
            let stalls = stalls.recv_timeout(REAP);
            let began = Instant::now();
            let listed = unreaped();
            (stalls, began.elapsed(), listed)
        });
        let stall = Duration::from_secs(2);
        let mut first = true;
        let attended = attending(id, listened(libc::SYS_waitid), move |_| {
            if std::mem::take(&mut first) {
                let _ = stalled.send(());
                std::thread::sleep(stall);
            }
            Ok(continued())
        });
        let began = Instant::now();
        let kept = reap_unreaped(Some(launched));
        let took = began.elapsed();
        let (stalls, waited, listed) = prober.join().unwrap();
        assert!(
            stalls.is_ok() && took >= stall,
            "premise: the listener holds the handoff's wait: {took:?}"
        );
        assert!(
            waited < stall / 2,
            "another thread waited {waited:?} for the list behind a handoff's stalled wait"
        );
        assert_eq!((kept, listed, unreaped()), (true, 0, 1));
        drop(hold);
        exits(pid);
        reap_unreaped(None);
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(unreaped(), 0);
        assert!(childless(), "a later sweep leaves child {pid} unreaped");
    });
}

const NAMES: u32 = 0xC040_FF0B;

/// `Identity` selects the identity-query outcome for the substituted
/// descriptor in [`misnamed_start`].
#[derive(Clone, Copy, PartialEq)]
enum Identity {
    /// The listener answers with a record that names the other
    /// supervisor's child.
    Other,
    /// The listener answers `ESRCH`.
    Released,
    /// The kernel answers `EBADF`. The listener holds both the starting
    /// thread's first `pid_t`-sized read and the created child's
    /// `pid_t`-sized write until the other supervisor kills and reaps its
    /// child and closes the descriptor.
    Closed,
    /// As in `Closed`, the other supervisor kills and reaps its child and
    /// closes the descriptor. The listener's worker then places
    /// `/dev/null` at the descriptor's number. The kernel answers
    /// `ENOTTY`, and a wait through the number returns `EBADF`.
    Taken,
    /// At the point where `Closed` closes the descriptor, the other
    /// supervisor kills and reaps its child and keeps the descriptor
    /// open. A wait through the descriptor returns `ECHILD`. The listener
    /// answers `PIDFD_GET_INFO` with `EINVAL`.
    Reaped,
}

/// A listener writes the number of another supervisor's descriptor into
/// the descriptor word of the start's `clone3` call. The start fails with
/// `InvalidData` with the signal count and child list unchanged, and
/// leaves the creation's own descriptor open.
fn misnamed_start(id: &'static str, refused_poll: bool, identity: Identity) {
    run(id, DEADLINE, move || {
        let alone = open_descriptors();
        let stalled = control("stall");
        let (other, held) = (stalled.id(), descriptor(&stalled).as_raw_fd());
        let before = (open_descriptors(), signals_sent(), unreaped());
        let this = caller().cast_unsigned();
        let block = u32::try_from(CREATION_BLOCK).unwrap();
        let size = u32::try_from(size_of::<libc::pid_t>()).unwrap();
        let (creations, sized) = (
            [Arg::Low {
                index: 1,
                word: block,
            }],
            [Arg::Low {
                index: 2,
                word: size,
            }],
        );
        let requests = [
            Arg::Low {
                index: 1,
                word: NAMES,
            },
            Arg::High { index: 1, word: 0 },
        ];
        let calls: [Reported<'_>; 5] = [
            (libc::SYS_clone3, &creations),
            (libc::SYS_rt_sigprocmask, &MASK_WITH_A_FORMER_SET),
            (libc::SYS_ioctl, &requests),
            (libc::SYS_read, &sized),
            (libc::SYS_write, &sized),
        ];
        let ends = !matches!(identity, Identity::Other | Identity::Released);
        let mut filter = reporting(if ends { &calls } else { &calls[..3] });
        let rewrites = Arc::new(AtomicBool::new(false));
        let rewriting = Arc::clone(&rewrites);
        let named_by = u64::try_from(held).unwrap();
        let stalled = Arc::new(Mutex::new(Some(stalled)));
        let killed = Arc::new(Mutex::new(None::<bool>));
        let (supervisor, killing) = (Arc::clone(&stalled), Arc::clone(&killed));
        let (mut creation, mut created, mut writing) = (0_usize, false, None::<u64>);
        let mut ended = false;
        let serve = move |listener: &OwnedFd, notice: Option<&libc::seccomp_notif>| {
            let Some(notice) = notice else {
                return Ok(None);
            };
            let armed = rewriting.load(Ordering::SeqCst);
            let call = libc::c_long::from(notice.data.nr);
            if notice.pid != this {
                if call == libc::SYS_write && armed && !ended {
                    writing = Some(notice.id);
                    return Ok(None);
                }
                return Ok(Some(continued()));
            }
            match call {
                libc::SYS_clone3 => (creation, created) = (notice.data.args[0] as usize, true),
                libc::SYS_rt_sigprocmask => {
                    if std::mem::take(&mut created) && rewriting.load(Ordering::SeqCst) {
                        let block = creation as *const u64;
                        // SAFETY: the case's thread made a `clone3` with
                        // the block at `creation`, which the kernel ran,
                        // and stays in this `rt_sigprocmask` until the
                        // answer. The block and the descriptor word it
                        // addresses live in that thread's frame through
                        // the call.
                        unsafe { (block.add(1).read() as usize as *mut libc::c_int).write(held) };
                    }
                }
                libc::SYS_ioctl if notice.data.args[0] == named_by => match identity {
                    Identity::Other => {
                        let named = notice.data.args[2] as usize as *mut u32;
                        // SAFETY: the case's thread stays in its `ioctl`
                        // until the answer, and the call's third argument
                        // addresses the 64 bytes of a `pidfd_info` in its
                        // frame, whose process ID and thread-group ID are
                        // the `u32` words 4 and 5.
                        unsafe {
                            named.cast::<u64>().write(1);
                            named.add(4).write(other);
                            named.add(5).write(other);
                        }
                        return Ok(Some(value(0)));
                    }
                    Identity::Released => return Ok(Some(failure(libc::ESRCH))),
                    Identity::Reaped => return Ok(Some(failure(libc::EINVAL))),
                    Identity::Closed | Identity::Taken => {}
                },
                libc::SYS_ioctl => {}
                libc::SYS_read if armed => {
                    if !std::mem::replace(&mut ended, true) {
                        let mut supervised = supervisor.lock().unwrap();
                        let crashed = if identity == Identity::Reaped {
                            supervised.as_mut().is_some_and(|supervised| {
                                let child = supervised.child();
                                let status = child.kill().and_then(|()| child.wait());
                                status.is_ok_and(|status| status.signal() == Some(libc::SIGKILL))
                            })
                        } else {
                            let outcome = supervised.take().map(ExactChild::kill);
                            matches!(
                                outcome,
                                Some(Outcome::Crashed {
                                    signal: libc::SIGKILL,
                                    ..
                                })
                            )
                        };
                        *killing.lock().unwrap() = Some(crashed);
                        if identity == Identity::Taken {
                            let null = fs::File::open("/dev/null").map_err(|error| {
                                format!("the case opens no `/dev/null`: {error}")
                            })?;
                            // SAFETY: the other supervisor freed `held`. If
                            // opening `/dev/null` reused `held`, `dup2`
                            // leaves `held` unchanged; otherwise, `dup2`
                            // installs `/dev/null` at the vacant `held`.
                            let placed = unsafe { libc::dup2(null.as_raw_fd(), held) };
                            if placed != held {
                                return Err(format!("the case places no file at number {held}"));
                            }
                            if null.as_raw_fd() == held {
                                let _ = null.into_raw_fd();
                            }
                        }
                    }
                    if let Some(id) = writing.take() {
                        let mut released = libc::seccomp_notif_resp { id, ..continued() };
                        sent(listener, &mut released)?;
                    }
                }
                libc::SYS_read | libc::SYS_write => {}
                call => return Err(format!("the listener reports call {call}")),
            }
            Ok(Some(continued()))
        };
        let attended = serving(id, || listener(&mut filter), serve);
        let unwritten = ExactChild::spawn(CONTROL, &[(SCENARIO, OsStr::new("pass"))])
            .unwrap_or_else(|error| panic!("a start whose descriptor word stands fails: {error}"))
            .finish(Instant::now() + DEADLINE);
        assert!(
            credited(CONTROL, &unwritten),
            "a start whose descriptor word stands is not credited: {unwritten:?}"
        );
        rewrites.store(true, Ordering::SeqCst);
        if refused_poll {
            let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
            answered(POLLS, refusal);
            // SAFETY: `ppoll` takes a null array beside a count of 0.
            let polled = unsafe { raw(libc::SYS_ppoll, [0; 6]) };
            assert_eq!(
                (polled, io::Error::last_os_error().raw_os_error()),
                (-1, Some(libc::EPERM)),
                "premise: the filter refuses the case's `ppoll`"
            );
        }
        let started = ExactChild::spawn(CONTROL, &[(SCENARIO, OsStr::new("pass"))]);
        assert_eq!(attended.ended(), Ok(()));
        let Err(error) = started else {
            panic!("a start owns descriptor {held}, which another supervisor owns");
        };
        let told = error.to_string();
        let created = told
            .strip_prefix("the creation of child ")
            .and_then(|told| told.split(' ').next())
            .and_then(|pid| pid.parse::<libc::pid_t>().ok())
            .unwrap_or_else(|| panic!("the error names no created child: {told}"));
        assert_eq!(
            (signals_sent(), unreaped()),
            (before.1, before.2),
            "the refused start sent a signal or kept a child in the list: {told}"
        );
        let refusal = |told: &str, errno: libc::c_int| {
            let error = io::Error::from_raw_os_error(errno);
            format!("{told}: {error}")
        };
        let unnamed = "which names no process";
        let unwaited = "through which a second wait finds no child";
        let names = match identity {
            Identity::Other => format!("which names process {other} of thread group {other}"),
            Identity::Released => refusal(unnamed, libc::ESRCH),
            Identity::Closed => refusal(unnamed, libc::EBADF),
            Identity::Taken => refusal(unwaited, libc::EBADF),
            Identity::Reaped => refusal(unwaited, libc::ECHILD),
        };
        assert_eq!(
            (error.kind(), told),
            (
                io::ErrorKind::InvalidData,
                format!("the creation of child {created} wrote the descriptor {held}, {names}")
            )
        );
        let after = open_descriptors();
        let left: Vec<RawFd> = after.difference(&before.0).copied().collect();
        let [written] = left[..] else {
            panic!("the refused start left the descriptors {left:?} open");
        };
        let closed: BTreeSet<RawFd> = before.0.difference(&after).copied().collect();
        let others: BTreeSet<RawFd> = before.0.difference(&alone).copied().collect();
        let stand = match identity {
            Identity::Other | Identity::Released => closed.is_empty(),
            Identity::Closed => closed == others,
            Identity::Taken => closed.len() + 1 == others.len() && !closed.contains(&held),
            Identity::Reaped => !closed.contains(&held),
        };
        assert!(
            closed.is_subset(&others) && stand,
            "the refused start closed a descriptor, or the other supervisor's descriptors \
             {others:?} stand otherwise than the row sets them: {closed:?} are closed"
        );
        names_process(written, created);
        if identity == Identity::Taken {
            let names = fs::read_link(format!("/proc/thread-self/fd/{held}"));
            assert!(
                names
                    .as_ref()
                    .is_ok_and(|names| names.as_os_str() == "/dev/null"),
                "the file at number {held} names {names:?}"
            );
            // SAFETY: if opening `/dev/null` reused `held`, `into_raw_fd`
            // released that number to the case. Otherwise `dup2` created a
            // separately owned descriptor at `held`. The new `OwnedFd`
            // takes ownership of `held` in either case.
            drop(unsafe { OwnedFd::from_raw_fd(held) });
        }
        let crashed = killed.lock().unwrap().take();
        let supervised = stalled.lock().unwrap().take();
        let crashed = crashed.unwrap_or_else(|| {
            let outcome = supervised.map(ExactChild::kill);
            matches!(
                outcome,
                Some(Outcome::Crashed {
                    signal: libc::SIGKILL,
                    ..
                })
            )
        });
        assert!(
            crashed,
            "the other supervisor's child ends otherwise than by its supervisor's `SIGKILL`"
        );
        // SAFETY: `written` names the process descriptor that the kernel
        // wrote for the creation and that the refused start left unowned,
        // and this value alone owns it.
        let written = unsafe { OwnedFd::from_raw_fd(written) };
        send(written.as_fd(), libc::SIGKILL).expect("premise: the case kills the created child");
        let mut left = Unreaped {
            case: id,
            pid: created,
            status: None,
        };
        let reaped = left.reap();
        assert!(
            reaped.is_ok(),
            "premise: the case reaps the created child: {reaped:?}"
        );
    });
}

#[test]
fn a_start_owns_no_descriptor_that_names_another_child_than_the_reporting_one() {
    misnamed_start(
        "child::tests::a_start_owns_no_descriptor_that_names_another_child_than_the_reporting_one",
        false,
        Identity::Other,
    );
}

#[test]
fn a_start_whose_first_poll_is_refused_owns_no_descriptor_that_names_another_child() {
    misnamed_start(
        "child::tests::a_start_whose_first_poll_is_refused_owns_no_descriptor_that_names_another_child",
        true,
        Identity::Other,
    );
}

#[test]
fn a_start_owns_no_descriptor_whose_identity_request_returns_no_such_process() {
    misnamed_start(
        "child::tests::a_start_owns_no_descriptor_whose_identity_request_returns_no_such_process",
        false,
        Identity::Released,
    );
}

#[test]
fn a_start_whose_first_poll_is_refused_owns_no_descriptor_whose_identity_request_returns_no_such_process()
 {
    misnamed_start(
        "child::tests::a_start_whose_first_poll_is_refused_owns_no_descriptor_whose_identity_request_returns_no_such_process",
        true,
        Identity::Released,
    );
}

#[test]
fn a_start_whose_first_poll_is_refused_owns_no_descriptor_that_its_owner_closed_behind_the_creation()
 {
    misnamed_start(
        "child::tests::a_start_whose_first_poll_is_refused_owns_no_descriptor_that_its_owner_closed_behind_the_creation",
        true,
        Identity::Closed,
    );
}

#[test]
fn a_start_whose_first_poll_is_refused_owns_no_descriptor_whose_number_another_file_took_behind_the_creation()
 {
    misnamed_start(
        "child::tests::a_start_whose_first_poll_is_refused_owns_no_descriptor_whose_number_another_file_took_behind_the_creation",
        true,
        Identity::Taken,
    );
}

#[test]
fn a_start_whose_first_poll_is_refused_owns_no_descriptor_whose_child_its_owner_reaped_behind_the_creation()
 {
    misnamed_start(
        "child::tests::a_start_whose_first_poll_is_refused_owns_no_descriptor_whose_child_its_owner_reaped_behind_the_creation",
        true,
        Identity::Reaped,
    );
}

#[cfg(target_env = "gnu")]
unsafe extern "C" {
    fn __libc_allocate_rtsig(high: libc::c_int) -> libc::c_int;
}

#[cfg(target_env = "gnu")]
#[test]
fn a_launchs_program_starts_with_an_allocated_real_time_signal_at_its_default() {
    let id =
        "child::tests::a_launchs_program_starts_with_an_allocated_real_time_signal_at_its_default";
    run(id, DEADLINE, || {
        let lowest = libc::SIGRTMIN();
        // SAFETY: glibc accepts a nonzero argument to request the lowest
        // available real-time signal.
        let allocated = unsafe { __libc_allocate_rtsig(1) };
        assert_eq!(
            (allocated, libc::SIGRTMIN()),
            (lowest, lowest + 1),
            "premise: glibc gives its lowest real-time signal and moves `SIGRTMIN` up"
        );
        let mut launch = Launch::of("sh");
        launch.args(["-c", "grep -E '^SigIgn:' /proc/self/status"]);
        let output = output_of(&mut launch);
        let ignored = output
            .strip_prefix("SigIgn:\t")
            .and_then(|word| u64::from_str_radix(word.trim_end(), 16).ok())
            .unwrap_or_else(|| panic!("premise: the program prints its ignored signals: {output}"));
        let bit = |signal: libc::c_int| 1_u64 << (signal - 1);
        assert_eq!(
            ignored & (bit(32) | bit(33) | bit(allocated)),
            bit(32) | bit(33),
            "the program ignores other signals than glibc's reserved two: {output}"
        );
    });
}

fn unnamed(id: &'static str, verdict: u32, answers: (libc::c_long, Option<i32>)) {
    run(id, DEADLINE, || {
        answered_where(libc::SYS_ioctl, 1, NAMES, verdict);
        // SAFETY: The seccomp filter returns `verdict` before `ioctl` can
        // access the null argument for `NAMES`.
        let answer = unsafe { raw(libc::SYS_ioctl, [0, NAMES as Word, 0, 0, 0, 0]) };
        let errno = io::Error::last_os_error().raw_os_error();
        assert_eq!(
            (answer, errno.filter(|_| answer < 0)),
            answers,
            "premise: the filter answers the identity request"
        );
        let mut launched = Launch::of("true")
            .spawn()
            .unwrap_or_else(|error| panic!("a launch refuses the child that reported: {error}"));
        let status = launched
            .wait()
            .expect("the launch owns no descriptor of its child");
        assert!(status.success(), "{status}");
        assert!(childless(), "the launch left its child unreaped");
    });
}

#[test]
fn a_finish_whose_wait_writes_nothing_keeps_its_child() {
    let id = "child::tests::a_finish_whose_wait_writes_nothing_keeps_its_child";
    run(id, DEADLINE, || {
        let stalled = control("stall");
        let (pid, number) = (stalled.id(), descriptor(&stalled).as_raw_fd());
        let sent = signals_sent();
        answered(&[libc::SYS_waitid], libc::SECCOMP_RET_ERRNO);
        let finished = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            stalled.finish(Instant::now() + DEADLINE)
        }));
        let told = finished
            .err()
            .and_then(|payload| payload.downcast_ref::<String>().cloned());
        assert_eq!(
            told,
            Some(format!(
                "wait for child {pid}: `waitid` returned 0 and wrote no state"
            ))
        );
        assert_eq!(signals_sent(), sent, "the failed finish sent a signal");
        let kept = UNREAPED.lock().unwrap().pop();
        let kept = kept.expect("the finish dropped the child whose wait wrote nothing");
        assert_eq!(
            (kept.id(), kept.descriptor().as_raw_fd()),
            (pid, number),
            "the list holds another child or another descriptor"
        );
        assert!(
            state_of(pid).is_some_and(|state| state != 'Z'),
            "premise: the child still runs behind the failed finish"
        );
        kept.kill().expect("premise: the case kills the kept child");
        let mut killed = Unreaped {
            case: id,
            pid: libc::pid_t::try_from(pid).unwrap(),
            status: None,
        };
        let status = killed
            .reap()
            .unwrap_or_else(|outstanding| panic!("{outstanding}"));
        assert!(
            libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGKILL,
            "the case's `SIGKILL` did not end child {pid}: wait status {status:#x}"
        );
    });
}

fn on_the_descriptor(number: RawFd) -> Vec<libc::sock_filter> {
    let word = u32::try_from(number).unwrap();
    reporting(&[
        (libc::SYS_pidfd_send_signal, &[Arg::Low { index: 0, word }]),
        (libc::SYS_waitid, &[Arg::Low { index: 1, word }]),
    ])
}

#[test]
fn a_finish_whose_waits_behind_an_accepted_kill_write_nothing_keeps_its_child() {
    let id =
        "child::tests::a_finish_whose_waits_behind_an_accepted_kill_write_nothing_keeps_its_child";
    run(id, DEADLINE, || {
        let stalled = control("stall");
        let (pid, number) = (stalled.id(), descriptor(&stalled).as_raw_fd());
        let (killed, answering) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(true)),
        );
        let (seen, nothing) = (Arc::clone(&killed), Arc::clone(&answering));
        let attended = attending(
            id,
            listener(&mut on_the_descriptor(number)),
            move |notice| {
                if libc::c_long::from(notice.data.nr) == libc::SYS_pidfd_send_signal {
                    seen.store(true, Ordering::SeqCst);
                    return Ok(continued());
                }
                let empty = seen.load(Ordering::SeqCst) && nothing.load(Ordering::SeqCst);
                Ok(if empty { value(0) } else { continued() })
            },
        );
        let sent = signals_sent();
        let took = Cleanup::Finish.ends(stalled);
        assert!(took < GRACE + Duration::from_secs(2), "{took:?}");
        assert!(
            killed.load(Ordering::SeqCst),
            "premise: the finish sent its kill"
        );
        assert_eq!(signals_sent() - sent, 1);
        let listed = UNREAPED
            .lock()
            .unwrap()
            .first()
            .map(|kept| (kept.id(), kept.descriptor().as_raw_fd()));
        assert_eq!((unreaped(), listed), (1, Some((pid, number))));
        exits(pid);
        answering.store(false, Ordering::SeqCst);
        reap_unreaped(None);
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(
            (unreaped(), state_of(pid)),
            (0, None),
            "a later sweep leaves child {pid}"
        );
    });
}

/// A released control child that has ended and that no wait has reaped,
/// its ID, and a listener on its process descriptor with the count of the
/// waits it saw. The listener answers the first `waitid` through the
/// descriptor as a wait that found the child running, with 0 and the
/// signal number 0 in its record, answers the second with `second`, and
/// lets every later call through the descriptor run: a wait made ahead of
/// the child's end, with the supervising thread held behind it. The child
/// starts held, so it still runs at its start's own first wait, whose
/// status a finish would else return with no call.
fn ended_behind_a_wait_that_found_it_running(
    id: &str,
    second: libc::seccomp_notif_resp,
) -> (ExactChild, u32, Attended, Arc<AtomicUsize>) {
    let child = ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, OsStr::new("release"))])
        .unwrap_or_else(|error| panic!("premise: the case starts a held child: {error}"));
    drop(HELD.take().expect("the start made the child's pipe"));
    let (pid, number) = (child.id(), descriptor(&child).as_raw_fd());
    exits(pid);
    let waits = Arc::new(AtomicUsize::new(0));
    let waited = Arc::clone(&waits);
    let attended = attending(
        id,
        listener(&mut on_the_descriptor(number)),
        move |notice| {
            if libc::c_long::from(notice.data.nr) != libc::SYS_waitid {
                return Ok(continued());
            }
            Ok(match waited.fetch_add(1, Ordering::SeqCst) {
                0 => {
                    let signal = notice.data.args[2] as usize as *mut libc::c_int;
                    // SAFETY: the filter reports a `waitid`, whose third
                    // argument addresses a `siginfo_t` that begins with its
                    // signal number. The call is the case's thread's, which
                    // stays in it until the answer, and the record lives in
                    // that thread's frame through the call.
                    unsafe { signal.write(0) };
                    value(0)
                }
                1 => second,
                _ => continued(),
            })
        },
    );
    (child, pid, attended, waits)
}

/// `finish` gives a child up at its deadline only behind one more wait,
/// and takes the status that wait finds: a child that ended ahead of its
/// deadline, while the supervising thread was held between a wait and the
/// reading of the clock, is credited. The child here has ended, the
/// listener answers the finish's first wait as a child that still runs,
/// and the deadline is the instant of the call, so the reading behind that
/// wait finds it reached. The finish credits the child behind two waits,
/// sends no signal and leaves no process. A finish that killed at the
/// passed deadline with no further wait reports this child as stalled, and
/// so does one that makes the further wait and drops its status. A stall
/// of this thread ahead of the finish's second wait only moves the reading
/// further behind the deadline, so the case rests on no schedule up to
/// that wait; behind it the credit needs the child's lines inside the
/// drain's bound, as each credited case of this module does.
#[test]
fn a_child_that_ended_ahead_of_its_deadline_is_credited_behind_a_wait_that_found_it_running() {
    let id = "child::tests::a_child_that_ended_ahead_of_its_deadline_is_credited_behind_a_wait_that_found_it_running";
    run(id, DEADLINE, || {
        let (child, pid, attended, waits) =
            ended_behind_a_wait_that_found_it_running(id, continued());
        let sent = signals_sent();
        let outcome = child.finish(Instant::now());
        assert!(credited(CONTROL, &outcome), "{outcome:?}");
        assert_eq!(
            signals_sent(),
            sent,
            "the finish sent a signal to a child that had ended"
        );
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(
            waits.load(Ordering::SeqCst),
            2,
            "the finish's waits: the one answered as a child that runs, and the one behind the passed deadline"
        );
        assert_eq!(state_of(pid), None, "the finish left child {pid} unreaped");
    });
}

/// `finish` takes the error of the wait it makes behind a deadline that
/// has passed as it takes each other wait's: it panics with that error,
/// sends the child no signal and keeps the child, which a later sweep
/// reaps. The child and the listener are those of the case above, and the
/// listener answers the finish's second wait, the one behind the passed
/// deadline, with `EIO`. A finish that killed at the passed deadline with
/// no further wait sends its signal and returns an outcome with no panic,
/// and so does one that makes the further wait and drops its error.
#[test]
fn a_finish_whose_wait_behind_a_passed_deadline_fails_panics_with_its_error_and_sends_no_signal() {
    let id = "child::tests::a_finish_whose_wait_behind_a_passed_deadline_fails_panics_with_its_error_and_sends_no_signal";
    run(id, DEADLINE, || {
        let (child, pid, attended, waits) =
            ended_behind_a_wait_that_found_it_running(id, failure(libc::EIO));
        let sent = signals_sent();
        let finished = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            child.finish(Instant::now())
        }));
        let told = finished
            .err()
            .and_then(|payload| payload.downcast_ref::<String>().cloned());
        let eio = io::Error::from_raw_os_error(libc::EIO);
        assert_eq!(told, Some(format!("wait for child {pid}: {eio}")));
        assert_eq!(signals_sent(), sent, "the failed finish sent a signal");
        assert_eq!(
            (unreaped(), waits.load(Ordering::SeqCst)),
            (1, 2),
            "the finish dropped the child whose wait failed, or made another count of waits than two"
        );
        reap_unreaped(None);
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(
            (unreaped(), state_of(pid)),
            (0, None),
            "a later sweep leaves child {pid}"
        );
    });
}

/// `Cleanup` selects the call that ends a case's supervisor.
enum Cleanup {
    Finish,
    Drop,
}

impl Cleanup {
    /// `ends` returns the time spent ending `child`'s supervisor. For
    /// `Cleanup::Finish`, it also checks that `finish` returned
    /// [`Outcome::Unreaped`].
    fn ends(self, child: ExactChild) -> Duration {
        let began = Instant::now();
        match self {
            Self::Finish => {
                let outcome = child.finish(began);
                let took = began.elapsed();
                let told = format!("{outcome:?}");
                assert!(
                    matches!(outcome, Outcome::Unreaped { .. }),
                    "{}",
                    told.lines().next().unwrap_or_default()
                );
                took
            }
            Self::Drop => {
                drop(child);
                began.elapsed()
            }
        }
    }
}

/// The listener replies 0 to the cleanup's `SIGKILL` while the child keeps
/// running, and holds the next wait for `hold`. The first wait can outlast
/// [`GRACE`] because the cleanup checks the deadline after the wait
/// returns. The cleanup leaves the running child in `UNREAPED`, and a
/// later sweep reaps the child after it exits.
fn stands_past_the_grace(id: &'static str, cleanup: Cleanup, hold: Duration) {
    run(id, DEADLINE, move || {
        let mut child =
            ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, OsStr::new("silent"))])
                .unwrap_or_else(|error| panic!("premise: the case starts a held child: {error}"));
        let release = HELD.take().expect("the start made the child's pipe");
        let until = Instant::now() + REAP;
        let silencing =
            std::iter::from_fn(|| child.next_report(until)).find(|line| line == "silencing");
        assert!(silencing.is_some(), "premise: the child closes its pipes");
        let (pid, number) = (child.id(), descriptor(&child).as_raw_fd());
        let kill = u64::try_from(libc::SIGKILL).unwrap();
        let waits = Arc::new(AtomicUsize::new(0));
        let waited = Arc::clone(&waits);
        let mut killed = false;
        let attended = attending(
            id,
            listener(&mut on_the_descriptor(number)),
            move |notice| {
                if libc::c_long::from(notice.data.nr) == libc::SYS_pidfd_send_signal {
                    killed |= notice.data.args[1] == kill;
                    return Ok(if killed { value(0) } else { continued() });
                }
                if killed && waited.fetch_add(1, Ordering::SeqCst) == 0 {
                    std::thread::sleep(hold);
                }
                Ok(continued())
            },
        );
        let sent = signals_sent();
        let took = cleanup.ends(child);
        let waits = waits.load(Ordering::SeqCst);
        let least = hold.max(GRACE);
        assert!(
            took >= least && took < least + Duration::from_secs(2),
            "{took:?}"
        );
        assert!(
            if hold > GRACE { waits == 1 } else { waits > 1 },
            "the cleanup made {waits} waits behind its kill"
        );
        assert_eq!(signals_sent() - sent, 1);
        let listed = UNREAPED.lock().unwrap().first().map(Launched::id);
        assert_eq!((unreaped(), listed), (1, Some(pid)));
        assert!(
            state_of(pid).is_some_and(|state| state != 'Z'),
            "premise: the listener's answer delivered no kill to child {pid}"
        );
        drop(release);
        exits(pid);
        reap_unreaped(None);
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(
            (unreaped(), state_of(pid)),
            (0, None),
            "a later sweep leaves child {pid}"
        );
    });
}

#[test]
fn a_finish_whose_accepted_kill_leaves_its_child_running_past_the_grace_keeps_it() {
    stands_past_the_grace(
        "child::tests::a_finish_whose_accepted_kill_leaves_its_child_running_past_the_grace_keeps_it",
        Cleanup::Finish,
        GRACE + Duration::from_millis(500),
    );
}

#[test]
fn a_drop_whose_accepted_kill_leaves_its_child_running_past_the_grace_keeps_it() {
    stands_past_the_grace(
        "child::tests::a_drop_whose_accepted_kill_leaves_its_child_running_past_the_grace_keeps_it",
        Cleanup::Drop,
        GRACE + Duration::from_millis(500),
    );
}

#[test]
fn a_finish_polls_through_the_grace_for_the_child_its_accepted_kill_leaves_running() {
    stands_past_the_grace(
        "child::tests::a_finish_polls_through_the_grace_for_the_child_its_accepted_kill_leaves_running",
        Cleanup::Finish,
        Duration::ZERO,
    );
}

#[test]
fn a_drop_polls_through_the_grace_for_the_child_its_accepted_kill_leaves_running() {
    stands_past_the_grace(
        "child::tests::a_drop_polls_through_the_grace_for_the_child_its_accepted_kill_leaves_running",
        Cleanup::Drop,
        Duration::ZERO,
    );
}

/// The listener passes the cleanup's `SIGKILL` to the kernel and fails the
/// next wait with `EIO`. The cleanup returns within [`GRACE`] and leaves
/// the child in `UNREAPED` for later reaping.
fn fails_its_first_wait(id: &'static str, cleanup: Cleanup) {
    run(id, DEADLINE, move || {
        let stalled = control("stall");
        let (pid, number) = (stalled.id(), descriptor(&stalled).as_raw_fd());
        let waits = Arc::new(AtomicUsize::new(0));
        let waited = Arc::clone(&waits);
        let mut killed = false;
        let attended = attending(
            id,
            listener(&mut on_the_descriptor(number)),
            move |notice| {
                if libc::c_long::from(notice.data.nr) == libc::SYS_pidfd_send_signal {
                    killed = true;
                    return Ok(continued());
                }
                if killed && waited.fetch_add(1, Ordering::SeqCst) == 0 {
                    std::thread::sleep(Duration::from_millis(200));
                    return Ok(failure(libc::EIO));
                }
                Ok(continued())
            },
        );
        let sent = signals_sent();
        let took = cleanup.ends(stalled);
        assert!(took < GRACE, "{took:?}");
        assert_eq!(
            waits.load(Ordering::SeqCst),
            1,
            "the cleanup waited again behind its failed wait"
        );
        assert_eq!(signals_sent() - sent, 1);
        let listed = UNREAPED
            .lock()
            .unwrap()
            .first()
            .map(|kept| (kept.id(), kept.descriptor().as_raw_fd()));
        assert_eq!((unreaped(), listed), (1, Some((pid, number))));
        exits(pid);
        reap_unreaped(None);
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(
            (unreaped(), state_of(pid)),
            (0, None),
            "a later sweep leaves child {pid}"
        );
    });
}

#[test]
fn a_finish_whose_first_wait_behind_an_accepted_kill_fails_keeps_its_child() {
    fails_its_first_wait(
        "child::tests::a_finish_whose_first_wait_behind_an_accepted_kill_fails_keeps_its_child",
        Cleanup::Finish,
    );
}

#[test]
fn a_drop_whose_first_wait_behind_an_accepted_kill_fails_keeps_its_child() {
    fails_its_first_wait(
        "child::tests::a_drop_whose_first_wait_behind_an_accepted_kill_fails_keeps_its_child",
        Cleanup::Drop,
    );
}

#[test]
fn a_finish_waits_no_more_once_its_sleep_behind_an_accepted_kill_ends_past_the_grace() {
    let id = "child::tests::a_finish_waits_no_more_once_its_sleep_behind_an_accepted_kill_ends_past_the_grace";
    run(id, DEADLINE, || {
        let mut child =
            ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, OsStr::new("silent"))])
                .unwrap_or_else(|error| panic!("premise: the case starts a held child: {error}"));
        let release = HELD.take().expect("the start made the child's pipe");
        let until = Instant::now() + REAP;
        let silencing =
            std::iter::from_fn(|| child.next_report(until)).find(|line| line == "silencing");
        assert!(silencing.is_some(), "premise: the child closes its pipes");
        let (pid, number) = (child.id(), descriptor(&child).as_raw_fd());
        let word = u32::try_from(number).unwrap();
        let this = caller().cast_unsigned();
        let filter = reporting(&[
            (libc::SYS_pidfd_send_signal, &[Arg::Low { index: 0, word }]),
            (libc::SYS_waitid, &[Arg::Low { index: 1, word }]),
            (libc::SYS_clock_nanosleep, &[]),
        ]);
        let hold = GRACE + Duration::from_millis(500);
        let kill = u64::try_from(libc::SIGKILL).unwrap();
        let waits = Arc::new(AtomicUsize::new(0));
        let waited = Arc::clone(&waits);
        let (mut killed, mut slept, mut release) = (false, false, Some(release));
        let attended = attending_after(id, filter, move |notice| {
            let call = libc::c_long::from(notice.data.nr);
            if call == libc::SYS_pidfd_send_signal {
                killed |= notice.data.args[1] == kill;
                return Ok(if killed { value(0) } else { continued() });
            }
            if !killed {
                return Ok(continued());
            }
            if call == libc::SYS_waitid {
                waited.fetch_add(1, Ordering::SeqCst);
            } else if notice.pid == this && !std::mem::replace(&mut slept, true) {
                let at = Instant::now();
                drop(release.take());
                exits(pid);
                std::thread::sleep(hold.saturating_sub(at.elapsed()));
            }
            Ok(continued())
        });
        let sent = signals_sent();
        let took = Cleanup::Finish.ends(child);
        assert_eq!(
            waits.load(Ordering::SeqCst),
            1,
            "the finish waited behind a sleep that ended past the grace"
        );
        assert!(
            took >= hold && took < hold + Duration::from_secs(2),
            "{took:?}"
        );
        assert_eq!(signals_sent() - sent, 1);
        let listed = UNREAPED.lock().unwrap().first().map(Launched::id);
        assert_eq!((unreaped(), listed), (1, Some(pid)));
        reap_unreaped(None);
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(
            (unreaped(), state_of(pid)),
            (0, None),
            "a later sweep leaves child {pid}"
        );
    });
}

#[test]
fn a_kill_whose_wait_writes_nothing_keeps_its_child() {
    let id = "child::tests::a_kill_whose_wait_writes_nothing_keeps_its_child";
    run(id, DEADLINE, || {
        let stalled = control("stall");
        let (pid, number) = (stalled.id(), descriptor(&stalled).as_raw_fd());
        let killer = std::thread::spawn(move || {
            answered(&[libc::SYS_waitid], libc::SECCOMP_RET_ERRNO);
            let killed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| stalled.kill()));
            killed
                .err()
                .and_then(|payload| payload.downcast_ref::<String>().cloned())
        });
        let told = killer.join().expect("premise: the killer's thread returns");
        let written = "`waitid` returned 0 and wrote no state";
        assert_eq!(told, Some(format!("wait for child {pid}: {written}")));
        let kept = UNREAPED.lock().unwrap().pop();
        let mut kept = kept.expect("the kill dropped the child whose wait wrote nothing");
        assert_eq!((kept.id(), kept.descriptor().as_raw_fd()), (pid, number));
        let status = kept
            .wait()
            .expect("premise: the case's thread waits for the kept child");
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
    });
}

#[test]
fn a_launch_whose_identity_request_is_refused_owns_the_child_that_reported() {
    unnamed(
        "child::tests::a_launch_whose_identity_request_is_refused_owns_the_child_that_reported",
        libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap(),
        (-1, Some(libc::EPERM)),
    );
}

#[test]
fn a_launch_whose_identity_request_writes_nothing_owns_the_child_that_reported() {
    unnamed(
        "child::tests::a_launch_whose_identity_request_writes_nothing_owns_the_child_that_reported",
        libc::SECCOMP_RET_ERRNO,
        (0, None),
    );
}

#[test]
fn a_launch_that_hands_its_child_over_waits_for_no_listed_child() {
    let id = "child::tests::a_launch_that_hands_its_child_over_waits_for_no_listed_child";
    run(id, DEADLINE, || {
        let (input, hold) = io::pipe().expect("premise: the case makes a pipe");
        let mut older = Launch::of("cat");
        older.stdin(input);
        let older = older.spawn().expect("premise: the case launches `cat`");
        let (pid, number) = (older.id(), older.descriptor().as_raw_fd());
        assert!(
            reap_unreaped(Some(older)),
            "premise: the list keeps a running child"
        );
        let listed = u64::try_from(number).unwrap();
        let polling = u32::try_from(libc::WEXITED | libc::WNOHANG).unwrap();
        let mut filter = reporting(&[
            (
                libc::SYS_waitid,
                &[Arg::Low {
                    index: 1,
                    word: u32::try_from(number).unwrap(),
                }],
            ),
            (
                libc::SYS_waitid,
                &[Arg::Low {
                    index: 3,
                    word: polling,
                }],
            ),
        ]);
        let stall = Duration::from_secs(2);
        let launching = Arc::new(AtomicBool::new(true));
        let stalls = Arc::clone(&launching);
        let attended = attending(id, listener(&mut filter), move |notice| {
            let launching = stalls.load(Ordering::SeqCst);
            if notice.data.args[1] != listed {
                return Ok(if launching {
                    failure(libc::EPERM)
                } else {
                    continued()
                });
            }
            if launching {
                std::thread::sleep(stall);
            }
            Ok(continued())
        });
        let began = Instant::now();
        let refused = refusal(&mut Launch::of("/kept-threads/no/such/program"));
        let took = began.elapsed();
        launching.store(false, Ordering::SeqCst);
        assert_eq!(refused, os(libc::ENOENT));
        assert!(
            took < stall / 2,
            "a launch waited {took:?} behind the wait for a child of an earlier start"
        );
        assert_eq!(unreaped(), 2, "the launch's handoff polled a child");
        drop(hold);
        exits(pid);
        let until = Instant::now() + REAP;
        while unreaped() > 0 {
            assert!(
                Instant::now() < until,
                "premise: both listed children exit inside {REAP:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
            reap_unreaped(None);
        }
        assert_eq!(attended.ended(), Ok(()));
        assert!(childless(), "a later sweep leaves a listed child unreaped");
    });
}

/// One below the lowest result that the kernel's ABI reads as a negated
/// error number.
const BELOW_ERRORS: i64 = -4096;

const UNDECODED_CALL: &str = "a call returned a negative result outside the kernel's error numbers";

/// A listener answers each reported `call` of the launch's child with
/// [`BELOW_ERRORS`], and the launch starts with an `errno` of 0, which the
/// child copies.
fn undecoded_in_the_child(id: &'static str, call: libc::c_long, words: &'static [Arg]) {
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent());
        let this = caller().cast_unsigned();
        let mut filter = reporting(&[(call, words)]);
        let attended = attending(id, listener(&mut filter), move |notice| {
            Ok(if notice.pid == this {
                continued()
            } else {
                value(BELOW_ERRORS)
            })
        });
        // SAFETY: `__errno_location` returns the address of the calling
        // thread's `errno`, which lives as long as the thread.
        unsafe { *libc::__errno_location() = 0 };
        let launched = Launch::of("true").spawn();
        let Err(error) = launched else {
            panic!("a launch returns a child whose call {call} returned {BELOW_ERRORS}");
        };
        assert_eq!(
            (error.kind(), error.to_string().as_str()),
            (io::ErrorKind::InvalidData, UNDECODED_CALL)
        );
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!((open_descriptors(), signals_sent()), before, "{error}");
        assert!(childless(), "a launch left the child whose setup failed");
    });
}

#[test]
fn a_child_whose_signal_query_returns_a_value_below_the_error_numbers_executes_nothing() {
    undecoded_in_the_child(
        "child::tests::a_child_whose_signal_query_returns_a_value_below_the_error_numbers_executes_nothing",
        libc::SYS_rt_sigaction,
        &[],
    );
}

#[test]
fn a_child_whose_mask_call_returns_a_value_below_the_error_numbers_executes_nothing() {
    undecoded_in_the_child(
        "child::tests::a_child_whose_mask_call_returns_a_value_below_the_error_numbers_executes_nothing",
        libc::SYS_rt_sigprocmask,
        &MASK_WITH_A_FORMER_SET,
    );
}

#[test]
fn a_launchers_call_that_returns_a_value_below_the_error_numbers_fails_with_its_own_error() {
    let id = "child::tests::a_launchers_call_that_returns_a_value_below_the_error_numbers_fails_with_its_own_error";
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent());
        let mut filter = reporting(&[
            (
                libc::SYS_clone3,
                &[Arg::Low {
                    index: 1,
                    word: u32::try_from(CREATION_BLOCK).unwrap(),
                }],
            ),
            (libc::SYS_pidfd_send_signal, &[]),
            (libc::SYS_pipe2, &[]),
        ]);
        let piping = Arc::new(AtomicBool::new(false));
        let pipes = Arc::clone(&piping);
        let last = u64::try_from(libc::SIGUSR1).unwrap();
        let attended = attending(id, listener(&mut filter), move |notice| {
            let call = libc::c_long::from(notice.data.nr);
            Ok(
                if call == libc::SYS_pipe2 && !pipes.load(Ordering::SeqCst) {
                    continued()
                } else if call == libc::SYS_pidfd_send_signal && notice.data.args[1] == last {
                    failure(4095)
                } else {
                    value(BELOW_ERRORS)
                },
            )
        });
        let stale = || {
            // SAFETY: `__errno_location` returns the address of the calling
            // thread's `errno`, which lives as long as the thread.
            unsafe { *libc::__errno_location() = libc::ESRCH };
        };
        let undecoded = (io::ErrorKind::InvalidData, None, UNDECODED_CALL.to_owned());
        let told = |error: io::Error| (error.kind(), error.raw_os_error(), error.to_string());
        stale();
        let created = Launch::of("true").spawn();
        assert_eq!(created.map(|_| ()).map_err(told), Err(undecoded.clone()));
        stale();
        // SAFETY: The child must keep descriptor 0 open for the lifetime of
        // `input`.
        let input = unsafe { BorrowedFd::borrow_raw(0) };
        assert_eq!(send(input, 0).map_err(told), Err(undecoded.clone()));
        piping.store(true, Ordering::SeqCst);
        stale();
        let piped = piped(&mut Vec::new());
        assert_eq!(piped.map(|_| ()).map_err(told), Err(undecoded));
        stale();
        assert_eq!(
            send(input, libc::SIGUSR1).map_err(|error| error.raw_os_error()),
            Err(Some(4095)),
            "a call that fails with the kernel's highest error number"
        );
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!((open_descriptors(), signals_sent()), before);
        assert!(childless(), "the refused launch left a child");
    });
}

/// The child of a launch reports `ENOENT` for its program. The listener
/// holds the first `exit_group` call until `spawn_within` returns or
/// `stall` expires, whichever comes first. The launch waits for the held
/// child up to its bound, sends it `SIGKILL` and reaps it.
#[test]
fn a_launch_kills_at_its_bound_the_child_that_stands_behind_its_setup_error() {
    let id =
        "child::tests::a_launch_kills_at_its_bound_the_child_that_stands_behind_its_setup_error";
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent());
        let stall = Duration::from_secs(4);
        let (returned, returns) = std::sync::mpsc::channel::<()>();
        let mut exits = 0;
        let attended = attending(id, listened(libc::SYS_exit_group), move |_| {
            exits += 1;
            if exits == 1 {
                let _ = returns.recv_timeout(stall);
            }
            Ok(continued())
        });
        let bound = Duration::from_millis(500);
        let began = Instant::now();
        let launched = Launch::of("/kept-threads/no/such/program").spawn_within(bound);
        let took = began.elapsed();
        drop(returned);
        let refused = launched.map(|_| ()).map_err(|error| error.raw_os_error());
        assert_eq!(refused, Err(Some(libc::ENOENT)));
        assert_eq!(attended.ended(), Ok(()));
        let slack = Duration::from_secs(2);
        assert!(
            took >= bound && took < bound + slack,
            "the launch waited {took:?} for the held child that reported its setup's error"
        );
        assert_eq!(
            (open_descriptors(), signals_sent(), unreaped()),
            (before.0, before.1 + 1, 0),
            "the launch sent the held child other than one `SIGKILL`, or kept it"
        );
        assert!(childless(), "the launch left the child it killed unreaped");
    });
}

/// The listener replies with `answer` to the `pidfd_send_signal`
/// notification for `SIGKILL` while it holds the child's `execve`. The
/// launch returns `TimedOut` with the live child in `UNREAPED` for later
/// reaping.
fn stands_behind_a_kill(
    id: &'static str,
    answer: libc::seccomp_notif_resp,
    named: &'static str,
    waited: Duration,
) {
    run(id, DEADLINE, move || {
        let sent = signals_sent();
        let kill = Arg::Low {
            index: 1,
            word: u32::try_from(libc::SIGKILL).unwrap(),
        };
        let calls = [(libc::SYS_pidfd_send_signal, &[kill][..])];
        let (attended, release) = holding(id, &calls, REAP, move |_| Ok(answer));
        let bound = Duration::from_millis(300);
        let began = Instant::now();
        let launched = Launch::of("/bin/sh").spawn_within(bound);
        let took = began.elapsed();
        assert_eq!(
            launched.map(|_| ()).map_err(|error| error.kind()),
            Err(io::ErrorKind::TimedOut)
        );
        let slack = Duration::from_secs(2);
        assert!(
            took >= bound + waited && took < bound + waited + slack,
            "the launch waited {took:?} behind a kill answered with {named}"
        );
        assert_eq!(signals_sent(), sent + 1);
        assert_eq!(
            unreaped(),
            1,
            "the launch dropped the child that stands behind its kill"
        );
        let pid = UNREAPED.lock().unwrap()[0].id();
        assert!(
            state_of(pid).is_some_and(|state| state != 'Z'),
            "premise: the listener holds child {pid}"
        );
        drop(release);
        exits(pid);
        reap_unreaped(None);
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(unreaped(), 0);
        assert!(childless(), "a later start leaves child {pid} unreaped");
    });
}

#[test]
fn a_launch_keeps_the_child_that_stands_behind_a_kill_answered_with_no_such_process() {
    stands_behind_a_kill(
        "child::tests::a_launch_keeps_the_child_that_stands_behind_a_kill_answered_with_no_such_process",
        failure(libc::ESRCH),
        "`ESRCH`",
        Duration::ZERO,
    );
}

#[test]
fn a_launch_keeps_the_child_that_stands_behind_a_kill_answered_with_a_positive_result() {
    stands_behind_a_kill(
        "child::tests::a_launch_keeps_the_child_that_stands_behind_a_kill_answered_with_a_positive_result",
        value(1),
        "the result 1",
        Duration::ZERO,
    );
}

/// A kill that the listener answers with 0, which delivers no signal,
/// leaves the child standing: the launch waits [`GRACE`] for its exit
/// record and retains the live child when [`GRACE`] expires.
#[test]
fn a_launch_keeps_the_child_that_stands_past_the_grace_behind_an_accepted_kill() {
    stands_behind_a_kill(
        "child::tests::a_launch_keeps_the_child_that_stands_past_the_grace_behind_an_accepted_kill",
        value(0),
        "the result 0",
        GRACE,
    );
}

fn holding_the_creation_lock(hold: Duration) -> std::thread::JoinHandle<()> {
    let (held, holds) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let _creating = CREATING.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = held.send(());
        std::thread::sleep(hold);
    });
    let taken = holds.recv_timeout(REAP);
    assert!(taken.is_ok(), "premise: the thread takes the creation lock");
    holder
}

#[test]
fn a_launch_waits_for_the_creation_lock_inside_its_bound() {
    let id = "child::tests::a_launch_waits_for_the_creation_lock_inside_its_bound";
    run(id, DEADLINE, || {
        let (bound, slack) = (Duration::from_millis(200), Duration::from_secs(2));
        let before = (open_descriptors(), signals_sent());
        let holder = holding_the_creation_lock(Duration::from_secs(3));
        let began = Instant::now();
        let held = Launch::of("true").spawn_within(bound);
        let took = began.elapsed();
        let Err(error) = held else {
            panic!("a launch created a child behind a creation lock held past its bound");
        };
        assert_eq!(
            (error.kind(), error.to_string()),
            (
                io::ErrorKind::TimedOut,
                format!(
                    "the creation lock stayed held, and the launch created no child inside \
                     {bound:?}"
                )
            )
        );
        assert!(took >= bound && took < bound + slack, "{took:?}");
        assert_eq!((open_descriptors(), signals_sent()), before, "{error}");
        assert!(
            childless(),
            "the launch behind the held lock created a child"
        );
        holder.join().unwrap();

        let hold = Duration::from_millis(300);
        let began = Instant::now();
        let holder = holding_the_creation_lock(hold);
        let launched = Launch::of("true").spawn_within(Duration::from_secs(10));
        let took = began.elapsed();
        holder.join().unwrap();
        let mut launched =
            launched.expect("a launch fails behind a hold that ends inside its bound");
        assert!(took >= hold, "{took:?}");
        assert!(launched.wait().is_ok_and(|status| status.success()));

        let poisoner = std::thread::spawn(|| {
            let _creating = CREATING.lock().unwrap_or_else(PoisonError::into_inner);
            panic!("the case poisons the creation lock");
        });
        forget_payload::<()>(Err(poisoner
            .join()
            .expect_err("premise: the thread panics")));
        assert!(
            CREATING.is_poisoned(),
            "premise: the creation lock is poisoned"
        );
        let launched = Launch::of("true").spawn_within(Duration::from_secs(10));
        let mut launched = launched.expect("a launch fails behind a poisoned creation lock");
        assert!(launched.wait().is_ok_and(|status| status.success()));
        assert!(childless(), "a launch left its child unreaped");
    });
}

#[test]
fn a_launch_whose_deadline_passes_ahead_of_its_creation_creates_no_child() {
    let id = "child::tests::a_launch_whose_deadline_passes_ahead_of_its_creation_creates_no_child";
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent());
        let mask = blocked_signals();
        let this = caller().cast_unsigned();
        let filter = reporting(&[
            (libc::SYS_pipe2, &[]),
            (libc::SYS_clone3, &[]),
            (
                libc::SYS_rt_sigprocmask,
                &[
                    Arg::Low {
                        index: 0,
                        word: libc::SIG_SETMASK.cast_unsigned(),
                    },
                    Arg::LowDiffers { index: 1, word: 0 },
                ],
            ),
        ]);
        let (bound, slack) = (Duration::from_millis(300), Duration::from_secs(2));
        let hold = bound + Duration::from_millis(300);
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (holding, masking) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let (made, holds, masks) = (
            Arc::clone(&calls),
            Arc::clone(&holding),
            Arc::clone(&masking),
        );
        let attended = attending_after(id, filter, move |notice| {
            if notice.pid == this {
                let call = libc::c_long::from(notice.data.nr);
                made.lock().unwrap().push(call);
                let held = match call {
                    libc::SYS_pipe2 => holds.swap(false, Ordering::SeqCst),
                    libc::SYS_rt_sigprocmask => masks.swap(false, Ordering::SeqCst),
                    _ => false,
                };
                if held {
                    std::thread::sleep(hold);
                }
            }
            Ok(continued())
        });
        let told = |launched: io::Result<Launched>| {
            let error = launched
                .err()
                .expect("a launch past its deadline returns a child");
            (error.kind(), error.to_string())
        };
        let zero = Duration::ZERO;
        assert_eq!(
            told(Launch::of("true").spawn_within(zero)),
            (
                io::ErrorKind::TimedOut,
                format!(
                    "the launch took the creation lock past its deadline, and the launch created \
                     no child inside {zero:?}"
                )
            )
        );
        let made = std::mem::take(&mut *calls.lock().unwrap());
        assert_eq!(made, [], "a launch that took the lock past its deadline");

        holding.store(true, Ordering::SeqCst);
        let began = Instant::now();
        let late = told(Launch::of("true").spawn_within(bound));
        let took = began.elapsed();
        assert_eq!(
            late,
            (
                io::ErrorKind::TimedOut,
                format!(
                    "the deadline passed ahead of the creation, and the launch created no \
                     child inside {bound:?}"
                )
            )
        );
        assert!(took >= hold && took < hold + slack, "{took:?}");
        let made = std::mem::take(&mut *calls.lock().unwrap());
        let pipes = made.iter().filter(|call| **call == libc::SYS_pipe2).count();
        let masks = made
            .iter()
            .filter(|call| **call == libc::SYS_rt_sigprocmask);
        assert!(
            pipes >= 4 && masks.count() == 0 && !made.contains(&libc::SYS_clone3),
            "the calls of a launch whose deadline passed at its pipes: {made:?}"
        );
        assert_eq!(blocked_signals(), mask, "the launch changed its mask");

        masking.store(true, Ordering::SeqCst);
        let began = Instant::now();
        let late = told(Launch::of("true").spawn_within(bound));
        let took = began.elapsed();
        assert_eq!(
            late,
            (
                io::ErrorKind::TimedOut,
                format!(
                    "the deadline passed ahead of the creation, and the launch created no \
                     child inside {bound:?}"
                )
            )
        );
        assert!(took >= hold && took < hold + slack, "{took:?}");
        let made = std::mem::take(&mut *calls.lock().unwrap());
        let masks = made
            .iter()
            .filter(|call| **call == libc::SYS_rt_sigprocmask);
        assert!(
            masks.count() == 2 && !made.contains(&libc::SYS_clone3),
            "the calls of a launch whose deadline passed at its mask: {made:?}"
        );
        assert_eq!(blocked_signals(), mask, "the launch kept its blocked mask");
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!((open_descriptors(), signals_sent()), before);
        assert!(childless(), "a launch past its deadline created a child");
    });
}

#[test]
fn a_launch_counts_its_bound_from_its_entry_across_the_creation_lock() {
    let id = "child::tests::a_launch_counts_its_bound_from_its_entry_across_the_creation_lock";
    run(id, DEADLINE, || {
        let sent = signals_sent();
        let (attended, release) = holding(id, &[], REAP, |_| Ok(continued()));
        let (hold, bound) = (Duration::from_millis(600), Duration::from_secs(1));
        let holder = holding_the_creation_lock(hold);
        let began = Instant::now();
        let launched = Launch::of("/bin/sh").spawn_within(bound);
        let took = began.elapsed();
        holder.join().unwrap();
        drop(release);
        let error = launched
            .err()
            .expect("a launch returns the child whose `execve` the listener holds");
        assert_eq!(
            (error.kind(), error.to_string()),
            (
                io::ErrorKind::TimedOut,
                format!("the child executed no program inside {bound:?}")
            )
        );
        assert!(
            took >= bound && took < bound + Duration::from_millis(500),
            "a launch that waited {hold:?} for the creation lock returned after {took:?}"
        );
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!((signals_sent(), unreaped()), (sent + 1, 0));
        assert!(childless(), "the launch left the child it killed unreaped");
    });
}

#[test]
fn a_launch_whose_sleep_between_two_tries_of_the_creation_lock_fails_creates_no_child() {
    let id = "child::tests::a_launch_whose_sleep_between_two_tries_of_the_creation_lock_fails_creates_no_child";
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent());
        let holder = holding_the_creation_lock(Duration::from_secs(3));
        let bound = Duration::from_secs(30);
        let launching = std::thread::spawn(move || {
            let refused = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
            answered(&[libc::SYS_nanosleep, libc::SYS_clock_nanosleep], refused);
            let began = Instant::now();
            let launched = Launch::of("true").spawn_within(bound);
            let told = launched
                .map(|_| ())
                .map_err(|error| (error.kind(), error.to_string()));
            (told, began.elapsed(), signals_sent())
        });
        let (told, took, signals) = launching
            .join()
            .expect("premise: the launching thread returns");
        holder.join().unwrap();
        assert_eq!(
            told,
            Err((
                io::ErrorKind::TimedOut,
                format!(
                    "the sleep between two tries of the held creation lock failed, and the launch \
                     created no child inside {bound:?}"
                )
            ))
        );
        assert!(took < Duration::from_secs(1), "{took:?}");
        assert_eq!(signals, 0, "the launching thread sent a signal");
        assert_eq!((open_descriptors(), signals_sent()), before);
        assert!(
            childless(),
            "a launch behind a failed sleep created a child"
        );
    });
}

/// `frame` selects the report read to delay past the launch's bound: 1 for
/// the thread ID, 2 for the setup report. The child runs `cat` on a pipe
/// whose writer the test holds open so `cat` waits for input until the
/// launch sends `SIGKILL`.
fn read_past_the_bound(id: &'static str, frame: usize, late: fn(Duration) -> String) {
    held_past_the_bound(id, libc::SYS_read, frame, continued(), late);
}

/// `held_past_the_bound` delays the launching thread's `frame`-th `call`
/// past the launch's bound, then returns the response from `answer()` for
/// that call. For `SYS_read`, `frame` counts only reads that request
/// `size_of::<libc::c_int>()` bytes.
fn held_past_the_bound(
    id: &'static str,
    call: libc::c_long,
    frame: usize,
    answer: libc::seccomp_notif_resp,
    late: impl Fn(Duration) -> String,
) {
    run(id, DEADLINE, move || {
        let before = (open_descriptors(), signals_sent());
        let this = caller().cast_unsigned();
        let size = u32::try_from(size_of::<libc::c_int>()).unwrap();
        let counted = [Arg::Low {
            index: 2,
            word: size,
        }];
        let words: &[Arg] = if call == libc::SYS_read {
            &counted
        } else {
            &[]
        };
        let filter = reporting(&[(call, words)]);
        let bound = Duration::from_millis(500);
        let hold = bound + Duration::from_millis(500);
        let mut reads = 0;
        let attended = attending_after(id, filter, move |notice| {
            if notice.pid == this {
                reads += 1;
                if reads == frame {
                    std::thread::sleep(hold);
                    return Ok(answer);
                }
            }
            Ok(continued())
        });
        let (input, writer) = io::pipe().expect("premise: the case makes a pipe");
        let mut launch = Launch::of("cat");
        launch.stdin(input);
        let began = Instant::now();
        let launched = launch.spawn_within(bound);
        let took = began.elapsed();
        drop(writer);
        let Err(error) = launched else {
            panic!("a launch returns the child whose report it read past its bound");
        };
        let told = error.to_string();
        assert!(
            error.kind() == io::ErrorKind::TimedOut && told.ends_with(&late(bound)),
            "{told}"
        );
        let slack = Duration::from_secs(2);
        assert!(took >= hold && took < hold + slack, "{took:?}");
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(
            (open_descriptors(), signals_sent(), unreaped()),
            (before.0, before.1 + 1, 0),
            "the launch sent other than one `SIGKILL`, kept a descriptor or kept the child: {told}"
        );
        assert!(childless(), "the launch left its child unreaped: {told}");
    });
}

#[test]
fn a_thread_id_read_past_the_bound_ends_the_launch_with_its_child_killed() {
    read_past_the_bound(
        "child::tests::a_thread_id_read_past_the_bound_ends_the_launch_with_its_child_killed",
        1,
        |bound| format!("and its child reported its thread ID past {bound:?}"),
    );
}

#[test]
fn a_setup_report_read_past_the_bound_ends_the_launch_with_its_child_killed() {
    read_past_the_bound(
        "child::tests::a_setup_report_read_past_the_bound_ends_the_launch_with_its_child_killed",
        2,
        |bound| format!("the child executed no program inside {bound:?}"),
    );
}

#[test]
fn a_thread_id_queued_behind_a_poll_that_returns_past_the_bound_ends_the_launch_with_its_child_killed()
 {
    held_past_the_bound(
        "child::tests::a_thread_id_queued_behind_a_poll_that_returns_past_the_bound_ends_the_launch_with_its_child_killed",
        libc::SYS_ppoll,
        1,
        continued(),
        |bound| format!("and its child reported its thread ID past {bound:?}"),
    );
}

#[test]
fn a_thread_id_queued_at_a_deadline_that_passes_ahead_of_its_first_poll_ends_the_launch_with_its_child_killed()
 {
    held_past_the_bound(
        "child::tests::a_thread_id_queued_at_a_deadline_that_passes_ahead_of_its_first_poll_ends_the_launch_with_its_child_killed",
        libc::SYS_rt_sigprocmask,
        2,
        continued(),
        |bound| format!("and its child reported its thread ID past {bound:?}"),
    );
}

/// `failed_past_the_bound` holds one call of the launching thread past the
/// launch's bound and then fails it with `errno`. `frame` counts the
/// launching thread's polls or its reads of `size_of::<libc::c_int>()`
/// bytes; frame 1 is the thread ID's and frame 2 the setup report's.
fn failed_past_the_bound(id: &'static str, call: libc::c_long, frame: usize, errno: libc::c_int) {
    let name = if call == libc::SYS_ppoll {
        "poll"
    } else {
        "read"
    };
    let late = move |_| {
        let error = io::Error::from_raw_os_error(errno);
        format!("the report's {name} failed past the deadline: {error}")
    };
    held_past_the_bound(id, call, frame, failure(errno), late);
}

#[test]
fn a_thread_ids_poll_that_fails_past_the_bound_ends_the_launch_timed_out_with_its_child_killed() {
    failed_past_the_bound(
        "child::tests::a_thread_ids_poll_that_fails_past_the_bound_ends_the_launch_timed_out_with_its_child_killed",
        libc::SYS_ppoll,
        1,
        libc::ENOMEM,
    );
}

#[test]
fn a_thread_ids_read_that_fails_past_the_bound_ends_the_launch_timed_out_with_its_child_killed() {
    failed_past_the_bound(
        "child::tests::a_thread_ids_read_that_fails_past_the_bound_ends_the_launch_timed_out_with_its_child_killed",
        libc::SYS_read,
        1,
        libc::EIO,
    );
}

#[test]
fn a_setup_reports_poll_that_fails_past_the_bound_ends_the_launch_timed_out_with_its_child_killed()
{
    failed_past_the_bound(
        "child::tests::a_setup_reports_poll_that_fails_past_the_bound_ends_the_launch_timed_out_with_its_child_killed",
        libc::SYS_ppoll,
        2,
        libc::ENOMEM,
    );
}

#[test]
fn a_setup_reports_read_that_fails_past_the_bound_ends_the_launch_timed_out_with_its_child_killed()
{
    failed_past_the_bound(
        "child::tests::a_setup_reports_read_that_fails_past_the_bound_ends_the_launch_timed_out_with_its_child_killed",
        libc::SYS_read,
        2,
        libc::EIO,
    );
}

#[test]
fn a_thread_ids_poll_that_a_signal_interrupts_past_the_bound_ends_the_launch_timed_out_with_its_child_killed()
 {
    failed_past_the_bound(
        "child::tests::a_thread_ids_poll_that_a_signal_interrupts_past_the_bound_ends_the_launch_timed_out_with_its_child_killed",
        libc::SYS_ppoll,
        1,
        libc::EINTR,
    );
}

#[test]
fn a_thread_ids_read_that_a_signal_interrupts_past_the_bound_ends_the_launch_timed_out_with_its_child_killed()
 {
    failed_past_the_bound(
        "child::tests::a_thread_ids_read_that_a_signal_interrupts_past_the_bound_ends_the_launch_timed_out_with_its_child_killed",
        libc::SYS_read,
        1,
        libc::EINTR,
    );
}

#[test]
fn a_setup_reports_poll_that_a_signal_interrupts_past_the_bound_ends_the_launch_timed_out_with_its_child_killed()
 {
    failed_past_the_bound(
        "child::tests::a_setup_reports_poll_that_a_signal_interrupts_past_the_bound_ends_the_launch_timed_out_with_its_child_killed",
        libc::SYS_ppoll,
        2,
        libc::EINTR,
    );
}

#[test]
fn a_setup_reports_read_that_a_signal_interrupts_past_the_bound_ends_the_launch_timed_out_with_its_child_killed()
 {
    failed_past_the_bound(
        "child::tests::a_setup_reports_read_that_a_signal_interrupts_past_the_bound_ends_the_launch_timed_out_with_its_child_killed",
        libc::SYS_read,
        2,
        libc::EINTR,
    );
}

/// A listener holds the launching thread's poll of the setup report past
/// the launch's bound before continuing the poll. The launch times out,
/// kills its child and makes one read of `size_of::<libc::c_int>()`
/// bytes.
#[test]
fn a_setup_report_whose_poll_returns_past_the_bound_is_read_no_further() {
    let id = "child::tests::a_setup_report_whose_poll_returns_past_the_bound_is_read_no_further";
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent());
        let this = caller().cast_unsigned();
        let size = u32::try_from(size_of::<libc::c_int>()).unwrap();
        let counted = [Arg::Low {
            index: 2,
            word: size,
        }];
        let filter = reporting(&[(libc::SYS_ppoll, &[]), (libc::SYS_read, &counted)]);
        let bound = Duration::from_millis(500);
        let hold = bound + Duration::from_millis(500);
        let (polls, reads) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (polled, read) = (Arc::clone(&polls), Arc::clone(&reads));
        let attended = attending_after(id, filter, move |notice| {
            if notice.pid == this {
                if libc::c_long::from(notice.data.nr) == libc::SYS_read {
                    read.fetch_add(1, Ordering::SeqCst);
                } else if polled.fetch_add(1, Ordering::SeqCst) == 1 {
                    std::thread::sleep(hold);
                }
            }
            Ok(continued())
        });
        let (input, writer) = io::pipe().expect("premise: the case makes a pipe");
        let mut launch = Launch::of("cat");
        launch.stdin(input);
        let began = Instant::now();
        let launched = launch.spawn_within(bound);
        let took = began.elapsed();
        drop(writer);
        let Err(error) = launched else {
            panic!("a launch returns the child whose setup report it polled past its bound");
        };
        let told = error.to_string();
        let late = format!("the child executed no program inside {bound:?}");
        assert!(
            error.kind() == io::ErrorKind::TimedOut && told.ends_with(&late),
            "{told}"
        );
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(
            (polls.load(Ordering::SeqCst), reads.load(Ordering::SeqCst)),
            (2, 1),
            "the launch read its setup report behind a poll that returned past its bound"
        );
        let slack = Duration::from_secs(2);
        assert!(took >= hold && took < hold + slack, "{took:?}");
        assert_eq!(
            (open_descriptors(), signals_sent(), unreaped()),
            (before.0, before.1 + 1, 0),
            "the launch sent other than one `SIGKILL`, kept a descriptor or kept the child: {told}"
        );
        assert!(childless(), "the launch left its child unreaped: {told}");
    });
}

/// `overcounted` answers the launching thread's `frame`-th read of
/// `size_of::<libc::c_int>()` bytes with `answer`.
fn overcounted(id: &'static str, frame: usize, answer: i64) {
    run(id, DEADLINE, move || {
        let before = (open_descriptors(), signals_sent());
        let this = caller().cast_unsigned();
        let size = u32::try_from(size_of::<libc::c_int>()).unwrap();
        let counted = [Arg::Low {
            index: 2,
            word: size,
        }];
        let filter = reporting(&[(libc::SYS_read, &counted)]);
        let mut reads = 0;
        let attended = attending_after(id, filter, move |notice| {
            if notice.pid == this {
                reads += 1;
                if reads == frame {
                    return Ok(value(answer));
                }
            }
            Ok(continued())
        });
        let (input, writer) = io::pipe().expect("premise: the case makes a pipe");
        let mut launch = Launch::of("cat");
        launch.stdin(input);
        let launched = launch.spawn_within(Duration::from_secs(5));
        drop(writer);
        let Err(error) = launched else {
            panic!("a launch returns the child whose report read returned {answer} for 4 bytes");
        };
        let told = error.to_string();
        let returned = isize::try_from(answer).unwrap().cast_unsigned();
        let overcount = format!("a read of the report returned {returned} bytes for a room of 4");
        assert!(
            error.kind() == io::ErrorKind::InvalidData && told.ends_with(&overcount),
            "{told}"
        );
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(
            (open_descriptors(), signals_sent(), unreaped()),
            (before.0, before.1 + 1, 0),
            "the launch sent other than one `SIGKILL`, kept a descriptor or kept the child: {told}"
        );
        assert!(childless(), "the launch left its child unreaped: {told}");
    });
}

#[test]
fn a_thread_ids_read_that_returns_more_bytes_than_its_room_kills_and_reaps_the_child() {
    overcounted(
        "child::tests::a_thread_ids_read_that_returns_more_bytes_than_its_room_kills_and_reaps_the_child",
        1,
        5,
    );
}

#[test]
fn a_setup_reports_read_that_returns_more_bytes_than_its_room_kills_and_reaps_the_child() {
    overcounted(
        "child::tests::a_setup_reports_read_that_returns_more_bytes_than_its_room_kills_and_reaps_the_child",
        2,
        5,
    );
}

#[test]
fn a_thread_ids_read_that_returns_a_value_below_the_error_numbers_kills_and_reaps_the_child() {
    overcounted(
        "child::tests::a_thread_ids_read_that_returns_a_value_below_the_error_numbers_kills_and_reaps_the_child",
        1,
        BELOW_ERRORS,
    );
}

#[test]
fn a_thread_ids_read_that_returns_a_value_below_the_error_numbers_past_the_bound_ends_the_launch_timed_out_with_its_child_killed()
 {
    held_past_the_bound(
        "child::tests::a_thread_ids_read_that_returns_a_value_below_the_error_numbers_past_the_bound_ends_the_launch_timed_out_with_its_child_killed",
        libc::SYS_read,
        1,
        value(BELOW_ERRORS),
        |_| {
            let returned = isize::try_from(BELOW_ERRORS).unwrap().cast_unsigned();
            format!(
                "the report's read failed past the deadline: a read of the report returned \
                 {returned} bytes for a room of 4"
            )
        },
    );
}

#[test]
fn a_thread_ids_read_that_returns_more_bytes_than_its_room_past_the_bound_ends_the_launch_timed_out_with_its_child_killed()
 {
    held_past_the_bound(
        "child::tests::a_thread_ids_read_that_returns_more_bytes_than_its_room_past_the_bound_ends_the_launch_timed_out_with_its_child_killed",
        libc::SYS_read,
        1,
        value(5),
        |_| {
            "the report's read failed past the deadline: a read of the report returned 5 bytes \
             for a room of 4"
                .to_owned()
        },
    );
}

#[test]
fn a_childs_error_report_whose_write_eintr_interrupts_is_repeated() {
    let id = "child::tests::a_childs_error_report_whose_write_eintr_interrupts_is_repeated";
    run(id, DEADLINE, || {
        let this = caller().cast_unsigned();
        let frame = u32::try_from(size_of::<libc::c_int>()).unwrap();
        let counted = [Arg::Low {
            index: 2,
            word: frame,
        }];
        let mut filter = reporting(&[(libc::SYS_write, &counted)]);
        let (writes, row) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (counts, rows) = (Arc::clone(&writes), Arc::clone(&row));
        let attended = attending(id, listener(&mut filter), move |notice| {
            if notice.pid == this {
                return Ok(continued());
            }
            let write = counts.fetch_add(1, Ordering::SeqCst) + 1;
            Ok(match (rows.load(Ordering::SeqCst), write) {
                (_, 2) | (0, 3) => failure(libc::EINTR),
                (_, 3) => value(-4096),
                _ => continued(),
            })
        });
        let mut missing = Launch::of("/kept-threads/no/such/program");
        assert_eq!(refusal(&mut missing), os(libc::ENOENT));
        assert_eq!(
            writes.swap(0, Ordering::SeqCst),
            4,
            "premise: the child writes its thread ID, two interrupted reports and the report again"
        );
        row.store(1, Ordering::SeqCst);
        let launched = Launch::of("/kept-threads/no/such/program").spawn();
        let mut launched = launched
            .expect("a child that wrote no report behind a malformed result reads as executed");
        let status = launched
            .wait()
            .expect("premise: the case waits for the child");
        assert_eq!(status.code(), Some(127), "{status}");
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(
            writes.load(Ordering::SeqCst),
            3,
            "the child repeated its report behind a result that names no error"
        );
        assert!(childless(), "a launch left the child whose setup failed");
    });
}

/// A listener whose filter's last thread has ended reports `POLLHUP`, and
/// the write end of a pipe with no reader reports `POLLERR`. `noticed`
/// returns an error that names the event, and a worker's error begins
/// with its case's name.
#[test]
fn a_listener_whose_poll_reports_a_hang_up_or_an_error_gives_no_call() {
    let id = "child::tests::a_listener_whose_poll_reports_a_hang_up_or_an_error_gives_no_call";
    run(id, DEADLINE, || {
        let installer = std::thread::spawn(|| listened(libc::SYS_getppid));
        let orphan = installer.join().unwrap();
        let told = |noticed: io::Result<Option<libc::seccomp_notif>>| {
            let noticed = noticed.map(|notice| notice.map(|notice| notice.id));
            noticed.map_err(|error| error.to_string())
        };
        let hung = "the listener's poll reports POLLHUP";
        assert_eq!(told(noticed(&orphan, REAP)), Err(hung.to_owned()));
        let worker = answering(id, orphan, libc::SYS_getppid, 1, |_| Ok(None));
        assert_eq!(
            worker.join().unwrap(),
            Err(format!("{id}: the listener gives no call: {hung}"))
        );
        let (read, write) = io::pipe().expect("premise: the case makes a pipe");
        drop(read);
        assert_eq!(
            told(noticed(&OwnedFd::from(write), REAP)),
            Err("the listener's poll reports POLLERR".to_owned())
        );
    });
}

/// A case's panic unwinds through the guard of a listener's worker. The
/// guard joins the worker, so the unwind detaches no thread.
#[test]
fn a_listeners_guard_joins_its_worker_in_an_unwind() {
    let id = "child::tests::a_listeners_guard_joins_its_worker_in_an_unwind";
    run(id, DEADLINE, || {
        let before = detaches();
        let planted = "the case's planted panic";
        let unwound = std::panic::catch_unwind(|| {
            let _attended = attending(id, listened(libc::SYS_getppid), |_| Ok(continued()));
            panic!("{planted}");
        });
        let told = unwound
            .err()
            .and_then(|payload| payload.downcast_ref::<String>().cloned());
        assert_eq!(told.as_deref(), Some(planted));
        assert_eq!(
            (detaches() - before, ATTENDANTS.held()),
            (0, 0),
            "the guard detached its worker in the unwind, or kept it unjoined"
        );
    });
}

/// A worker holds a reported call past its guard's bound. The guard's
/// drop panics with the case's name and keeps the worker's handle in
/// [`ATTENDANTS`], which joins the worker once the call is released.
#[test]
fn a_listeners_guard_fails_its_case_by_name_behind_a_worker_that_outlives_its_bound() {
    let id = "child::tests::a_listeners_guard_fails_its_case_by_name_behind_a_worker_that_outlives_its_bound";
    run(id, DEADLINE, || {
        let before = detaches();
        // SAFETY: `getppid` takes no argument.
        let parent = unsafe { raw(libc::SYS_getppid, [0; 6]) };
        let (release, held) = std::sync::mpsc::channel::<()>();
        let (entering, entered) = std::sync::mpsc::channel::<()>();
        let mut attended = attending(id, listened(libc::SYS_getppid), move |_| {
            let _ = entering.send(());
            let _ = held.recv_timeout(REAP);
            Ok(continued())
        });
        let bound = Duration::from_millis(100);
        attended.bound = bound;
        // SAFETY: `getppid` takes no argument.
        let calling = std::thread::spawn(|| unsafe { raw(libc::SYS_getppid, [0; 6]) });
        entered
            .recv_timeout(REAP)
            .expect("premise: the worker receives the thread's call");
        let dropped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(attended)));
        let told = dropped
            .err()
            .and_then(|payload| payload.downcast_ref::<String>().cloned());
        assert_eq!(
            told,
            Some(format!(
                "{id}: the listener's worker still runs {bound:?} after its stop"
            ))
        );
        assert_eq!(
            (ATTENDANTS.held(), ATTENDANTS.unfinished()),
            (1, 1),
            "the guard's list holds no handle of the running worker"
        );
        drop(release);
        assert_eq!(
            calling.join().unwrap(),
            parent,
            "premise: the kernel runs the released call"
        );
        let until = Instant::now() + REAP;
        while ATTENDANTS.unfinished() > 0 {
            assert!(
                Instant::now() < until,
                "premise: the released worker ends inside {REAP:?}"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut results = Vec::new();
        ATTENDANTS.join_finished(|outcome| results.push(outcome.ok()));
        assert_eq!(results, [Some(Ok(()))]);
        assert_eq!(
            (ATTENDANTS.held(), detaches() - before),
            (0, 0),
            "the guard left its worker unjoined or detached"
        );
    });
}

/// The child of a launch reports `ENOENT` and exits. The listener
/// returns 0 from the launch's `waitid` calls with `WEXITED | WNOHANG`
/// and sets `si_signo` to 0.
/// The listener keeps that answer for [`WITHHELD`] past the launch's
/// `SIGKILL`, inside [`GRACE`], so the launch paces its retries behind the
/// kill until the kernel's own wait reaps the child.
#[test]
fn a_launch_paces_its_waits_behind_a_descriptor_that_stays_readable() {
    let id = "child::tests::a_launch_paces_its_waits_behind_a_descriptor_that_stays_readable";
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent());
        let this = caller().cast_unsigned();
        let polling = u32::try_from(libc::WEXITED | libc::WNOHANG).unwrap();
        let mut filter = reporting(&[
            (
                libc::SYS_waitid,
                &[Arg::Low {
                    index: 3,
                    word: polling,
                }],
            ),
            (libc::SYS_pidfd_send_signal, &[]),
        ]);
        let killed = Arc::new(std::sync::Mutex::new(None::<(Instant, usize)>));
        let waits = Arc::new(AtomicUsize::new(0));
        let (kill, counted) = (Arc::clone(&killed), Arc::clone(&waits));
        let attended = attending(id, listener(&mut filter), move |notice| {
            if notice.pid != this {
                return Ok(continued());
            }
            let mut kill = kill.lock().unwrap();
            if libc::c_long::from(notice.data.nr) == libc::SYS_pidfd_send_signal {
                *kill = Some((Instant::now(), counted.load(Ordering::SeqCst)));
                return Ok(continued());
            }
            if kill.is_some_and(|(at, _)| at.elapsed() >= WITHHELD) {
                return Ok(continued());
            }
            counted.fetch_add(1, Ordering::SeqCst);
            let signal = notice.data.args[2] as usize as *mut libc::c_int;
            // SAFETY: the filter reports a `waitid`, whose third argument
            // addresses a `siginfo_t` that begins with its signal number.
            // `notice.pid` names the case's thread, which stays in the
            // call until the answer, and the record lives in its frame
            // through the call.
            unsafe { signal.write(0) };
            Ok(value(0))
        });
        let bound = Duration::from_millis(500);
        let began = Instant::now();
        let launched = Launch::of("/kept-threads/no/such/program").spawn_within(bound);
        let took = began.elapsed();
        let refused = launched.map(|_| ()).map_err(|error| error.raw_os_error());
        assert_eq!(refused, Err(Some(libc::ENOENT)));
        assert_eq!(attended.ended(), Ok(()));
        let killed = killed.lock().unwrap().map(|(_, waits)| waits);
        let ahead = killed.expect("premise: the launch sent its kill");
        assert!(
            (3..=200).contains(&ahead),
            "the launch made {ahead} waits inside {bound:?} behind a descriptor that stays readable"
        );
        let behind = waits.load(Ordering::SeqCst) - ahead;
        assert!(
            (2..=200).contains(&behind),
            "the launch made {behind} withheld waits behind its kill inside {WITHHELD:?}"
        );
        let slack = Duration::from_secs(2);
        assert!(
            took >= bound + WITHHELD && took < bound + WITHHELD + slack,
            "the launch waited {took:?} for the child whose exit record its waits withhold"
        );
        assert_eq!(
            (open_descriptors(), signals_sent(), unreaped()),
            (before.0, before.1 + 1, 0),
            "the launch sent other than one `SIGKILL`, or kept the child it reaped inside the grace"
        );
        assert!(childless(), "the launch left its child unreaped");
    });
}

const WITHHELD: Duration = Duration::from_secs(1);

#[test]
fn a_launch_whose_sleep_between_its_waits_is_refused_kills_and_keeps_its_child() {
    let id =
        "child::tests::a_launch_whose_sleep_between_its_waits_is_refused_kills_and_keeps_its_child";
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent());
        let this = caller().cast_unsigned();
        let polling = u32::try_from(libc::WEXITED | libc::WNOHANG).unwrap();
        let waits = [Arg::Low {
            index: 3,
            word: polling,
        }];
        let mut filter = reporting(&[
            (libc::SYS_waitid, &waits),
            (libc::SYS_nanosleep, &[]),
            (libc::SYS_clock_nanosleep, &[]),
        ]);
        let answered = Arc::new(AtomicBool::new(true));
        let sleeps = Arc::new(AtomicUsize::new(0));
        let (answers, counted) = (Arc::clone(&answered), Arc::clone(&sleeps));
        let attended = attending(id, listener(&mut filter), move |notice| {
            if notice.pid != this || !answers.load(Ordering::SeqCst) {
                return Ok(continued());
            }
            if libc::c_long::from(notice.data.nr) != libc::SYS_waitid {
                counted.fetch_add(1, Ordering::SeqCst);
                return Ok(failure(libc::EPERM));
            }
            let signal = notice.data.args[2] as usize as *mut libc::c_int;
            // SAFETY: the filter reports a `waitid`, whose third argument
            // addresses a `siginfo_t` that begins with its signal number.
            // `notice.pid` names the case's thread, which stays in the
            // call until the answer, and the record lives in its frame
            // through the call.
            unsafe { signal.write(0) };
            Ok(value(0))
        });
        let bound = Duration::from_secs(30);
        let began = Instant::now();
        let launched = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Launch::of("/kept-threads/no/such/program").spawn_within(bound)
        }));
        let took = began.elapsed();
        answered.store(false, Ordering::SeqCst);
        let refused = launched
            .map(|launched| launched.map(|_| ()).map_err(|error| error.raw_os_error()))
            .map_err(|_| "the launch panicked behind a sleep that the kernel refused");
        assert_eq!(refused, Ok(Err(Some(libc::ENOENT))));
        assert_eq!(
            sleeps.load(Ordering::SeqCst),
            1,
            "premise: the listener refuses the launch's one sleep"
        );
        let slack = Duration::from_secs(2);
        assert!(
            took < slack,
            "the launch waited {took:?} behind a sleep that the kernel refused"
        );
        assert_eq!(
            (signals_sent(), unreaped()),
            (before.1 + 1, 1),
            "the launch sent other than one `SIGKILL`, or dropped the child it did not reap"
        );
        let pid = UNREAPED.lock().unwrap()[0].id();
        assert_eq!(state_of(pid), Some('Z'), "premise: child {pid} has exited");
        reap_unreaped(None);
        assert_eq!(unreaped(), 0, "a later sweep leaves child {pid} unreaped");
        assert_eq!(attended.ended(), Ok(()));
        assert_eq!(open_descriptors(), before.0);
        assert!(childless(), "a later sweep leaves child {pid} unreaped");
    });
}

#[test]
fn a_launch_whose_first_poll_is_refused_kills_and_reaps_its_child() {
    let id = "child::tests::a_launch_whose_first_poll_is_refused_kills_and_reaps_its_child";
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent());
        let (input, hold) = io::pipe().expect("premise: the case makes a pipe");
        let mut launch = Launch::of("cat");
        launch.stdin(input);
        let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
        answered(POLLS, refusal);
        let began = Instant::now();
        let launched = launch.spawn();
        let took = began.elapsed();
        let refused = launched
            .map(|_| ())
            .map_err(|error| (error.raw_os_error(), error.to_string()));
        let eperm = io::Error::from_raw_os_error(libc::EPERM);
        let told = format!("and the read of its child's thread ID failed: {eperm}");
        assert!(
            matches!(&refused, Err((None, text)) if text.ends_with(&told)),
            "a launch whose first poll is refused returned {refused:?}"
        );
        let slack = Duration::from_secs(2);
        assert!(took < slack, "the launch returned after {took:?}");
        assert_eq!(
            (signals_sent(), unreaped()),
            (before.1 + 1, 0),
            "the launch sent the child behind its refused poll other than one `SIGKILL`, or kept it"
        );
        assert!(
            childless(),
            "the launch left the child behind its refused poll unreaped"
        );
        drop(hold);
        assert_eq!(open_descriptors(), before.0);
    });
}

/// A filter returns `EPERM` for each call in [`POLLS`] that the launching
/// thread makes, and a listener holds the child's write of its thread ID
/// for `hold`, past `bound`. With `unset`, a filter also answers each
/// `fcntl` whose command is `F_SETFL` with 0, which leaves the report's
/// read end blocking. The launch returns `PermissionDenied` with the
/// signal count and the count of [`unreaped`] children unchanged: with
/// `took < bound` under `unset`, and with
/// `bound <= took && took < hold` otherwise. The
/// creation's process descriptor is the one descriptor the launch leaves
/// open, and the case takes that descriptor and reaps the child.
fn unreported(id: &'static str, unset: bool) {
    run(id, DEADLINE, move || {
        let before = (open_descriptors(), signals_sent(), unreaped());
        let this = caller().cast_unsigned();
        let size = u32::try_from(size_of::<libc::pid_t>()).unwrap();
        let counted = [Arg::Low {
            index: 2,
            word: size,
        }];
        let filter = reporting(&[(libc::SYS_write, &counted)]);
        let bound = Duration::from_millis(500);
        let hold = bound + Duration::from_secs(1);
        let mut held = false;
        let attended = attending_after(id, filter, move |notice| {
            if notice.pid != this && !std::mem::replace(&mut held, true) {
                std::thread::sleep(hold);
            }
            Ok(continued())
        });
        let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
        answered(POLLS, refusal);
        if unset {
            let command = libc::F_SETFL.cast_unsigned();
            answered_where(libc::SYS_fcntl, 1, command, libc::SECCOMP_RET_ERRNO);
            let (probe, _held) = io::pipe().expect("premise: the case makes a pipe");
            let probe = probe.as_raw_fd();
            // SAFETY: `fcntl` takes the descriptor, the command and the
            // flags by value, and the pipe's read end stays open across
            // both calls.
            let (set, flags) = unsafe {
                (
                    libc::fcntl(probe, libc::F_SETFL, libc::O_NONBLOCK),
                    libc::fcntl(probe, libc::F_GETFL),
                )
            };
            assert_eq!(
                (set, flags & libc::O_NONBLOCK),
                (0, 0),
                "premise: the filter answers `F_SETFL` with 0 and the flag stays clear"
            );
        }
        let (input, writer) = io::pipe().expect("premise: the case makes a pipe");
        let mut launch = Launch::of("cat");
        launch.stdin(input);
        let began = Instant::now();
        let launched = launch.spawn_within(bound);
        let took = began.elapsed();
        let Err(error) = launched else {
            panic!("a launch returns the child whose thread ID no report gave it");
        };
        let told = error.to_string();
        let eperm = io::Error::from_raw_os_error(libc::EPERM);
        let failed = format!("and the read of its child's thread ID failed: {eperm}");
        assert!(
            error.kind() == io::ErrorKind::PermissionDenied && told.ends_with(&failed),
            "{told}"
        );
        let inside = if unset {
            took < bound
        } else {
            took >= bound && took < hold
        };
        assert!(inside, "the launch returned after {took:?}: {told}");
        assert_eq!(
            (signals_sent(), unreaped()),
            (before.1, before.2),
            "the launch sent a signal to the child that reported no thread ID, or kept it: {told}"
        );
        let created = told
            .strip_prefix("the creation of child ")
            .and_then(|told| told.split(' ').next())
            .and_then(|pid| pid.parse::<libc::pid_t>().ok())
            .unwrap_or_else(|| panic!("the error names no created child: {told}"));
        drop(writer);
        assert_eq!(attended.ended(), Ok(()));
        let after = open_descriptors();
        let left: Vec<RawFd> = after.difference(&before.0).copied().collect();
        let [written] = left[..] else {
            panic!("the refused launch left the descriptors {left:?} open");
        };
        assert!(
            after.is_superset(&before.0),
            "the refused launch closed a descriptor"
        );
        names_process(written, created);
        // SAFETY: `written` names the process descriptor that the kernel
        // wrote for the creation and that the refused launch left unowned.
        // The new `OwnedFd` takes sole ownership of `written`.
        let written = unsafe { OwnedFd::from_raw_fd(written) };
        // The child holds the report's read end itself until its
        // `execve`, so the released write can succeed and the child can
        // execute `cat`, which exits at the end of its input. The
        // `SIGKILL` can reach a child that has already exited.
        let _ = send(written.as_fd(), libc::SIGKILL);
        let mut left = Unreaped {
            case: id,
            pid: created,
            status: None,
        };
        let reaped = left.reap();
        assert!(
            reaped.is_ok(),
            "premise: the case reaps the created child: {reaped:?}"
        );
    });
}

#[test]
fn a_launch_whose_first_poll_is_refused_owns_no_child_that_reports_nothing_inside_the_bound() {
    unreported(
        "child::tests::a_launch_whose_first_poll_is_refused_owns_no_child_that_reports_nothing_inside_the_bound",
        false,
    );
}

#[test]
fn a_launch_whose_report_stays_blocking_behind_an_answered_flag_call_returns_inside_its_bound() {
    unreported(
        "child::tests::a_launch_whose_report_stays_blocking_behind_an_answered_flag_call_returns_inside_its_bound",
        true,
    );
}

/// A filter returns `EPERM` for each call in [`POLLS`] that the launching
/// thread makes, and a listener holds the child's write of its thread ID
/// until the launching thread starts its second `pid_t`-sized read. The
/// first of those reads returned from an open, empty report. The launch
/// returns `PermissionDenied` inside `bound` with one `SIGKILL` sent and
/// the child reaped.
#[test]
fn a_launch_whose_first_poll_is_refused_reads_the_thread_id_that_follows_an_empty_report() {
    let id = "child::tests::a_launch_whose_first_poll_is_refused_reads_the_thread_id_that_follows_an_empty_report";
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent(), unreaped());
        let this = caller().cast_unsigned();
        let size = u32::try_from(size_of::<libc::pid_t>()).unwrap();
        let sized = [Arg::Low {
            index: 2,
            word: size,
        }];
        let mut filter = reporting(&[(libc::SYS_read, &sized), (libc::SYS_write, &sized)]);
        let reads = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&reads);
        let mut writing = None::<u64>;
        let serve = move |listener: &OwnedFd, notice: Option<&libc::seccomp_notif>| {
            let Some(notice) = notice else {
                return Ok(None);
            };
            let call = libc::c_long::from(notice.data.nr);
            let launcher = notice.pid == this;
            if !launcher && call == libc::SYS_write && counted.load(Ordering::SeqCst) < 2 {
                writing = Some(notice.id);
                return Ok(None);
            }
            if launcher
                && call == libc::SYS_read
                && counted.fetch_add(1, Ordering::SeqCst) >= 1
                && let Some(id) = writing.take()
            {
                let mut released = libc::seccomp_notif_resp { id, ..continued() };
                sent(listener, &mut released)?;
            }
            Ok(Some(continued()))
        };
        let attended = serving(id, || listener(&mut filter), serve);
        let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
        answered(POLLS, refusal);
        let (input, hold) = io::pipe().expect("premise: the case makes a pipe");
        let mut launch = Launch::of("cat");
        launch.stdin(input);
        let bound = Duration::from_secs(5);
        let began = Instant::now();
        let launched = launch.spawn_within(bound);
        let took = began.elapsed();
        assert_eq!(attended.ended(), Ok(()));
        let refused = launched
            .map(|_| ())
            .map_err(|error| (error.kind(), error.to_string()));
        let eperm = io::Error::from_raw_os_error(libc::EPERM);
        let told = format!("and the read of its child's thread ID failed: {eperm}");
        assert!(
            matches!(&refused, Err((io::ErrorKind::PermissionDenied, text)) if text.ends_with(&told)),
            "a launch whose first poll is refused returned {refused:?}"
        );
        assert!(took < bound, "the launch returned after {took:?}");
        assert_eq!(
            (signals_sent(), unreaped()),
            (before.1 + 1, before.2),
            "the launch sent the child that reported other than one `SIGKILL`, or kept it"
        );
        let reads = reads.load(Ordering::SeqCst);
        assert!(
            reads >= 2,
            "premise: the launch's first read finds the report empty: {reads} reads"
        );
        assert!(childless(), "the launch left the child it killed unreaped");
        drop(hold);
        assert_eq!(open_descriptors(), before.0);
    });
}

/// The listener holds the child's `execve` and returns `forged` from the
/// calling thread's second `ppoll`, with `revents` unwritten.
fn forged_report_poll(id: &'static str, forged: i64, told: fn(&str) -> bool) {
    run(id, DEADLINE, || {
        let before = (open_descriptors(), signals_sent());
        let this = caller().cast_unsigned();
        let stall = Duration::from_secs(4);
        let mut polls = 0;
        let calls = [(libc::SYS_ppoll, &[][..])];
        let (attended, release) = holding(id, &calls, stall, move |notice| {
            if notice.pid == this {
                polls += 1;
            }
            Ok(if notice.pid == this && polls == 2 {
                value(forged)
            } else {
                continued()
            })
        });
        let began = Instant::now();
        let launched = Launch::of("/bin/sh").spawn_within(DEADLINE);
        let took = began.elapsed();
        drop(release);
        assert_eq!(attended.ended(), Ok(()));
        let refused = launched
            .map(|_| ())
            .map_err(|error| (error.kind(), error.to_string()));
        assert!(
            matches!(&refused, Err((io::ErrorKind::InvalidData, text)) if told(text)),
            "a launch whose poll of the report returned {forged} and wrote no event returned \
             {refused:?} after {took:?}"
        );
        let slack = Duration::from_secs(2);
        assert!(took < slack, "the launch returned after {took:?}");
        assert_eq!(
            (open_descriptors(), signals_sent(), unreaped()),
            (before.0, before.1 + 1, 0),
            "the launch sent the held child other than one `SIGKILL`, or kept it"
        );
        assert!(childless(), "the launch left the child it killed unreaped");
    });
}

#[test]
fn a_launch_reads_no_report_behind_a_poll_that_returns_a_count_and_no_event() {
    forged_report_poll(
        "child::tests::a_launch_reads_no_report_behind_a_poll_that_returns_a_count_and_no_event",
        1,
        |text| {
            text.starts_with("`ppoll` returned 1 for descriptor ")
                && text.ends_with(" beside the events 0x0")
        },
    );
}

#[test]
fn a_launch_whose_poll_returns_a_value_below_the_error_numbers_fails_with_its_own_error() {
    forged_report_poll(
        "child::tests::a_launch_whose_poll_returns_a_value_below_the_error_numbers_fails_with_its_own_error",
        BELOW_ERRORS,
        |text| text == UNDECODED_CALL,
    );
}

/// The listener returns [`BELOW_ERRORS`] from the sweep's `waitid` for a
/// listed, running child while the sweeping thread's `errno` holds
/// `ECHILD`.
#[test]
fn a_sweep_keeps_the_child_whose_wait_returns_a_value_below_the_error_numbers() {
    let id =
        "child::tests::a_sweep_keeps_the_child_whose_wait_returns_a_value_below_the_error_numbers";
    run(id, DEADLINE, || {
        let (input, hold) = io::pipe().expect("premise: the case makes a pipe");
        let mut launch = Launch::of("cat");
        launch.stdin(input);
        let listed = launch.spawn().expect("premise: the case launches `cat`");
        let (pid, number) = (listed.id(), listed.descriptor().as_raw_fd());
        assert!(
            reap_unreaped(Some(listed)),
            "premise: the list keeps a running child"
        );
        let polling = u32::try_from(libc::WEXITED | libc::WNOHANG).unwrap();
        let mut filter = reporting(&[(
            libc::SYS_waitid,
            &[Arg::Low {
                index: 3,
                word: polling,
            }],
        )]);
        let undecoded = Arc::new(AtomicBool::new(true));
        let answers = Arc::clone(&undecoded);
        let attended = attending(id, listener(&mut filter), move |_| {
            Ok(if answers.load(Ordering::SeqCst) {
                value(BELOW_ERRORS)
            } else {
                continued()
            })
        });
        // SAFETY: `__errno_location` returns the address of the calling
        // thread's `errno`, which lives as long as the thread.
        unsafe { *libc::__errno_location() = libc::ECHILD };
        reap_unreaped(None);
        let kept: Vec<(u32, RawFd)> = UNREAPED
            .lock()
            .unwrap()
            .iter()
            .map(|kept| (kept.id(), kept.descriptor().as_raw_fd()))
            .collect();
        assert_eq!(
            kept,
            [(pid, number)],
            "a sweep released the child whose wait returned {BELOW_ERRORS} beside a stale `ECHILD`"
        );
        assert!(
            state_of(pid).is_some_and(|state| state != 'Z'),
            "premise: child {pid} runs"
        );
        undecoded.store(false, Ordering::SeqCst);
        drop(hold);
        exits(pid);
        reap_unreaped(None);
        assert_eq!(unreaped(), 0, "a later sweep leaves child {pid} unreaped");
        assert_eq!(attended.ended(), Ok(()));
        assert!(childless(), "a later sweep leaves child {pid} unreaped");
    });
}

#[cfg(all(target_env = "gnu", not(target_feature = "crt-static")))]
#[path = "child_clock_tests.rs"]
mod clock;
#[path = "descriptor_tests.rs"]
mod descriptor;

#[test]
fn a_marked_process_selects_one_case_by_its_own_arguments() {
    let held = |args: &[&str]| super::selects_one(args.iter().map(std::ffi::OsString::from));
    assert!(held(&[
        "--exact",
        "a::case",
        "--test-threads=1",
        "--nocapture"
    ]));
    assert!(held(&[
        "--exact",
        "a::case",
        "--include-ignored",
        "--test-threads=1",
        "--nocapture"
    ]));
    let refused: [&[&str]; 10] = [
        &[],
        &["a::case"],
        &["--exact", "a::case"],
        &["a::case", "--test-threads=1"],
        &["--exact", "--test-threads=1"],
        &["--exact", "--ignored", "--test-threads=1"],
        &["--exact", "a::case", "b::case", "--test-threads=1"],
        &["--exact", "a::case", "--test-threads=2"],
        &["--exact", "a::case", "--test-threads=1", "--skip", "b"],
        &["--exact", "a::case", "--test-threads=1", "--ignored"],
    ];
    for args in refused {
        assert!(!held(args), "{args:?}");
    }
}
