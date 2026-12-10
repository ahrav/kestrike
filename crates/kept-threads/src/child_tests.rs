//! The supervisor credits only a child's completed one-test run and reaps
//! every child it starts. The cases run `a_control_child` of this
//! executable in a child, with the scenario its environment names.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::ffi::CString;
use std::fs;
use std::io::{self, Read, Seek, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::{
    CUT, DRAINS, ExactChild, GRACE, KEPT_BYTES, Outcome, READERS, UNREAPED, credited, entered,
    enters, is_child, reap_unreaped, report, run, send, signals_sent,
};
use crate::descriptor::{
    FDINFO_LIMIT, ROOT_FLAGS, STATUS_LIMIT, UNWRITTEN, Word, Written, bounded, child_of,
    in_own_namespace, in_proc, kind, names_pid, names_process, of_child, of_process,
    open_descriptor, opened, proc_numbers_caller, proc_root, raw, record, regular, returned, waits,
};
use crate::detaches::detaches;
use crate::forget_payload;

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
        Ok("prompted") => prompted(),
        Ok("bears") => {
            let mut borne = Command::new("cat")
                .stdout(Stdio::null())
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
    let child = ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, "release")]).unwrap();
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
    ExactChild::spawn(CONTROL, &[(SCENARIO, scenario)]).unwrap()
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
    let program = libc::sock_fprog {
        len: u16::try_from(filter.len()).unwrap(),
        filter: filter.as_mut_ptr(),
    };
    let (set, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    let (mode, flags): (libc::c_long, libc::c_long) = (libc::SECCOMP_SET_MODE_FILTER.into(), 0);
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
    assert_eq!(
        installed,
        0,
        "premise: this thread installs a seccomp filter: {}",
        io::Error::last_os_error()
    );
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
    compared(call, index, word, verdict, libc::SECCOMP_RET_ALLOW);
}

/// The filter returns `verdict` for `call` unless the low word of the
/// argument at `index`, counted from 0, equals `word`. It allows every
/// other system call.
fn answered_unless(call: libc::c_long, index: u32, word: u32, verdict: u32) {
    compared(call, index, word, libc::SECCOMP_RET_ALLOW, verdict);
}

fn compared(call: libc::c_long, index: u32, word: u32, same: u32, other: u32) {
    let equal = |k: u32, jf: u8| libc::sock_filter {
        jf,
        ..statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, k)
    };
    // `seccomp_data` holds each argument as 8 bytes from offset 16. A
    // big-endian target stores an argument's low word 4 bytes further.
    let low = if cfg!(target_endian = "big") { 4 } else { 0 };
    let mut filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0),
        equal(u32::try_from(call).unwrap(), 4),
        statement(
            libc::BPF_LD | libc::BPF_W | libc::BPF_ABS,
            16 + 8 * index + low,
        ),
        equal(word, 1),
        statement(libc::BPF_RET, same),
        statement(libc::BPF_RET, other),
        statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW),
    ];
    install(&mut filter);
}

fn proc() -> fs::File {
    proc_root().expect("premise: `/proc` is the process file system")
}

fn recorded(root: &fs::File, name: &Path, limit: u64) -> Recorded {
    record(root, name, limit).map(|read| {
        let text = (read.bytes.clone(), read.device);
        read.close();
        text
    })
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

thread_local! {
    static SPAWNED: Cell<Option<u32>> = const { Cell::new(None) };
}

fn noted(command: &mut Command) -> io::Result<Child> {
    let child = command.spawn()?;
    SPAWNED.set(Some(child.id()));
    Ok(child)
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

/// `refused_start` starts a control child and returns the text of the
/// start's error. It asserts that the start returns an `InvalidData` error
/// of the open step, that descriptor 0 names the same file after the start
/// as before it, and that the signal-attempt count stays unchanged. The
/// caller first installs a filter that answers `pidfd_open` with 0.
fn refused_start() -> String {
    let before = (descriptor_zero(), signals_sent());
    let started = ExactChild::spawn(CONTROL, &[(SCENARIO, "pass")]);
    let after = (descriptor_zero(), signals_sent());
    let Err(error) = started else {
        panic!("a start owns descriptor 0, the value a filter answered for `pidfd_open`");
    };
    assert_eq!(
        after, before,
        "a refused start changes descriptor 0 or attempts a signal"
    );
    assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{error}");
    let text = error.to_string();
    assert!(
        text.starts_with("open a process descriptor for child ")
            && text.ends_with(&format!(": `pidfd_open` {REFUSED}")),
        "{text}"
    );
    text
}

/// A supervisor owns the value `pidfd_open` returns only once `/proc` shows
/// it as a process descriptor of its own child. Behind a filter that
/// answers `pidfd_open` with 0, a start fails while descriptor 0 is a file
/// of another kind, and fails again while descriptor 0 duplicates a
/// process descriptor of the case's own process. Each failed start leaves
/// descriptor 0 open on the same file and the signal-attempt count
/// unchanged. A second filter kills the process at any signal call that
/// takes a process or thread ID, so the case's one signal, the `SIGKILL`
/// that ends the child started before filter installation, goes through
/// that child's process descriptor. The case runs alone in a child
/// process: its filters bind the case's thread and the children that
/// thread spawns after filter installation.
#[test]
fn a_start_owns_only_a_process_descriptor_of_its_own_child() {
    let id = "child::tests::a_start_owns_only_a_process_descriptor_of_its_own_child";
    run(id, DEADLINE, || {
        let stalled = control("stall");
        let stalled_id = stalled.id();

        let own = libc::pid_t::try_from(std::process::id()).unwrap();
        let opened = libc::c_int::try_from(opens(own)).unwrap();
        assert!(
            opened > 0,
            "premise: this process opens a process descriptor for itself: {}",
            io::Error::last_os_error()
        );

        answered(&[libc::SYS_pidfd_open], libc::SECCOMP_RET_ERRNO);
        let answer = opens(own);
        assert_eq!(answer, 0, "premise: the filter answers `pidfd_open` with 0");
        answered(
            &[
                libc::SYS_kill,
                libc::SYS_tkill,
                libc::SYS_tgkill,
                libc::SYS_rt_sigqueueinfo,
                libc::SYS_rt_tgsigqueueinfo,
            ],
            libc::SECCOMP_RET_KILL_PROCESS,
        );

        let root = proc();
        let numbered = proc_numbers_caller(&root).expect("premise: `/proc` numbers the case");
        let named = |pid| {
            let refused = names_process(&root, 0, pid, numbered);
            refused.expect_err("descriptor 0 reads as a process descriptor of the process")
        };
        refused_start();
        let other_kind = named(own).to_string();
        assert!(
            other_kind.ends_with(": its fdinfo holds the `Pid:` lines []"),
            "{other_kind}"
        );

        // SAFETY: `dup2` takes both descriptors by value. It makes
        // descriptor 0 a duplicate of `opened`, this process's own process
        // descriptor, which stays open across the call.
        let duplicated = unsafe { libc::dup2(opened, 0) };
        assert_eq!(
            duplicated,
            0,
            "premise: descriptor 0 duplicates a process descriptor: {}",
            io::Error::last_os_error()
        );
        refused_start();
        let other_process = named(libc::pid_t::try_from(stalled_id).unwrap()).to_string();
        assert!(
            other_process.ends_with(&format!(
                ": its fdinfo holds the `Pid:` lines {:?}",
                [format!("Pid:\t{own}")]
            )),
            "{other_process}"
        );

        let sent = signals_sent();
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
        assert_eq!(signals_sent() - sent, 1);
        assert!(!Path::new(&format!("/proc/{stalled_id}")).exists());
    });
}

#[test]
fn a_start_succeeds_where_the_null_signal_is_refused() {
    let id = "child::tests::a_start_succeeds_where_the_null_signal_is_refused";
    run(id, DEADLINE, || {
        let stalled = control("stall");
        refuses_signal_zero();
        let probed =
            send(stalled.descriptor().as_raw_fd(), 0).map_err(|error| error.raw_os_error());
        assert_eq!(
            probed,
            Err(Some(libc::EPERM)),
            "premise: the filter refuses signal 0"
        );

        let before = open_descriptors();
        let started = ExactChild::spawn(CONTROL, &[(SCENARIO, "pass")]);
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
        let probed = waits(stalled.descriptor().as_raw_fd()).map_err(|error| error.raw_os_error());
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
        let descriptor = stalled.descriptor().as_raw_fd();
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

fn refused_at_its_wait(id: &'static str, stalled: ExactChild, kind: io::ErrorKind) {
    {
        let before = (open_descriptors(), signals_sent());
        let started = ExactChild::spawn_through(noted, CONTROL, &[(SCENARIO, "pass")]);
        let spawned = SPAWNED.take();
        let Err(error) = started else {
            panic!("a start owns a descriptor through which its wait fails");
        };
        let Some(spawned) = spawned else {
            panic!("the start spawned no child: {error}");
        };
        let pid = libc::pid_t::try_from(spawned).unwrap();
        let mut unreaped = Unreaped {
            case: id,
            pid,
            status: None,
        };
        let after = (open_descriptors(), signals_sent());
        assert_eq!(error.kind(), kind, "{error}");
        let text = error.to_string();
        let returned: RawFd = text
            .strip_prefix(&format!(
                "open a process descriptor for child {pid}: `pidfd_open` returned "
            ))
            .and_then(|rest| rest.split_once(", through which no wait finds process "))
            .and_then(|(number, _)| number.parse().ok())
            .unwrap_or_else(|| panic!("{text}"));
        let mut held = before.0.clone();
        held.insert(returned);
        assert!(!before.0.contains(&returned), "{text}");
        assert_eq!(after, (held, before.1));
        let root = proc();
        names_process(&root, returned, pid, proc_numbers_caller(&root).unwrap())
            .unwrap_or_else(|error| panic!("behind the failed start: {error}"));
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
    }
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

const REFUSED: &str = "returned 0, which is refused as a descriptor number";

#[test]
fn only_a_positive_result_reads_as_a_descriptor_number() {
    // SAFETY: `close` takes a descriptor number by value, and -1 names none.
    let failed = unsafe { raw(libc::SYS_close, [-1, 0, 0, 0, 0, 0]) };
    assert_eq!(failed, -1, "premise: a close of -1 fails");
    assert_eq!(
        returned("close", failed).map_err(|error| error.raw_os_error()),
        Err(Some(libc::EBADF)),
        "a negative result does not read as the call's error"
    );
    assert_eq!(
        returned("openat2", 0).map_err(|error| (error.kind(), error.to_string())),
        Err((io::ErrorKind::InvalidData, format!("`openat2` {REFUSED}"))),
    );
    assert_eq!(returned("openat2", 1).ok(), Some(1));
    assert_eq!(returned("openat2", 7).ok(), Some(7));
    let past = libc::c_long::from(RawFd::MAX) + 1;
    assert!(
        returned("openat2", past).is_err(),
        "{past} reads as a number"
    );
}

#[test]
fn a_refused_open_leaves_its_descriptor_open() {
    let id = "child::tests::a_refused_open_leaves_its_descriptor_open";
    run(id, DEADLINE, || {
        let hold = |path: &str| fs::File::open(path).expect("premise: the case opens its holds");
        let mut status = hold("/proc/thread-self/status");
        let (of_proc, of_ns) = (hold("/proc"), hold("/proc/self/ns"));
        status
            .read_exact(&mut [0])
            .expect("premise: the status holds a byte");
        placed_at_zero(status.as_raw_fd());
        let before = (open_descriptors(), descriptor_zero());
        let outcome = control("pass").finish(Instant::now() + DEADLINE);
        assert!(credited(CONTROL, &outcome), "{outcome:?}");
        assert_eq!(
            (open_descriptors(), descriptor_zero()),
            before,
            "a start through genuine opens changes the descriptor table or descriptor 0"
        );
        let rows = [
            (
                "thread-self/fdinfo",
                FDINFO_LIMIT,
                "the entry is no regular file",
            ),
            ("thread-self/stat", 16, "the entry is longer than 16 bytes"),
        ];
        for (left, (name, limit, told)) in (1..).zip(rows) {
            let refused = record(&proc(), Path::new(name), limit).err();
            assert_eq!(
                refused.map(|error| error.to_string()).as_deref(),
                Some(told)
            );
            assert_eq!(
                open_descriptors().difference(&before.0).count(),
                left,
                "a record refused at \"{told}\" closes the number its open returned"
            );
        }
        let lists = || kind(0).is_ok_and(|(kind, _)| kind == libc::S_IFDIR);
        let reads = || read_through_zero().is_ok_and(|bytes| !bytes.is_empty());
        let started = || {
            let started = ExactChild::spawn_through(starts_nothing, CONTROL, &[]);
            started.err().map(|error| error.to_string())
        };
        let witnessed =
            |told: String, call: &dyn Fn() -> Option<String>, usable: &dyn Fn() -> bool| {
                let zero = || {
                    (
                        fs::read_link("/proc/thread-self/fd/0").ok(),
                        fs::read_to_string("/proc/thread-self/fdinfo/0").ok(),
                    )
                };
                let (table, before) = (open_descriptors(), zero());
                let refusal = call();
                assert_eq!(
                    zero(),
                    before,
                    "a refused open changes descriptor 0: {told}"
                );
                assert!(
                    usable(),
                    "a refused open leaves descriptor 0 unusable: {told}"
                );
                assert_eq!(refusal, Some(told));
                assert_eq!(open_descriptors(), table);
            };

        let name = "/proc/thread-self/comm";
        let named = fs::read(name).expect("premise: `/proc` shows the thread's name");
        let mut comm = fs::File::open(name).expect("premise: `/proc` shows the thread's name");
        let pipe = |text: &[u8]| {
            let (read, mut write) = io::pipe().expect("premise: the case makes a pipe");
            write.write_all(text).unwrap();
            read
        };
        let (of_record, of_root) = (pipe(b"record"), pipe(b"root"));
        let (of_chain, of_premise) = (pipe(b"chain"), pipe(b"premise"));
        let outside = fs::File::open(std::env::current_exe().unwrap())
            .expect("premise: the case opens its own executable");
        let long = fs::File::open("/proc/thread-self/stat")
            .expect("premise: `/proc` shows the thread's state");
        let slash = fs::File::open("/").expect("premise: the case opens the root directory");
        let refused = |told: &str| {
            let started = ExactChild::spawn_through(unspawned, CONTROL, &[(SCENARIO, "pass")]);
            let Err(error) = started else {
                panic!("a start owns descriptor 0, the value a filter answered for an open");
            };
            assert_eq!(
                (error.kind(), error.to_string().as_str()),
                (io::ErrorKind::InvalidData, told)
            );
        };

        answered(&[libc::SYS_openat2], libc::SECCOMP_RET_ERRNO);
        let status_refused = format!("read the caller's status in `/proc`: `openat2` {REFUSED}");
        witnessed(status_refused.clone(), &started, &reads);
        placed_at_zero(of_record.as_raw_fd());
        let held = open_descriptors();
        refused(&status_refused);
        assert_eq!(
            read_through_zero().map_err(|error| error.raw_os_error()),
            Ok(b"record".to_vec()),
            "a start refused ahead of the record's kind check closes descriptor 0"
        );
        assert_eq!(open_descriptors(), held);

        placed_at_zero(comm.as_raw_fd());
        refused(&status_refused);
        assert_eq!(
            read_through_zero().map_err(|error| error.raw_os_error()),
            Ok(named.clone()),
            "a start refused ahead of the record's text check closes descriptor 0"
        );
        assert_eq!(open_descriptors(), held);

        let link = format!("\"/proc/{}/ns/user\"", std::process::id());
        let unread = format!("premise: {link} is unread: `openat2` {REFUSED}");
        placed_at_zero(of_ns.as_raw_fd());
        witnessed(unread.clone(), &|| user_namespace().err(), &lists);
        placed_at_zero(comm.as_raw_fd());
        comm.rewind().unwrap();
        assert_eq!(user_namespace(), Err(unread.clone()));
        assert_eq!(
            read_through_zero().map_err(|error| error.raw_os_error()),
            Ok(named),
            "a namespace directory refused ahead of its kind check closes descriptor 0"
        );
        assert_eq!(open_descriptors(), held);
        placed_at_zero(slash.as_raw_fd());
        assert_eq!(user_namespace(), Err(unread));
        assert_eq!(
            fs::read_link("/proc/thread-self/fd/0").ok(),
            Some(PathBuf::from("/")),
            "a namespace directory refused ahead of its type check closes descriptor 0"
        );
        assert_eq!(open_descriptors(), held);

        answered_where(
            libc::SYS_openat,
            2,
            u32::try_from(ROOT_FLAGS).unwrap(),
            libc::SECCOMP_RET_ERRNO,
        );
        placed_at_zero(of_proc.as_raw_fd());
        witnessed(
            format!("open `/proc`: `openat` {REFUSED}"),
            &started,
            &lists,
        );
        placed_at_zero(slash.as_raw_fd());
        let unread = format!("premise: \"/\" is unread: `openat` {REFUSED}");
        witnessed(unread.clone(), &|| standing(Path::new("/")).err(), &lists);
        placed_at_zero(of_root.as_raw_fd());
        refused(&format!("open `/proc`: `openat` {REFUSED}"));
        assert_eq!(
            read_through_zero().map_err(|error| error.raw_os_error()),
            Ok(b"root".to_vec()),
            "a start refused ahead of the root's kind check closes descriptor 0"
        );
        assert_eq!(open_descriptors(), held);

        placed_at_zero(of_chain.as_raw_fd());
        assert_eq!(standing(Path::new("/")).map(|read| read.mount), Err(unread));
        assert_eq!(
            read_through_zero().map_err(|error| error.raw_os_error()),
            Ok(b"chain".to_vec()),
            "a chain directory refused ahead of its kind check closes descriptor 0"
        );
        assert_eq!(open_descriptors(), held);

        answered_where(
            libc::SYS_openat,
            2,
            u32::try_from(PREMISE_FLAGS).unwrap(),
            libc::SECCOMP_RET_ERRNO,
        );
        placed_at_zero(of_premise.as_raw_fd());
        let unread = format!("premise: {OVERFLOW:?} is unread: `openat` {REFUSED}");
        assert_eq!(overflow_user(), Err(unread.clone()));
        assert_eq!(
            read_through_zero().map_err(|error| error.raw_os_error()),
            Ok(b"premise".to_vec()),
            "a premise record refused ahead of its kind check closes descriptor 0"
        );
        assert_eq!(open_descriptors(), held);

        let zero = || fs::read_link("/proc/thread-self/fd/0").ok();
        for witness in [&outside, &long] {
            placed_at_zero(witness.as_raw_fd());
            let named = zero();
            assert!(named.is_some(), "premise: descriptor 0 names a file");
            assert_eq!(overflow_user(), Err(unread.clone()));
            assert_eq!(
                zero(),
                named,
                "a premise record refused ahead of its type or length check closes descriptor 0"
            );
            assert_eq!(open_descriptors(), held);
        }

        let denied = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EACCES).unwrap();
        answered_where(
            libc::SYS_openat,
            2,
            u32::try_from(ROOT_FLAGS).unwrap(),
            denied,
        );
        let error = io::Error::from_raw_os_error(libc::EACCES);
        assert_eq!(
            proc_root()
                .map_err(|refused| (refused.kind(), refused.to_string()))
                .err(),
            Some((error.kind(), format!("open `/proc`: {error}"))),
            "a failed open of `/proc` returns another error than the call's own"
        );
    });
}

const PREMISE_FLAGS: libc::c_int =
    libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY | libc::O_CLOEXEC;

fn state_of(pid: u32) -> Option<char> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, state) = stat.rsplit_once(") ")?;
    state.chars().next()
}

/// `ended` tests whether `wait` can report the child's exit.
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

#[test]
fn a_cleanup_behind_a_refused_kill_returns_inside_its_bound() {
    let id = "child::tests::a_cleanup_behind_a_refused_kill_returns_inside_its_bound";
    run(id, DEADLINE, || {
        let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap();
        answered(&[libc::SYS_pidfd_send_signal], refusal);
        let slack = Duration::from_secs(5);
        let held_as = |scenario: &str| {
            let child = ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, scenario)])
                .unwrap_or_else(|error| panic!("a start fails where signals are refused: {error}"));
            let release = HELD.take().expect("the start made the child's pipe");
            (child, release)
        };
        let held_child = || held_as("release");

        let (child, release) = held_as("chatter");
        let pid = child.id();
        let probed = send(child.descriptor().as_raw_fd(), 0).map_err(|error| error.raw_os_error());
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
            format!("{outcome:?}").starts_with("left running behind a refused kill\n"),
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

fn prompted_child() -> (ExactChild, io::PipeWriter) {
    let child = ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, "prompted")])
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
        let child = ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, "release")])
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

        let child = ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, "release")])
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
        let started = ExactChild::spawn_through(starts_nothing, CONTROL, &[(SCENARIO, "pass")]);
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
        let child = Command::new("true")
            .spawn()
            .expect("premise: `true` starts");
        let pid = child.id();
        let opened = opens(libc::pid_t::try_from(pid).unwrap());
        assert!(
            opened > 0,
            "premise: the case opens a process descriptor for its child: {}",
            io::Error::last_os_error()
        );
        // SAFETY: `opened` is the positive number that the `pidfd_open`
        // above returned, and the case holds no other owner of it.
        let descriptor = unsafe { OwnedFd::from_raw_fd(RawFd::try_from(opened).unwrap()) };
        exits(pid);
        let kept = reap_unreaped(Some(super::Started { child, descriptor }));
        assert!(!kept, "the handoff reports a child it reaped as kept");
        assert_eq!(
            (unreaped(), state_of(pid)),
            (0, None),
            "the handoff lists child {pid}, which has exited, or leaves it unreaped"
        );
    });
}

fn starts_nothing(_: &mut Command) -> io::Result<Child> {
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
        let child = ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, "release")])
            .unwrap_or_else(|error| panic!("a start fails where signals are refused: {error}"));
        let release = HELD.take().expect("the start made the child's pipe");
        let pid = child.id();
        drop(child);
        assert_eq!(unreaped(), 1, "premise: the cleanup lists its child");
        let traced = Word::from(libc::pid_t::try_from(pid).unwrap());
        let ptrace = |request: libc::c_uint| {
            // SAFETY: each request of the case takes the process ID by
            // value. `PTRACE_SEIZE` requires a zero address and takes zero
            // as an empty option mask. `PTRACE_INTERRUPT` ignores both
            // words. `PTRACE_DETACH` ignores the address and takes zero to
            // suppress signal injection.
            let done = unsafe { raw(libc::SYS_ptrace, [Word::from(request), traced, 0, 0, 0, 0]) };
            (done, io::Error::last_os_error())
        };
        let later_start = || {
            ExactChild::spawn_through(starts_nothing, CONTROL, &[(SCENARIO, "pass")])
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
        let child = ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, "release")])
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
    let written = |signal, code| Written { signal, code };
    for code in [libc::CLD_EXITED, libc::CLD_KILLED, libc::CLD_DUMPED] {
        assert!(
            written(libc::SIGCHLD, code).ended(),
            "a `SIGCHLD` record with the exit code {code} keeps a kept child"
        );
        assert!(!written(0, code).ended(), "signal 0 with the code {code}");
        assert!(
            !written(UNWRITTEN, code).ended(),
            "an unwritten signal number with the code {code}"
        );
    }
    for code in [libc::CLD_TRAPPED, libc::CLD_STOPPED, libc::CLD_CONTINUED, 0] {
        assert!(
            !written(libc::SIGCHLD, code).ended(),
            "a `SIGCHLD` record with the code {code} takes a kept child out"
        );
    }
}

#[test]
fn only_one_parent_line_of_the_caller_passes() {
    let status = |lines: &str| format!("Name:\tcase\nTgid:\t9\n{lines}TracerPid:\t7\n");
    assert!(child_of(&status("PPid:\t7\n"), 7));
    let named_in_other_bytes = String::from_utf8_lossy(b"Name:\t\xff\nPPid:\t7\n");
    assert!(child_of(&named_in_other_bytes, 7));
    for refused in [
        "PPid:\t8\n",
        "PPid:\t70\n",
        "PPid:\t7\nPPid:\t7\n",
        "PPid:\t8\nPPid:\t7\n",
        "PPid:\t7\nPPid:\t8\n",
        "PPid: 7\n",
        "PPid:\t7 \n",
        "",
    ] {
        assert!(!child_of(&status(refused), 7), "{refused:?}");
    }
}

#[test]
fn a_process_the_caller_traces_and_did_not_spawn_is_refused() {
    let id = "child::tests::a_process_the_caller_traces_and_did_not_spawn_is_refused";
    run(id, DEADLINE, || {
        let mut bearer = ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, "bears")]).unwrap();
        let until = Instant::now() + DEADLINE;
        let borne: libc::pid_t = loop {
            let line = bearer
                .next_report(until)
                .expect("premise: the control child reports its child inside the deadline");
            if let Some(pid) = line.strip_prefix("bore ") {
                break pid.parse().expect("premise: the report holds a process ID");
            }
        };
        let mut unwaited = None;
        let release = HELD.take();
        let (root, own) = (proc(), std::process::id());
        let numbered = proc_numbers_caller(&root).unwrap();
        let direct = open_descriptor(bearer.id(), &root, numbered);
        drop(direct.unwrap_or_else(|error| panic!("a direct child is refused: {error}")));

        let named = RawFd::try_from(opens(borne)).unwrap();
        assert!(
            named > 0,
            "premise: the case opens a process descriptor for process {borne}: {}",
            io::Error::last_os_error()
        );
        // SAFETY: `named` is the new descriptor that the `pidfd_open` above
        // returned. The caller transfers sole ownership of `named` to the
        // `OwnedFd`.
        let named = unsafe { OwnedFd::from_raw_fd(named) };
        let untraced = waits(named.as_raw_fd()).map_err(|error| error.raw_os_error());
        assert_eq!(
            untraced,
            Err(Some(libc::ECHILD)),
            "premise: no wait finds a process of another parent"
        );
        let seize = Word::from(libc::PTRACE_SEIZE);
        // SAFETY: `PTRACE_SEIZE` takes the process ID by value, ignores the
        // address and reads the data word as options, here none.
        let seized = unsafe { raw(libc::SYS_ptrace, [seize, Word::from(borne), 0, 0, 0, 0]) };
        let refusal = io::Error::last_os_error();
        if seized != 0 && refusal.raw_os_error() == Some(libc::EPERM) {
            eprintln!("not run: this host refuses the trace of a descendant: {refusal}");
        } else {
            assert_eq!(
                seized, 0,
                "premise: the case traces process {borne}: {refusal}"
            );
            unwaited = Some(Unreaped {
                case: id,
                pid: borne,
                status: None,
            });
            waits(named.as_raw_fd()).expect("premise: a wait finds a process the caller traces");
            names_process(&root, named.as_raw_fd(), borne, numbered)
                .expect("premise: the descriptor names the traced process");

            let before = open_descriptors();
            let adopted = open_descriptor(u32::try_from(borne).unwrap(), &root, numbered);
            let Err(error) = adopted else {
                panic!("a start owns a descriptor of a process that another process spawned");
            };
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{error}");
            let text = error.to_string();
            let parent = [format!("PPid:\t{}", bearer.id())];
            let returned: RawFd = text
                .strip_prefix("`pidfd_open` returned ")
                .and_then(|rest| {
                    rest.strip_suffix(&format!(
                        " for process {borne}, which is no child of process {own}: its status \
                         holds the `PPid:` lines {parent:?}"
                    ))
                })
                .and_then(|number| number.parse().ok())
                .unwrap_or_else(|| panic!("{text}"));
            assert!(!before.contains(&returned), "{text}");
            let left: Vec<RawFd> = open_descriptors().difference(&before).copied().collect();
            let [status] = left
                .iter()
                .filter(|number| **number != returned)
                .collect::<Vec<_>>()[..]
            else {
                panic!("the refusal leaves the descriptors {left:?} beside the earlier ones");
            };
            assert!(left.contains(&returned), "{left:?}");
            assert_eq!(
                fs::read_link(format!("/proc/thread-self/fd/{status}")).ok(),
                Some(PathBuf::from(format!("/proc/{borne}/status"))),
                "the refusal leaves a descriptor of another file than the refused status"
            );
            names_process(&root, returned, borne, numbered)
                .unwrap_or_else(|error| panic!("behind the refusal: {error}"));
        }

        drop(release);
        if let Some(mut traced) = unwaited {
            traced
                .reap()
                .unwrap_or_else(|outstanding| panic!("{outstanding}"));
        }
        let outcome = bearer.finish(Instant::now() + DEADLINE);
        assert!(credited(CONTROL, &outcome), "{outcome:?}");
    });
}

#[test]
fn only_a_leading_pid_line_of_the_wanted_process_passes() {
    let head = "pos:\t0\nflags:\t02000002\nmnt_id:\t4\n";
    for genuine in [
        format!("{head}ino:\t51234\nPid:\t123\nNSpid:\t123\n"),
        format!("{head}Pid:\t123\n"),
        format!("{head}ino:\t7\nlock:\t1: FLOCK  ADVISORY  WRITE 9 00:0e:7 0 EOF\nPid:\t123\n"),
    ] {
        assert!(names_pid(&genuine, 123), "{genuine:?}");
    }
    let dma_buf_named_with_the_line =
        format!("{head}ino:\t9\nsize:\t4096\ncount:\t1\nexp_name:\tudmabuf\nname:\tx\nPid:\t123\n");
    for refused in [
        dma_buf_named_with_the_line,
        format!("{head}ino:\t9\nPid:\t1234\nNSpid:\t1234\n"),
        format!("{head}ino:\t9\nPid:\t-1\nNSpid:\t-1\n"),
        format!("{head}ino:\t9\nPid:\t123\nPid:\t123\n"),
        format!("{head}ino:\t9\nNSpid:\t123\n"),
        format!("{head}ino:\t9\nPid: 123\n"),
        format!("{head}ino:\t9\n"),
    ] {
        assert!(!names_pid(&refused, 123), "{refused:?}");
    }
}

/// `Tgid:` must match the caller's TGID. When present, `NStgid:` must
/// contain that ID alone.
#[test]
fn only_a_status_of_the_callers_own_namespace_passes() {
    let status = |lines: &str| format!("Name:\tcase\nUmask:\t0022\n{lines}Threads:\t1\n");
    assert!(in_own_namespace(
        &status("Tgid:\t7\nPid:\t7\nNStgid:\t7\nNSpid:\t7\n"),
        7
    ));
    assert!(in_own_namespace(&status("Tgid:\t7\nPid:\t7\n"), 7));
    let named_in_other_bytes = String::from_utf8_lossy(b"Name:\t\xff\nTgid:\t7\nNStgid:\t7\n");
    assert!(in_own_namespace(&named_in_other_bytes, 7));
    for refused in [
        "Tgid:\t900\nPid:\t900\nNStgid:\t900\t7\nNSpid:\t900\t7\n",
        "Tgid:\t7\nPid:\t7\nNStgid:\t7\t7\nNSpid:\t7\t7\n",
        "Tgid:\t8\nPid:\t8\nNStgid:\t8\nNSpid:\t8\n",
        "Pid:\t7\nNStgid:\t7\n",
        "",
    ] {
        assert!(!in_own_namespace(&status(refused), 7), "{refused:?}");
    }
}

#[test]
fn a_number_with_no_fdinfo_fails_the_check_with_the_reads_error() {
    let error =
        names_process(&proc(), i32::MAX, 1, 0).expect_err("no descriptor stands at that number");
    assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}");
    assert!(
        error.to_string().starts_with(&format!(
            "`pidfd_open` returned {}, whose fdinfo is unread: ",
            i32::MAX
        )),
        "{error}"
    );
}

/// `Users` supplies the caller and overflow UIDs and the namespace context
/// for the directory ownership check.
#[derive(Clone, Copy)]
struct Users {
    caller: u32,
    overflow: u32,
    /// True where the calling process's user namespace is the initial one,
    /// so user 0 is the host's root.
    root: bool,
}

impl Users {
    fn read() -> Result<Self, String> {
        let mapping = premise_file(Path::new(MAPPING), 16 << 10)?;
        Ok(Self {
            caller: caller(),
            overflow: overflow_user()?,
            root: hosts_root(&mapping, Some(user_namespace()?)),
        })
    }
}

fn keeps_entries(owner: u32, mode: u32, users: Users) -> bool {
    owner != users.overflow
        && (owner == users.caller || (owner == 0 && users.root))
        && (mode & 0o1000 != 0 || mode & 0o022 == 0)
}

const MAPPING: &str = "/proc/thread-self/uid_map";

/// The initial user namespace shows one mapping line: ID 0 onto ID 0 for
/// 4294967295 IDs.
fn initial(mapping: &[u8]) -> bool {
    std::str::from_utf8(mapping)
        .ok()
        .and_then(|text| text.strip_suffix('\n'))
        .is_some_and(|line| {
            let fields = line.split(' ').filter(|field| !field.is_empty());
            fields.eq(["0", "0", "4294967295"])
        })
}

/// The kernel gives the initial user namespace this inode number.
const INITIAL_USER_NAMESPACE: u64 = 0xEFFF_FFFD;

/// `namespace` is the inode number on the calling process's `ns/user`
/// link. With `None`, `hosts_root` returns `false`.
fn hosts_root(mapping: &[u8], namespace: Option<u64>) -> bool {
    initial(mapping) && namespace == Some(INITIAL_USER_NAMESPACE)
}

fn numbered(link: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(link).ok()?;
    let digits = text.strip_prefix("user:[")?.strip_suffix(']')?;
    let plain = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
    plain.then(|| digits.parse().ok())?
}

/// The held `ns` descriptor anchors the final `user` lookup to the
/// directory checked by `in_proc`.
fn user_namespace() -> Result<u64, String> {
    let name = format!("{}/ns", std::process::id());
    let unread = |error: io::Error| format!("premise: \"/proc/{name}/user\" is unread: {error}");
    let root = proc_root().map_err(unread)?;
    let dir = CString::new(name.as_str()).expect("a decimal name holds no NUL byte");
    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: All-zero bytes form a valid `open_how`.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = u64::from(flags.cast_unsigned());
    how.resolve = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_XDEV;
    let size = Word::try_from(size_of::<libc::open_how>()).unwrap();
    // SAFETY: `openat2` reads the NUL-terminated `dir` and `how`, whose
    // size the fourth word gives; both live through the call. `root` keeps
    // its descriptor open across the call.
    let held = unsafe {
        raw(
            libc::SYS_openat2,
            [
                Word::from(root.as_raw_fd()),
                dir.as_ptr() as usize as Word,
                (&raw const how) as usize as Word,
                size,
                0,
                0,
            ],
        )
    };
    let held = returned("openat2", held).map_err(unread)?;
    if kind(held).map_err(unread)?.0 != libc::S_IFDIR {
        return Err(unread(io::Error::other("the entry is no directory")));
    }
    in_proc(held).map_err(unread)?;
    // SAFETY: `held` is the new descriptor that the `openat2` above
    // returned. The caller transfers sole ownership of `held` to the
    // `OwnedFd`.
    let held = unsafe { OwnedFd::from_raw_fd(held) };
    let mut link = [0_u8; 64];
    // SAFETY: `readlinkat` reads the NUL-terminated name and writes at most
    // 64 bytes to `link`. `held` keeps its descriptor open across the call.
    let length = unsafe {
        libc::readlinkat(
            held.as_raw_fd(),
            c"user".as_ptr(),
            link.as_mut_ptr().cast(),
            link.len(),
        )
    };
    let length = usize::try_from(length).map_err(|_| unread(io::Error::last_os_error()))?;
    numbered(&link[..length]).ok_or_else(|| {
        format!(
            "premise: \"/proc/{name}/user\" names a user namespace by its number: {:?}",
            String::from_utf8_lossy(&link[..length])
        )
    })
}

const OVERFLOW: &str = "/proc/sys/kernel/overflowuid";

fn overflow_user() -> Result<u32, String> {
    overflow_user_at(Path::new(OVERFLOW))
}

fn overflow_user_at(path: &Path) -> Result<u32, String> {
    let text = premise_file(path, 16)?;
    std::str::from_utf8(&text)
        .ok()
        .and_then(|text| text.strip_suffix('\n'))
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|digits| digits.parse().ok())
        .ok_or_else(|| format!("premise: {path:?} holds a user ID and one line feed"))
}

struct Standing {
    owner: u32,
    mode: u32,
    mount: u64,
}

fn opened_at(path: &Path, flags: libc::c_int) -> io::Result<RawFd> {
    let name = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: `openat` reads the NUL-terminated `name`, which lives
    // through the call.
    let number = unsafe {
        raw(
            libc::SYS_openat,
            [
                Word::from(libc::AT_FDCWD),
                name.as_ptr() as usize as Word,
                Word::from(flags),
                0,
                0,
                0,
            ],
        )
    };
    returned("openat", number)
}

fn standing(dir: &Path) -> Result<Standing, String> {
    let unread = |error: io::Error| format!("premise: {dir:?} is unread: {error}");
    let held = opened_at(dir, ROOT_FLAGS).map_err(unread)?;
    let wanted = libc::STATX_TYPE | libc::STATX_MODE | libc::STATX_UID | libc::STATX_MNT_ID;
    // SAFETY: All-zero bytes form a valid `libc::statx`.
    let mut read: libc::statx = unsafe { std::mem::zeroed() };
    // SAFETY: with `AT_EMPTY_PATH` the call reads the empty NUL-terminated
    // path and answers for `held`, which stays open across the call. It
    // writes `read`, storage for one `statx`.
    let done = unsafe {
        libc::statx(
            held,
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            wanted,
            &raw mut read,
        )
    };
    if done != 0 {
        return Err(unread(io::Error::last_os_error()));
    }
    if read.stx_mask & wanted != wanted {
        return Err(unread(io::Error::other(
            "the kernel gives no owner, mode or mount ID",
        )));
    }
    let mode = u32::from(read.stx_mode);
    if mode & libc::S_IFMT != libc::S_IFDIR {
        return Err(unread(io::Error::other("the entry is no directory")));
    }
    // SAFETY: `opened_at` must transfer exclusive ownership of an open
    // `held` to `standing` for `OwnedFd::from_raw_fd` to take ownership.
    drop(unsafe { OwnedFd::from_raw_fd(held) });
    Ok(Standing {
        owner: read.stx_uid,
        mode,
        mount: read.stx_mnt_id,
    })
}

/// `walked` visits `root` and its ancestors outermost first. Each visit
/// opens the directory once.
fn walked(
    root: &Path,
    mut holds: impl FnMut(&Path, &Standing) -> Result<(), String>,
) -> Result<(), String> {
    let mut chain: Vec<&Path> = root.ancestors().collect();
    chain.reverse();
    chain
        .into_iter()
        .try_for_each(|dir| holds(dir, &standing(dir)?))
}

fn kept(dir: &Path, read: &Standing, users: Users) -> Result<(), String> {
    let owner = read.owner;
    if read.mode & libc::S_IFMT == libc::S_IFDIR && keeps_entries(owner, read.mode, users) {
        return Ok(());
    }
    let owner = if owner == users.overflow {
        "the kernel's overflow user"
    } else if owner == users.caller {
        "the case's user"
    } else if owner == 0 && users.root {
        "root"
    } else if owner == 0 {
        "user 0 of a user namespace other than the initial one"
    } else {
        "another user"
    };
    Err(format!(
        "premise: {dir:?} stands on the way to the scratch root with mode {:o}, owned by {owner}",
        read.mode
    ))
}

fn kept_chain(root: &Path, users: Users) -> Result<(), String> {
    walked(root, |dir, read| kept(dir, read, users))
}

/// `setfsuid` returns the thread's previous file-system user ID as a C
/// `int`, whose bits are the kernel's unsigned ID. The all-ones value is
/// the kernel's invalid ID.
fn agree(returned: libc::c_int, effective: libc::uid_t) -> bool {
    returned != -1 && returned.cast_unsigned() == effective
}

fn caller() -> u32 {
    // SAFETY: `geteuid` takes no argument. `setfsuid` takes its ID by
    // value, and `libc::uid_t::MAX` leaves the thread's file-system user
    // ID unchanged; the call returns that ID.
    let (effective, filesystem) = unsafe { (libc::geteuid(), libc::setfsuid(libc::uid_t::MAX)) };
    assert!(
        agree(filesystem, effective),
        "premise: the thread's effective and file-system user IDs agree"
    );
    effective
}

/// A case's private directory in the scratch root, created with mode 0700
/// less the umask.
struct Scratch {
    dir: PathBuf,
    names: &'static [&'static str],
}

const LOCAL: [&str; 8] = [
    "xfs", "tmpfs", "ext4", "btrfs", "zfs", "f2fs", "bcachefs", "overlay",
];

const MOUNTS: &str = "/proc/self/mountinfo";

fn premise_file(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    opened_at(path, PREMISE_FLAGS)
        .and_then(|held| {
            regular(held)?;
            in_proc(held)?;
            let bytes = bounded(held, limit)?;
            // SAFETY: `opened_at` must transfer exclusive ownership of an
            // open `held` to `premise_file` for `OwnedFd::from_raw_fd` to
            // take ownership.
            drop(unsafe { OwnedFd::from_raw_fd(held) });
            Ok(bytes)
        })
        .map_err(|error| format!("premise: {path:?} is unread: {error}"))
}

fn mount_info_at(path: &Path) -> Result<Vec<u8>, String> {
    premise_file(path, 16 << 20)
}

fn mount_info() -> Result<Vec<u8>, String> {
    mount_info_at(Path::new(MOUNTS))
}

struct Mount {
    id: u64,
    kind: String,
    idmapped: bool,
}

/// A mount point is absolute, and each backslash in it starts an escape of
/// three octal digits.
fn escaped_path(point: &[u8]) -> bool {
    let octal = |digits: &[u8]| digits.iter().all(|digit| (b'0'..=b'7').contains(digit));
    let mut rest = point;
    if rest.first() != Some(&b'/') {
        return false;
    }
    while let Some(at) = rest.iter().position(|byte| *byte == b'\\') {
        if !rest.get(at + 1..at + 4).is_some_and(octal) {
            return false;
        }
        rest = &rest[at + 4..];
    }
    true
}

fn mounts(info: &[u8]) -> Result<Vec<Mount>, String> {
    let record = |line: &[u8]| {
        let fields: Vec<&[u8]> = line.split(|byte| *byte == b' ').collect();
        let separator = fields.iter().position(|field| *field == b"-")?;
        if separator < 6
            || fields.len() != separator + 4
            || fields.iter().any(|field| field.is_empty())
        {
            return None;
        }
        let id = std::str::from_utf8(fields[0]).ok()?;
        let id = id
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| id.parse().ok())??;
        if !escaped_path(fields[4]) {
            return None;
        }
        let kind = std::str::from_utf8(fields[separator + 1]).ok()?;
        let mut options = fields[5].split(|byte| *byte == b',');
        Some(Mount {
            id,
            kind: kind.to_owned(),
            idmapped: options.any(|option| option == b"idmapped"),
        })
    };
    let Some(records) = info.strip_suffix(b"\n") else {
        return Err(format!(
            "premise: {MOUNTS} ends with the line feed of its last record"
        ));
    };
    records
        .split(|byte| *byte == b'\n')
        .map(|line| {
            record(line).ok_or_else(|| {
                format!(
                    "premise: {MOUNTS} holds a line that is no mount record: {:?}",
                    String::from_utf8_lossy(line)
                )
            })
        })
        .collect()
}

fn mount_id(dir: &Path) -> Result<u64, String> {
    standing(dir).map(|read| read.mount)
}

fn admitted(mounts: &[Mount], id: u64, dir: &Path) -> Result<(), String> {
    let mut records = mounts.iter().filter(|mount| mount.id == id);
    let (Some(mount), None) = (records.next(), records.next()) else {
        return Err(format!(
            "premise: {MOUNTS} holds one record of mount {id}, on which {dir:?} stands"
        ));
    };
    if mount.idmapped {
        return Err(format!(
            "premise: {dir:?} stands on the way to the scratch root on an ID-mapped mount, which \
             shows translated owners"
        ));
    }
    let kind = &mount.kind;
    if !LOCAL.contains(&kind.as_str()) {
        return Err(format!(
            "premise: {dir:?} stands on the way to the scratch root on a file system of kind \
             {kind:?}, and the fixture admits the kinds {LOCAL:?}"
        ));
    }
    Ok(())
}

fn local_chain(root: &Path, mounts: &[Mount]) -> Result<(), String> {
    walked(root, |dir, read| admitted(mounts, read.mount, dir))
}

impl Scratch {
    fn new(case: &str, names: &'static [&'static str]) -> Self {
        let root = fs::canonicalize(std::env::temp_dir())
            .unwrap_or_else(|error| panic!("premise: the scratch root resolves: {error}"));
        Users::read()
            .and_then(|users| Self::beneath(&root, users, &mount_info()?, case, names))
            .unwrap_or_else(|premise| panic!("{premise}"))
    }

    fn beneath(
        root: &Path,
        users: Users,
        info: &[u8],
        case: &str,
        names: &'static [&'static str],
    ) -> Result<Self, String> {
        let mounts = mounts(info)?;
        walked(root, |dir, read| {
            kept(dir, read, users)?;
            admitted(&mounts, read.mount, dir)
        })?;
        let fresh = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = root.join(format!(
            "kept-threads-{case}-{}-{fresh}",
            std::process::id()
        ));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|error| format!("premise: the scratch directory is new: {error}"))?;
        Ok(Self { dir, names })
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for name in self.names {
            let entry = self.dir.join(name);
            let _ = fs::remove_file(&entry).or_else(|_| fs::remove_dir(&entry));
        }
        let _ = fs::remove_dir(&self.dir);
    }
}

fn fifo_at(fifo: &Path) {
    let name = CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated path that lives through the
    // call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    let refused_fifo = io::Error::last_os_error();
    assert_eq!(made, 0, "premise: the case makes a FIFO: {refused_fifo}");
}

#[test]
fn the_premise_readers_refuse_a_fifo_without_waiting_for_a_writer() {
    let scratch = Scratch::new("readers", &["fifo"]);
    let fifo = scratch.dir.join("fifo");
    fifo_at(&fifo);
    let (told, read) = std::sync::mpsc::channel();
    let path = fifo.clone();
    let readers = std::thread::spawn(move || {
        let overflow = overflow_user_at(&path).map(|_| ());
        let mounts = mount_info_at(&path).map(|_| ());
        let _ = told.send((overflow, mounts));
    });
    let answered = read.recv_timeout(Duration::from_secs(20));
    if answered.is_err() {
        let _writer = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo);
        let _ = readers.join();
        panic!("a premise reader waits for a writer of {fifo:?}");
    }
    readers.join().unwrap();
    let refused = Err(format!(
        "premise: {fifo:?} is unread: the entry is no regular file"
    ));
    assert_eq!(answered.ok(), Some((refused.clone(), refused)));
}

fn create_new(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

fn created(path: &Path, text: &str) {
    let mut file =
        create_new(path).unwrap_or_else(|error| panic!("premise: {path:?} is new: {error}"));
    file.write_all(text.as_bytes()).unwrap();
}

#[test]
fn a_scratch_file_that_already_stands_fails_its_creation() {
    let scratch = Scratch::new("taken", &["file"]);
    let file = scratch.dir.join("file");
    created(&file, "first");
    let second = create_new(&file).map(|_| ()).map_err(|error| error.kind());
    assert_eq!(second, Err(io::ErrorKind::AlreadyExists));
    assert_eq!(fs::read(&file).unwrap(), b"first");
}

#[test]
fn the_one_record_of_a_mount_gives_its_kind() {
    let info = b"21 1 8:1 / / rw,relatime shared:1 - xfs /dev/a rw\n\
        22 21 0:30 / /tmp rw - fuse.sshfs host:/tmp rw\n\
        23 21 0:40 / /mnt/a\\040b rw shared:2 master:1 - nfs4 host:/x rw\n\
        24 21 0:41 / /var/lib/c rw - overlay overlay rw,lowerdir=/l\n\
        25 21 0:42 /sub /srv/data rw - 9p share rw\n\
        26 21 0:43 / /a rw - xfs /dev/b rw\n\
        26 21 0:44 / /b rw - xfs /dev/c rw\n\
        28 21 0:45 / /m rw,relatime,idmapped - ext4 /dev/d rw\n\
        29 21 0:46 / /n rw,relatime - ext4 /dev/e rw\n";
    let table = mounts(info).unwrap();
    let dir = Path::new("/case");
    let refused = |id: u64, kind: &str| {
        let told = format!(
            "premise: {dir:?} stands on the way to the scratch root on a file system of kind \
             {kind:?}, and the fixture admits the kinds {LOCAL:?}"
        );
        assert_eq!(admitted(&table, id, dir), Err(told));
    };
    assert_eq!(admitted(&table, 21, dir), Ok(()));
    assert_eq!(admitted(&table, 24, dir), Ok(()));
    assert_eq!(admitted(&table, 29, dir), Ok(()));
    assert_eq!(
        admitted(&table, 28, dir),
        Err(format!(
            "premise: {dir:?} stands on the way to the scratch root on an ID-mapped mount, which \
             shows translated owners"
        ))
    );
    refused(22, "fuse.sshfs");
    refused(23, "nfs4");
    refused(25, "9p");
    for id in [26, 27] {
        assert_eq!(
            admitted(&table, id, dir),
            Err(format!(
                "premise: {MOUNTS} holds one record of mount {id}, on which {dir:?} stands"
            ))
        );
    }
    for malformed in [
        &b"21 1 8:1 / / rw xfs /dev/a rw\n"[..],
        b"21 1 8:1 / - xfs /dev/a rw\n",
        b"21 1 8:1 / / rw -\n",
        b"21 1 8:1 / / rw - xfs\n",
        b"21 1 8:1 / / rw - xfs /dev/a\n",
        b"21 1 8:1 / / rw - xfs /dev/a rw more\n",
        b"+21 1 8:1 / / rw - xfs /dev/a rw\n",
        b"21 1 8:1 / / rw - xfs /dev/a rw\n\n",
        b"21 1 8:1 / / rw - xfs /dev/a rw",
        b"21 1 8:1 / mnt rw - xfs /dev/a rw\n",
        b"21 1 8:1 / /mnt/a\\04 rw - xfs /dev/a rw\n",
        b"21 1 8:1 / /mnt/a\\048b rw - xfs /dev/a rw\n",
        b"",
    ] {
        assert!(
            mounts(malformed).is_err(),
            "{:?}",
            String::from_utf8_lossy(malformed)
        );
    }
}

#[test]
fn a_scratch_fixture_makes_nothing_on_a_file_system_outside_its_kinds() {
    let scratch = Scratch::new("kinds", &["inner"]);
    let inner = scratch.dir.join("inner");
    fs::DirBuilder::new().mode(0o700).create(&inner).unwrap();
    let info = mount_info().unwrap();
    let users = Users::read().unwrap();
    let made = Scratch::beneath(&inner, users, &info, "control", &[])
        .map(|control| control.dir.clone())
        .expect("premise: the control stands on an admitted kind");
    let left = fs::symlink_metadata(&made).map_err(|error| error.kind());
    assert_eq!(left.err(), Some(io::ErrorKind::NotFound), "{made:?}");

    let pinned = UNIX_EPOCH + Duration::from_secs(86_400);
    let held = fs::File::open(&inner).unwrap();
    held.set_modified(pinned)
        .expect("premise: the case sets its directory's time");
    let root = mount_id(Path::new("/")).unwrap();
    let others: Vec<u8> = info
        .split_inclusive(|byte| *byte == b'\n')
        .filter(|line| !line.starts_with(format!("{root} ").as_bytes()))
        .flatten()
        .copied()
        .collect();
    let planted = |record: &str| {
        let mut table = others.clone();
        table.extend_from_slice(format!("{root} {record}\n").as_bytes());
        Scratch::beneath(&inner, users, &table, "refused", &[]).map(|made| made.dir.clone())
    };
    assert_eq!(
        planted("1 0:99 / / rw - nfs4 host:/export rw"),
        Err(format!(
            "premise: \"/\" stands on the way to the scratch root on a file system of kind \
             \"nfs4\", and the fixture admits the kinds {LOCAL:?}"
        ))
    );
    assert_eq!(
        planted("1 0:99 / / rw,idmapped - xfs /dev/x rw"),
        Err(
            "premise: \"/\" stands on the way to the scratch root on an ID-mapped mount, which \
             shows translated owners"
                .to_owned()
        )
    );
    assert_eq!(
        held.metadata().unwrap().modified().unwrap(),
        pinned,
        "an entry was created in the refused directory"
    );
    assert_eq!(fs::read_dir(&inner).unwrap().count(), 0);
}

#[test]
fn a_directory_keeps_its_entries_only_from_users_who_cannot_replace_them() {
    let (caller, other) = (1000, 1001);
    let overflow = 65534;
    let keeps = |owner: u32, caller: u32, overflow: u32, mode: u32| {
        let users = Users {
            caller,
            overflow,
            root: true,
        };
        keeps_entries(owner, mode, users)
    };
    assert!(keeps(0, caller, overflow, 0o1777));
    assert!(keeps(caller, caller, overflow, 0o700));
    assert!(keeps(0, caller, overflow, 0o755));
    assert!(keeps(caller, caller, overflow, 0o1777));
    assert!(!keeps(other, caller, overflow, 0o777));
    assert!(!keeps(other, caller, overflow, 0o755));
    assert!(!keeps(caller, caller, overflow, 0o777));
    assert!(!keeps(0, caller, overflow, 0o775));
    assert!(!keeps(other, caller, overflow, 0o1777));
    assert!(!keeps(overflow, caller, overflow, 0o1777));
    assert!(!keeps(caller, caller, caller, 0o700));
    assert!(!keeps(caller, caller, caller, 0o1777));
    assert!(!keeps(0, caller, 0, 0o755));
    assert!(!keeps(0, caller, 0, 0o1777));

    let whole = b"         0          0 4294967295\n";
    let under = |mapping: &[u8], namespace: Option<u64>| Users {
        caller,
        overflow,
        root: hosts_root(mapping, namespace),
    };
    let host = under(whole, Some(INITIAL_USER_NAMESPACE));
    assert!(keeps_entries(0, 0o755, host));
    assert!(keeps_entries(caller, 0o700, host));
    for other in [
        under(
            b"         0       1000          1\n",
            Some(INITIAL_USER_NAMESPACE),
        ),
        under(whole, Some(INITIAL_USER_NAMESPACE + 0x1000_0431)),
        under(whole, Some(0)),
        under(whole, None),
    ] {
        assert!(!keeps_entries(0, 0o755, other));
        assert!(!keeps_entries(0, 0o1777, other));
        assert!(keeps_entries(caller, 0o700, other));
        let as_zero = Users { caller: 0, ..other };
        assert!(keeps_entries(0, 0o700, as_zero));
    }
}

#[test]
fn only_a_user_namespaces_link_text_gives_its_number() {
    assert_eq!(numbered(b"user:[4026531837]"), Some(INITIAL_USER_NAMESPACE));
    for other in [
        &b"user:[4026531837"[..],
        b"net:[4026531837]",
        b"user:[]",
        b"user:[+4026531837]",
        b"user:[ 4026531837]",
        b"user:[4026531837]\n",
        b"user:[99999999999999999999999]",
        b"",
    ] {
        assert_eq!(
            numbered(other),
            None,
            "{:?}",
            String::from_utf8_lossy(other)
        );
    }
}

#[test]
fn a_new_user_namespace_shows_another_number_than_the_initial_one() {
    let id = "child::tests::a_new_user_namespace_shows_another_number_than_the_initial_one";
    if !is_child(id) {
        let unshared = ["--user", "--map-root-user"];
        if !unshares(&unshared) {
            return;
        }
        let outcome =
            ExactChild::spawn_under_through(Command::spawn, "unshare", &unshared, id, &[])
                .expect("premise: `unshare` starts")
                .finish(Instant::now() + DEADLINE);
        assert!(credited(id, &outcome), "{outcome:?}");
        return;
    }
    report(&entered(id));
    let namespace = user_namespace().expect("premise: `/proc` shows the namespace's link");
    assert_ne!(namespace, INITIAL_USER_NAMESPACE);
    let whole = b"         0          0 4294967295\n";
    assert!(!hosts_root(whole, Some(namespace)));
    let users = Users::read().expect("premise: the fixture reads its users");
    assert!(!users.root);
}

#[test]
fn only_the_whole_range_mapped_onto_itself_reads_as_the_initial_namespace() {
    for whole in [
        &b"         0          0 4294967295\n"[..],
        b"0 0 4294967295\n",
    ] {
        assert!(initial(whole), "{:?}", String::from_utf8_lossy(whole));
    }
    for other in [
        &b"         0       1000          1\n"[..],
        b"         0          0 4294967294\n",
        b"         0          0      65536\n",
        b"         0          1 4294967295\n",
        b"         1          0 4294967295\n",
        b"         0          0          1\n         1          1 4294967294\n",
        b"         0          0 4294967295\n\n",
        b"         0          0 4294967295",
        b"0\t0\t4294967295\n",
        b"0 0 4294967295 0\n",
        b"",
    ] {
        assert!(!initial(other), "{:?}", String::from_utf8_lossy(other));
    }
}

#[test]
fn a_file_system_user_id_agrees_with_the_effective_one_as_unsigned() {
    let high = 3_000_000_000_u32;
    assert!(agree(high.cast_signed(), high));
    assert!(agree(i32::MIN, 1 << 31));
    assert!(agree(1000, 1000));
    assert!(!agree(high.cast_signed(), high + 1));
    assert!(!agree(1000, 1001));
    assert!(!agree(-1, 0));
    assert!(!agree(-1, u32::MAX));
    assert!(agree(-2, 4_294_967_294));
}

#[test]
fn a_scratch_fixture_makes_nothing_under_an_owner_zero_that_is_not_the_hosts_root() {
    let scratch = Scratch::new("zero", &["inner"]);
    let inner = scratch.dir.join("inner");
    fs::DirBuilder::new().mode(0o700).create(&inner).unwrap();
    let info = mount_info().unwrap();
    let read = Users::read().unwrap();
    let slash = standing(Path::new("/")).unwrap();
    assert_eq!(slash.owner, 0, "premise: user 0 owns the root directory");
    let made = Scratch::beneath(&inner, read, &info, "control", &[])
        .map(|control| control.dir.clone())
        .expect("premise: the control stands under the host's own mapping");
    let left = fs::symlink_metadata(&made).map_err(|error| error.kind());
    assert_eq!(left.err(), Some(io::ErrorKind::NotFound), "{made:?}");

    let pinned = UNIX_EPOCH + Duration::from_secs(86_400);
    let held = fs::File::open(&inner).unwrap();
    held.set_modified(pinned)
        .expect("premise: the case sets its directory's time");
    let whole = b"         0          0 4294967295\n";
    for root in [
        hosts_root(
            b"         0       1000          1\n",
            Some(INITIAL_USER_NAMESPACE),
        ),
        hosts_root(whole, Some(INITIAL_USER_NAMESPACE + 0x1000_0431)),
        hosts_root(whole, None),
    ] {
        let planted = Users {
            caller: if read.caller == 0 { 1 } else { read.caller },
            root,
            ..read
        };
        let refused =
            Scratch::beneath(&inner, planted, &info, "refused", &[]).map(|made| made.dir.clone());
        assert_eq!(
            refused,
            Err(format!(
                "premise: \"/\" stands on the way to the scratch root with mode {:o}, owned by \
                 user 0 of a user namespace other than the initial one",
                slash.mode
            ))
        );
    }
    assert_eq!(
        held.metadata().unwrap().modified().unwrap(),
        pinned,
        "an entry was created in the refused directory"
    );
    assert_eq!(fs::read_dir(&inner).unwrap().count(), 0);
}

#[test]
fn the_premise_readers_refuse_a_file_outside_the_process_file_system() {
    let scratch = Scratch::new("type", &["file"]);
    let file = scratch.dir.join("file");
    created(&file, "65534\n");
    let refused = Err(format!(
        "premise: {file:?} is unread: the entry stands outside the process file system"
    ));
    assert_eq!(overflow_user_at(&file), refused);
    assert_eq!(mount_info_at(&file).map(|_| ()), refused.map(|_: u32| ()));
    assert!(overflow_user().is_ok());
    assert!(mount_info().is_ok());
}

#[test]
fn the_scratch_premise_fails_at_the_first_directory_others_can_write() {
    let scratch = Scratch::new("premise", &["open"]);
    let open = scratch.dir.join("open");
    fs::DirBuilder::new().mode(0o700).create(&open).unwrap();
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
    let users = Users::read().unwrap();
    assert_eq!(kept_chain(&scratch.dir, users), Ok(()));
    assert_eq!(
        kept_chain(&open.join("below"), users),
        Err(format!(
            "premise: {open:?} stands on the way to the scratch root with mode 40777, owned by \
             the case's user"
        ))
    );
}

const RECORD: [&str; 4] = ["fifo", "long", "full", "link"];

fn padded(length: usize) -> String {
    let matching = "pos:\t0\nflags:\t02000002\nmnt_id:\t4\nino:\t9\nPid:\t123\n";
    format!("{matching}{}", "x".repeat(length - matching.len()))
}

thread_local! {
    static PLACED: RefCell<PathBuf> = RefCell::default();
}

fn placed(command: &mut Command) -> io::Result<Child> {
    PLACED.with_borrow(|dir| command.current_dir(dir).spawn())
}

thread_local! {
    static HANDED: RefCell<(&'static str, PathBuf)> = RefCell::default();
}

fn handed(command: &mut Command) -> io::Result<Child> {
    HANDED.with_borrow(|(key, path)| command.env(key, path).spawn())
}

#[test]
fn a_case_creates_nothing_under_a_scratch_root_others_can_write() {
    let id = "child::tests::a_case_creates_nothing_under_a_scratch_root_others_can_write";
    if is_child(id) {
        report(&entered(id));
        let _scratch = Scratch::new("refused", &[]);
        return;
    }
    let scratch = Scratch::new("root", &["open\nroot"]);
    let open = scratch.dir.join("open\nroot");
    fs::DirBuilder::new().mode(0o700).create(&open).unwrap();
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
    // An entry created in `open` or removed from it moves the time pinned
    // here.
    let pinned = UNIX_EPOCH + Duration::from_secs(86_400);
    let held = fs::File::open(&open).unwrap();
    held.set_modified(pinned)
        .expect("premise: the case sets its directory's time");
    HANDED.set(("TMPDIR", open.clone()));
    let outcome = ExactChild::spawn_through(handed, id, &[])
        .unwrap()
        .finish(Instant::now() + DEADLINE);
    let Outcome::Failed { stderr, .. } = &outcome else {
        panic!("{outcome:?}");
    };
    let premise = format!(
        "premise: {open:?} stands on the way to the scratch root with mode 40777, owned by the \
         case's user"
    );
    assert!(stderr.contains(&premise), "{outcome:?}");
    assert_eq!(
        held.metadata().unwrap().modified().unwrap(),
        pinned,
        "an entry was created in the refused root"
    );
    assert_eq!(fs::read_dir(&open).unwrap().count(), 0);
}

/// A blocking read-open of `fifo` would wait for a writer past the
/// 20-second deadline.
#[test]
fn a_record_is_a_regular_files_text_within_the_bound() {
    let id = "child::tests::a_record_is_a_regular_files_text_within_the_bound";
    let limit = usize::try_from(FDINFO_LIMIT).unwrap();
    if !is_child(id) {
        let scratch = Scratch::new("record", &RECORD);
        let dir = scratch.dir.clone();
        let [fifo, long, full, link] = RECORD.map(|name| dir.join(name));
        fifo_at(&fifo);
        created(&full, &padded(limit));
        created(&long, &padded(limit + 1));
        symlink(&full, &link).unwrap();
        PLACED.set(dir.clone());
        let outcome = ExactChild::spawn_through(placed, id, &[])
            .unwrap()
            .finish(Instant::now() + Duration::from_secs(20));
        drop(scratch);
        assert!(credited(id, &outcome), "{outcome:?}");
        let left = fs::symlink_metadata(&dir).map_err(|error| error.kind());
        assert_eq!(left.err(), Some(io::ErrorKind::NotFound), "{dir:?}");
        return;
    }
    report(&entered(id));
    {
        let [fifo, long, full, link] = RECORD.map(Path::new);
        let dir = fs::File::open(".").unwrap();
        let read = |path: &Path| {
            opened(&dir, path).and_then(|file| {
                regular(file)?;
                bounded(file, FDINFO_LIMIT)
            })
        };
        let text = |error: io::Error| (error.kind(), error.to_string());
        let other_kind = Err((
            io::ErrorKind::InvalidData,
            "the entry is no regular file".to_owned(),
        ));
        assert_eq!(read(fifo).map_err(text), other_kind);
        assert_eq!(
            read(long).map_err(text),
            Err((
                io::ErrorKind::InvalidData,
                format!("the entry is longer than {FDINFO_LIMIT} bytes")
            ))
        );
        let followed = read(link).map_err(|error| error.raw_os_error());
        assert_eq!(followed, Err(Some(libc::ELOOP)));
        assert!(names_pid(&padded(limit + 1), 123));
        assert_eq!(read(full).unwrap(), padded(limit).into_bytes());

        let bytes =
            |root: &fs::File, name: &Path| recorded(root, name, FDINFO_LIMIT).map(|(read, _)| read);
        assert_eq!(bytes(&dir, fifo).map_err(text), other_kind);
        let followed = bytes(&dir, link).map_err(|error| error.raw_os_error());
        assert_eq!(followed, Err(Some(libc::ELOOP)));
        assert_eq!(
            bytes(&dir, full).map_err(text),
            Err((
                io::ErrorKind::InvalidData,
                "the entry stands outside the process file system".to_owned()
            ))
        );
        let table = bytes(&proc(), Path::new("thread-self/fd"));
        assert_eq!(table.map_err(text), other_kind);
    }
}

/// The open that the case makes for its own process is refused at the
/// device check, which leaves the process descriptor and the `fdinfo`
/// record it opened open and unowned, so the case runs alone in a child
/// process, whose exit closes both.
#[test]
fn a_descriptor_passes_on_the_status_file_system_while_its_process_is_unreleased() {
    let id = "child::tests::a_descriptor_passes_on_the_status_file_system_while_its_process_is_unreleased";
    run(id, DEADLINE, || {
        let child = control("stall");
        let fd = child.descriptor().as_raw_fd();
        let pid = libc::pid_t::try_from(child.id()).unwrap();
        let root = proc();
        let numbered = proc_numbers_caller(&root).unwrap();
        names_process(&root, fd, pid, numbered).unwrap();
        let elsewhere = names_process(&root, fd, pid, numbered.wrapping_add(1)).unwrap_err();
        let own = std::process::id();
        let opened = open_descriptor(own, &root, numbered.wrapping_add(1)).unwrap_err();
        for elsewhere in [elsewhere, opened] {
            assert_eq!(elsewhere.kind(), io::ErrorKind::InvalidData, "{elsewhere}");
            assert!(
                elsewhere.to_string().ends_with(
                    "whose fdinfo stands on another file system than the caller's status"
                ),
                "{elsewhere}"
            );
        }
        let kept = child.descriptor().try_clone().unwrap();
        send(kept.as_raw_fd(), 0).unwrap();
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
        send(own.as_raw_fd(), 0).unwrap();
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
        let released = send(kept.as_raw_fd(), 0).unwrap_err();
        assert_eq!(released.raw_os_error(), Some(libc::ESRCH), "{released}");
        let reaped = waits(kept.as_raw_fd()).unwrap_err();
        assert_eq!(reaped.raw_os_error(), Some(libc::ECHILD), "{reaped}");
    });
}

thread_local! {
    static HELD: RefCell<Option<io::PipeWriter>> = const { RefCell::new(None) };
}

fn held(command: &mut Command) -> io::Result<Child> {
    let (read, write) = io::pipe()?;
    HELD.set(Some(write));
    command.stdin(read).spawn()
}

#[test]
fn a_wait_through_a_descriptor_leaves_the_exit_status() {
    let child = ExactChild::spawn_through(held, CONTROL, &[(SCENARIO, "release")]).unwrap();
    drop(HELD.take());
    let fd = child.descriptor().as_raw_fd();
    let (root, stat) = (proc(), format!("{}/stat", child.id()));
    let until = Instant::now() + DEADLINE;
    loop {
        let (read, _) =
            recorded(&root, Path::new(&stat), 4096).expect("premise: `/proc` shows the child");
        let read = String::from_utf8_lossy(&read);
        if ended(&read) {
            break;
        }
        assert!(
            Instant::now() < until,
            "premise: the child ends inside its deadline: {read}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    waits(fd).unwrap();
    waits(fd).unwrap();
    let outcome = child.finish(Instant::now() + DEADLINE);
    assert!(credited(CONTROL, &outcome), "{outcome:?}");
}

#[test]
fn a_record_outside_the_process_file_system_is_refused() {
    let scratch = Scratch::new("proc", &["fdinfo"]);
    let child = control("stall");
    let pid = libc::pid_t::try_from(child.id()).unwrap();
    let matching = format!("pos:\t0\nflags:\t02000002\nmnt_id:\t4\nino:\t9\nPid:\t{pid}\n");
    assert!(
        names_pid(&matching, pid),
        "premise: the fixture names the child"
    );
    created(&scratch.dir.join("fdinfo"), &matching);
    let elsewhere = fs::File::open(&scratch.dir).unwrap();
    let refused = recorded(&elsewhere, Path::new("fdinfo"), FDINFO_LIMIT)
        .map_err(|error| (error.kind(), error.to_string()));
    assert_eq!(
        refused,
        Err((
            io::ErrorKind::InvalidData,
            "the entry stands outside the process file system".to_owned()
        ))
    );
    let genuine = format!("thread-self/fdinfo/{}", child.descriptor().as_raw_fd());
    let (read, _) = recorded(&proc(), Path::new(&genuine), FDINFO_LIMIT).unwrap();
    assert!(names_pid(&String::from_utf8(read).unwrap(), pid));
}

type Recorded = io::Result<(Vec<u8>, u64)>;

#[repr(C)]
struct Marked {
    aligned: [libc::statfs; 0],
    bytes: [u8; size_of::<libc::statfs>()],
}

/// `stained` writes the process file system's type across 512 words of the
/// stack below its caller so the next call can reuse those words.
#[inline(never)]
fn stained() {
    std::hint::black_box([libc::PROC_SUPER_MAGIC; 512]);
}

/// [`of_child`] owns a process descriptor of a child of the caller and
/// refuses the caller's own process, which no wait finds. [`of_process`]
/// owns a process descriptor of the caller's own process. Behind a filter
/// that answers `pidfd_open` with 0, each refuses the value and descriptor
/// 0 stays the file it was. An error of the read of `/proc` carries no OS
/// error code, so a caller reads `ESRCH` as `pidfd_open`'s own answer.
/// The refused open of the caller's own process
/// leaves its descriptor open and unowned, and the filter binds the case's
/// thread, so the case runs alone in a child process.
#[test]
fn each_open_owns_a_value_only_once_it_names_its_process() {
    let id = "child::tests::each_open_owns_a_value_only_once_it_names_its_process";
    run(id, DEADLINE, || {
        let stalled = control("stall");
        let child = stalled.id();
        let own = std::process::id();
        let root = proc();
        let numbered = proc_numbers_caller(&root).expect("premise: `/proc` numbers the case");
        let names = |held: &OwnedFd, process: u32| {
            let pid = libc::pid_t::try_from(process).unwrap();
            names_process(&root, held.as_raw_fd(), pid, numbered)
        };

        let held = of_child(child).expect("a child's process descriptor is owned");
        names(&held, child).expect("the descriptor names the child");
        waits(held.as_raw_fd()).expect("a wait finds the child through the descriptor");
        let named = of_process(own).expect("a process descriptor of this process is owned");
        names(&named, own).expect("the descriptor names this process");
        let no_child = of_child(own).expect_err("this process is a child of itself");
        assert!(
            no_child
                .to_string()
                .contains(&format!("through which no wait finds process {own}")),
            "{no_child}"
        );

        for refused in [of_child(0), of_process(0), of_process(u32::MAX)] {
            let refused = refused.expect_err("an ID of no one process gives a descriptor");
            assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{refused}");
            assert_eq!(refused.raw_os_error(), None, "{refused}");
        }

        let before = descriptor_zero();
        answered(&[libc::SYS_pidfd_open], libc::SECCOMP_RET_ERRNO);
        for refused in [of_child(child), of_process(child), of_process(own)] {
            let refused = refused.expect_err("a `pidfd_open` that returns 0 is owned");
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            assert_eq!(
                refused.to_string(),
                "`pidfd_open` returned 0, which is refused as a descriptor number"
            );
        }
        assert_eq!(
            descriptor_zero(),
            before,
            "a refused open closed or replaced descriptor 0"
        );

        let unread = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::ESRCH).unwrap();
        answered(&[libc::SYS_openat2], unread);
        for refused in [of_child(child), of_process(own)] {
            let refused = refused.expect_err("an unread `/proc` gives a descriptor");
            assert_eq!(refused.raw_os_error(), None, "{refused}");
            assert!(
                refused.to_string().starts_with("check `/proc`: "),
                "{refused}"
            );
        }

        drop((held, named));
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

/// The seccomp filter returns 0 for `fstatfs` and leaves the output buffer
/// unchanged. The filter binds the case's thread, so the case runs alone in
/// a child process.
#[test]
fn a_statfs_answer_that_writes_nothing_is_refused() {
    let id = "child::tests::a_statfs_answer_that_writes_nothing_is_refused";
    run(id, DEADLINE, || {
        let root = proc();
        let outside = fs::File::open(std::env::current_exe().unwrap()).unwrap();
        let inside = fs::File::open("/proc/thread-self/comm").unwrap();
        let check: fn(RawFd) -> io::Result<()> = std::hint::black_box(in_proc);
        let refused = |file: &fs::File| {
            stained();
            check(file.as_raw_fd()).map_err(|error| (error.kind(), error.to_string()))
        };
        let elsewhere = Err((
            io::ErrorKind::InvalidData,
            "the entry stands outside the process file system".to_owned(),
        ));
        assert_eq!(
            refused(&inside),
            Ok(()),
            "premise: `/proc` shows the thread's name"
        );
        assert_eq!(
            refused(&outside),
            elsewhere,
            "premise: the test executable stands outside the process file system"
        );

        answered(&[libc::SYS_fstatfs], libc::SECCOMP_RET_ERRNO);
        let mut marked = Marked {
            aligned: [],
            bytes: [0xa5; size_of::<libc::statfs>()],
        };
        // SAFETY: `inside` keeps its descriptor open across the call, and
        // `marked` provides writable storage the size of one `statfs`.
        let answer = unsafe { libc::fstatfs(inside.as_raw_fd(), (&raw mut marked).cast()) };
        assert_eq!(
            (answer, marked.bytes),
            (0, [0xa5; size_of::<libc::statfs>()]),
            "premise: the filter answers `fstatfs` with 0 and nothing is written"
        );

        assert_eq!(refused(&outside), elsewhere);
        assert_eq!(refused(&inside), elsewhere);
        let through: fn(&fs::File, &Path, u64) -> Recorded = std::hint::black_box(recorded);
        stained();
        let status = through(&root, Path::new("thread-self/status"), STATUS_LIMIT)
            .map(|_| ())
            .map_err(|error| (error.kind(), error.to_string()));
        assert_eq!(status, elsewhere);
        let table = record(&root, Path::new("thread-self/fd"), FDINFO_LIMIT)
            .map(|_| ())
            .map_err(|error| (error.kind(), error.to_string()));
        let other_kind = Err((
            io::ErrorKind::InvalidData,
            "the entry is no regular file".to_owned(),
        ));
        assert_eq!(table, other_kind);
    });
}

static INTERRUPTS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn interrupted(_: libc::c_int) {
    INTERRUPTS.fetch_add(1, Ordering::SeqCst);
}

#[test]
fn a_bounded_read_repeats_an_interrupted_call() {
    let id = "child::tests::a_bounded_read_repeats_an_interrupted_call";
    run(id, DEADLINE, || {
        // SAFETY: All-zero bytes form a valid `sigaction` with an empty
        // mask and no flags.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = interrupted as extern "C" fn(libc::c_int) as libc::sighandler_t;
        // SAFETY: `sigaction` reads `action`, which lives through the call,
        // and takes a null pointer for the former action. The handler
        // calls one atomic add.
        let installed =
            unsafe { libc::sigaction(libc::SIGUSR1, &raw const action, std::ptr::null_mut()) };
        assert_eq!(installed, 0, "premise: the case installs a handler");
        // SAFETY: Any thread may call `pthread_self` to obtain its own ID.
        let reader = unsafe { libc::pthread_self() };
        let (read, mut write) = io::pipe().expect("premise: the case makes a pipe");
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            // SAFETY: The calling thread joins `writer`, so `reader`
            // remains valid through `pthread_kill`.
            let sent = unsafe { libc::pthread_kill(reader, libc::SIGUSR1) };
            std::thread::sleep(Duration::from_millis(300));
            write.write_all(b"whole").unwrap();
            sent
        });
        let text = bounded(read.as_raw_fd(), 64).map_err(|error| error.kind());
        assert_eq!(writer.join().unwrap(), 0, "premise: the signal is sent");
        assert_eq!(
            INTERRUPTS.load(Ordering::SeqCst),
            1,
            "premise: the handler ran once"
        );
        assert_eq!(text, Ok(b"whole".to_vec()));
    });
}

#[test]
fn a_bounded_read_goes_on_behind_a_short_read() {
    let pieces = |limit: u64| {
        let (read, mut write) = io::pipe().expect("premise: the case makes a pipe");
        let writer = std::thread::spawn(move || {
            for piece in [&b"abc"[..], b"def", b"ghi"] {
                let _ = write.write_all(piece);
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let text = bounded(read.as_raw_fd(), limit).map_err(|error| error.to_string());
        drop(read);
        writer.join().unwrap();
        text
    };
    assert_eq!(pieces(64), Ok(b"abcdefghi".to_vec()));
    assert_eq!(pieces(9), Ok(b"abcdefghi".to_vec()));
    assert_eq!(
        pieces(8),
        Err("the entry is longer than 8 bytes".to_owned())
    );
}

#[test]
fn a_bounded_read_stops_one_byte_past_its_bound() {
    let scratch = Scratch::new("bound", &["long"]);
    let long = scratch.dir.join("long");
    created(&long, &"x".repeat(3 * 4096 + 100));
    for limit in [5000_u64, 4096, 4095, 1] {
        let mut file = fs::File::open(&long).unwrap();
        let refused =
            bounded(file.as_raw_fd(), limit).map_err(|error| (error.kind(), error.to_string()));
        assert_eq!(
            refused,
            Err((
                io::ErrorKind::InvalidData,
                format!("the entry is longer than {limit} bytes")
            ))
        );
        assert_eq!(
            file.stream_position().unwrap(),
            limit + 1,
            "a read bounded at {limit} bytes moves the file's offset past the bound's next byte"
        );
    }
}

#[test]
fn record_refuses_an_entry_one_byte_past_its_bound() {
    let (root, comm) = (proc(), Path::new("thread-self/comm"));
    let (name, _) =
        recorded(&root, comm, 16).expect("premise: `/proc` shows the calling thread's name");
    let length = u64::try_from(name.len()).unwrap();
    assert!(length > 0, "premise: the name's entry holds a byte");
    let (read, _) = recorded(&root, comm, length).unwrap();
    assert_eq!(read, name);
    let refused =
        recorded(&root, comm, length - 1).map_err(|error| (error.kind(), error.to_string()));
    assert_eq!(
        refused,
        Err((
            io::ErrorKind::InvalidData,
            format!("the entry is longer than {} bytes", length - 1)
        ))
    );
}

#[test]
fn the_held_root_is_opened_as_a_path() {
    let root = proc();
    let entry = format!("thread-self/fdinfo/{}", root.as_raw_fd());
    let (info, _) = recorded(&root, Path::new(&entry), FDINFO_LIMIT).unwrap();
    let info = String::from_utf8(info).unwrap();
    let flags = info
        .lines()
        .find_map(|line| line.strip_prefix("flags:\t"))
        .and_then(|flags| libc::c_int::from_str_radix(flags, 8).ok())
        .unwrap_or_else(|| panic!("premise: the record holds the open's flags: {info}"));
    assert_eq!(flags & libc::O_PATH, libc::O_PATH, "{flags:#o}");
    assert_eq!(flags & libc::O_DIRECTORY, libc::O_DIRECTORY, "{flags:#o}");
}

#[test]
fn record_refuses_a_link_of_the_process_file_system() {
    let link = fs::symlink_metadata("/proc/self").expect("premise: `/proc` shows the process");
    assert!(link.is_symlink(), "premise: the entry is a link");
    let refused =
        recorded(&proc(), Path::new("self"), FDINFO_LIMIT).map_err(|error| error.raw_os_error());
    assert_eq!(refused, Err(Some(libc::ELOOP)));
}

fn named_outside_utf8() {
    std::thread::scope(|scope| {
        let renamed = scope.spawn(|| {
            let name = b"\xff\0";
            let unused: libc::c_ulong = 0;
            let named: libc::c_ulong = name.as_ptr() as usize as libc::c_ulong;
            // SAFETY: `name` is NUL-terminated and lives through the call,
            // which copies at most 16 bytes of it.
            let named = unsafe { libc::prctl(libc::PR_SET_NAME, named, unused, unused, unused) };
            assert_eq!(
                named,
                0,
                "premise: a thread renames itself: {}",
                io::Error::last_os_error()
            );
            let root = proc();
            let (status, _) = recorded(&root, Path::new("thread-self/status"), STATUS_LIMIT)
                .expect("premise: `/proc` shows the thread's status");
            assert!(
                String::from_utf8(status).is_err(),
                "premise: the thread's status holds its name's byte"
            );
            proc_numbers_caller(&root).map(|_| ())
        });
        renamed.join().unwrap().unwrap();
    });
}

#[test]
fn a_status_with_a_name_outside_utf8_passes_the_namespace_check() {
    named_outside_utf8();
}

#[test]
fn a_thread_names_itself_under_a_read_only_proc() {
    let id = "child::tests::a_thread_names_itself_under_a_read_only_proc";
    if !is_child(id) {
        if !unshares(&MOUNTING) {
            return;
        }
        let outcome =
            ExactChild::spawn_under_through(Command::spawn, "unshare", &MOUNTING, id, &[])
                .expect("premise: `unshare` starts")
                .finish(Instant::now() + DEADLINE);
        assert!(credited(id, &outcome), "{outcome:?}");
        return;
    }
    report(&entered(id));
    let mount = format!("{} ", mount_id(Path::new("/proc")).unwrap());
    let options = || {
        let info = mount_info().unwrap();
        let record = info
            .split(|byte| *byte == b'\n')
            .find(|line| line.starts_with(mount.as_bytes()))
            .expect("premise: the mount of `/proc` has a record");
        let options = record.split(|byte| *byte == b' ').nth(5).unwrap();
        String::from_utf8_lossy(options).into_owned()
    };
    let kept = options();
    let kept = kept.split(',').map(|option| match option {
        "nosuid" => libc::MS_NOSUID,
        "nodev" => libc::MS_NODEV,
        "noexec" => libc::MS_NOEXEC,
        "noatime" => libc::MS_NOATIME,
        "nodiratime" => libc::MS_NODIRATIME,
        "relatime" => libc::MS_RELATIME,
        _ => 0,
    });
    let read_only = libc::MS_REMOUNT | libc::MS_BIND | libc::MS_RDONLY;
    let read_only = kept.fold(read_only, |all, one| all | one);
    mounted(Path::new("proc"), Path::new("/proc"), c"", read_only);
    let now = options();
    assert!(
        now.split(',').any(|option| option == "ro"),
        "premise: `/proc` is mounted read-only: {now}"
    );
    named_outside_utf8();
}

fn unspawned(_: &mut Command) -> io::Result<Child> {
    panic!("a start spawns behind a refused read of the caller's status");
}

const PROBE: (Duration, Duration) = (Duration::from_secs(15), Duration::from_secs(5));

/// On early return, `KeptReader` transfers the probe's stderr reader handle
/// to [`READERS`].
struct KeptReader(Option<std::thread::JoinHandle<()>>);

impl Drop for KeptReader {
    fn drop(&mut self) {
        if let Some(reader) = self.0.take() {
            READERS.keep_and_join_finished([reader], forget_payload);
        }
    }
}

fn probed(program: &Path, unshared: &[&str], bounds: (Duration, Duration)) -> Result<bool, String> {
    let (ends, killed) = bounds;
    let mut probe = Command::new("timeout")
        .arg(format!("--kill-after={}s", killed.as_secs()))
        .arg(format!("{}s", ends.as_secs()))
        .arg(program)
        .args(unshared)
        .arg("true")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("premise: `timeout` starts: {error}"))?;
    let mut pipe = probe
        .stderr
        .take()
        .expect("the probe's standard error is piped");
    let (told, read) = std::sync::mpsc::channel();
    let mut reader = KeptReader(Some(std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = pipe.read_to_end(&mut text);
        let _ = told.send(text);
    })));
    let until = Instant::now() + ends + killed + killed;
    let status = loop {
        let polled = probe
            .try_wait()
            .map_err(|error| format!("premise: the probe of {program:?} is waited for: {error}"))?;
        if let Some(status) = polled {
            break status;
        }
        if Instant::now() >= until {
            let _ = probe.kill();
            let _ = probe.wait();
            return Err(format!(
                "premise: the probe of {program:?} ends inside its bound"
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let refusal = read
        .recv_timeout(until.saturating_duration_since(Instant::now()))
        .map_err(|_| {
            format!("premise: the output of the probe of {program:?} closes inside its bound")
        })?;
    if let Some(sent) = reader.0.take() {
        forget_payload(sent.join());
    }
    let refusal = String::from_utf8_lossy(&refusal);
    match status.code() {
        Some(0) => Ok(true),
        Some(1 | 127) => {
            eprintln!(
                "not run: `unshare {}` makes no namespace on this host: {}",
                unshared.join(" "),
                refusal.trim()
            );
            Ok(false)
        }
        _ => Err(format!(
            "premise: the probe of {program:?} exits with 0, 1 or 127: {status}: {}",
            refusal.trim()
        )),
    }
}

fn unshares(unshared: &[&str]) -> bool {
    probed(Path::new("unshare"), unshared, PROBE).unwrap_or_else(|premise| panic!("{premise}"))
}

#[test]
fn the_probe_fails_inside_its_bound_behind_a_program_that_outlives_its_signal() {
    let scratch = Scratch::new("probe", &["stubborn", "refusing", "odd"]);
    let detached = detaches();
    let bounds = (Duration::from_secs(1), Duration::from_secs(1));
    let script = |name: &str, text: &str| {
        let path = scratch.dir.join(name);
        created(&path, text);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path
    };
    let stubborn = script(
        "stubborn",
        "#!/bin/sh\ntrap '' TERM\nsetsid sleep 30 &\nsleep 30\n",
    );
    let began = Instant::now();
    let told = probed(&stubborn, &[], bounds);
    let took = began.elapsed();
    assert_eq!(
        told,
        Err(format!(
            "premise: the output of the probe of {stubborn:?} closes inside its bound"
        ))
    );
    assert!(took < Duration::from_secs(10), "{took:?}");

    let refusing = script("refusing", "#!/bin/sh\necho refused >&2\nexit 1\n");
    assert_eq!(probed(&refusing, &[], bounds), Ok(false));
    let odd = script("odd", "#!/bin/sh\necho odd >&2\nexit 2\n");
    assert_eq!(
        probed(&odd, &[], bounds),
        Err(format!(
            "premise: the probe of {odd:?} exits with 0, 1 or 127: exit status: 2: odd"
        ))
    );
    assert_eq!(probed(Path::new("true"), &[], bounds), Ok(true));
    assert_eq!(probed(&scratch.dir.join("absent"), &[], bounds), Ok(false));
    assert_eq!(detaches() - detached, 0, "a probe detaches its reader");
}

/// The case's child runs under `unshare` in a new PID namespace with its
/// parent's `/proc` still mounted, so its status there holds two IDs.
#[test]
fn a_start_fails_before_its_spawn_where_proc_numbers_another_namespace() {
    let id = "child::tests::a_start_fails_before_its_spawn_where_proc_numbers_another_namespace";
    if is_child(id) {
        report(&entered(id));
        let started = ExactChild::spawn_through(unspawned, CONTROL, &[(SCENARIO, "pass")]);
        let Err(error) = started else {
            panic!("a start succeeds under a `/proc` of another PID namespace");
        };
        assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{error}");
        assert!(
            error
                .to_string()
                .starts_with("`/proc` numbers processes in another PID namespace"),
            "{error}"
        );
        return;
    }
    let unshared = ["--user", "--map-root-user", "--pid", "--kill-child"];
    if !unshares(&unshared) {
        return;
    }
    let outcome = ExactChild::spawn_under_through(Command::spawn, "unshare", &unshared, id, &[])
        .expect("premise: `unshare` starts")
        .finish(Instant::now() + DEADLINE);
    assert!(credited(id, &outcome), "{outcome:?}");
}

fn mounted(source: &Path, target: &Path, kind: &std::ffi::CStr, flags: libc::c_ulong) {
    let [from, onto] =
        [source, target].map(|path| CString::new(path.as_os_str().as_bytes()).unwrap());
    let bound = unsafe {
        libc::mount(
            from.as_ptr(),
            onto.as_ptr(),
            kind.as_ptr(),
            flags,
            std::ptr::null(),
        )
    };
    assert_eq!(
        bound,
        0,
        "premise: the case mounts {source:?} over {target:?}: {}",
        io::Error::last_os_error()
    );
}

fn bound(source: &str, target: &str) {
    mounted(Path::new(source), Path::new(target), c"", libc::MS_BIND);
}

const MOUNTING: [&str; 3] = ["--user", "--map-root-user", "--mount"];

fn kind_at(dir: &Path, mounts: &[Mount]) -> Option<String> {
    let id = mount_id(dir).ok()?;
    let mut records = mounts.iter().filter(|mount| mount.id == id);
    records.next().map(|mount| mount.kind.clone())
}

#[test]
fn a_directory_takes_the_kind_of_the_mount_it_stands_on() {
    let id = "child::tests::a_directory_takes_the_kind_of_the_mount_it_stands_on";
    if !is_child(id) {
        let scratch = Scratch::new("stack", &["a"]);
        fs::DirBuilder::new()
            .mode(0o700)
            .create(scratch.dir.join("a"))
            .unwrap();
        if !unshares(&MOUNTING) {
            return;
        }
        PLACED.set(scratch.dir.clone());
        let outcome = ExactChild::spawn_under_through(placed, "unshare", &MOUNTING, id, &[])
            .expect("premise: `unshare` starts")
            .finish(Instant::now() + DEADLINE);
        assert!(credited(id, &outcome), "{outcome:?}");
        return;
    }
    report(&entered(id));
    let a = std::env::current_dir().unwrap().join("a");
    let hidden = a.join("random");
    let table = || mounts(&mount_info().unwrap()).unwrap();
    mounted(Path::new("tmpfs"), &a, c"tmpfs", 0);
    fs::DirBuilder::new().mode(0o700).create(&hidden).unwrap();
    mounted(Path::new("tmpfs"), &hidden, c"tmpfs", 0);
    let before = table();
    assert_eq!(kind_at(&hidden, &before).as_deref(), Some("tmpfs"));
    assert_eq!(local_chain(&hidden, &before), Ok(()));

    mounted(Path::new("/proc/sys/kernel"), &a, c"", libc::MS_BIND);
    let after = table();
    assert_eq!(kind_at(&hidden, &after).as_deref(), Some("proc"));
    assert_eq!(
        local_chain(&hidden, &after),
        Err(format!(
            "premise: {a:?} stands on the way to the scratch root on a file system of kind \
             \"proc\", and the fixture admits the kinds {LOCAL:?}"
        ))
    );
}

#[test]
fn a_record_on_another_mount_is_refused() {
    let id = "child::tests::a_record_on_another_mount_is_refused";
    if !is_child(id) {
        if !unshares(&MOUNTING) {
            return;
        }
        let outcome =
            ExactChild::spawn_under_through(Command::spawn, "unshare", &MOUNTING, id, &[])
                .expect("premise: `unshare` starts")
                .finish(Instant::now() + DEADLINE);
        assert!(credited(id, &outcome), "{outcome:?}");
        return;
    }
    report(&entered(id));
    let root = proc();
    let child = control("stall");
    let pid = libc::pid_t::try_from(child.id()).unwrap();
    let numbered = proc_numbers_caller(&root).unwrap();
    let held = child.descriptor().as_raw_fd();
    let entry = format!("thread-self/fdinfo/{held}");
    names_process(&root, held, pid, numbered).unwrap();

    let leader = format!("/proc/self/task/{}/fdinfo", std::process::id());
    bound(&leader, "/proc/thread-self/fdinfo");
    let by_path = fs::File::open(format!("/proc/{entry}")).unwrap();
    assert_eq!(
        regular(by_path.as_raw_fd()).ok(),
        Some(numbered),
        "premise: the mounted record stands on the device of the caller's status"
    );
    in_proc(by_path.as_raw_fd())
        .expect("premise: the mounted record is of the process file system");
    let text = String::from_utf8(bounded(by_path.as_raw_fd(), FDINFO_LIMIT).unwrap()).unwrap();
    assert!(
        names_pid(&text, pid),
        "premise: the mounted record names the child: {text}"
    );

    let crossed = recorded(&root, Path::new(&entry), FDINFO_LIMIT).map(|(read, _)| read);
    assert_eq!(
        crossed.map_err(|error| error.raw_os_error()),
        Err(Some(libc::EXDEV))
    );
    let refused = names_process(&root, held, pid, numbered).unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::CrossesDevices, "{refused}");

    bound("/proc/self/status", "/proc/thread-self/status");
    let unread = proc_numbers_caller(&root).unwrap_err();
    assert_eq!(unread.kind(), io::ErrorKind::CrossesDevices, "{unread}");
    let started = ExactChild::spawn_through(unspawned, CONTROL, &[(SCENARIO, "pass")]);
    let Err(error) = started else {
        panic!("a start succeeds where a mount stands over the caller's status");
    };
    assert_eq!(error.kind(), io::ErrorKind::CrossesDevices, "{error}");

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
}
