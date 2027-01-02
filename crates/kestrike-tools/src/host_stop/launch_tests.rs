use std::cell::{Cell, RefCell};
use std::fs;
use std::io::{self, PipeReader, PipeWriter};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use super::{
    Call, CallFailed, Cancel, EXIT_PAUSE, Ended, Finished, LEAVE, READERS, Reader, TAIL, Waited,
    block, decoded, finish, join_within, output, read_all, readable, run, tail, unanswered,
    unready, wait, whole_seconds,
};
use crate::host_stop::{Delivered, Interrupted, Record, SLICE, Signal};
use crate::json::tests::with_cpu_time;
use crate::process_support::Pinned;

/// `whole_seconds` supplies the CLI's timeout values.
#[test]
fn the_cut_rounds_up_to_whole_seconds_and_at_least_1() {
    for (cut, seconds) in [
        (Duration::ZERO, 1),
        (Duration::from_nanos(1), 1),
        (Duration::from_secs(1), 1),
        (Duration::new(1, 1), 2),
        (Duration::from_millis(999), 1),
        (Duration::from_millis(1001), 2),
        (Duration::from_secs(2), 2),
        (Duration::new(2, 1), 3),
        (Duration::from_millis(7500), 8),
        (Duration::from_secs(u64::MAX), u128::from(u64::MAX)),
        (Duration::MAX, u128::from(u64::MAX) + 1),
    ] {
        assert_eq!(whole_seconds(cut), seconds, "{cut:?}");
    }
}

/// The tail counts Unicode scalar values, so a text of multi-byte characters keeps 400 of them.
#[test]
fn the_tail_keeps_the_last_400_characters() {
    assert_eq!(TAIL, 400);
    for length in [0, 399, 400, 401, 800] {
        let text = "\u{e9}".repeat(length);
        assert_eq!(tail(&text).chars().count(), length.min(TAIL), "{length}");
    }
    let text = format!("{}END", "a\u{e9}".repeat(300));
    let expected: String = text.chars().skip(603 - TAIL).collect();
    assert_eq!(tail(&text), expected);
    assert!(expected.starts_with('\u{e9}') && expected.ends_with("END"));
}

struct Watched {
    child: Child,
    out: Reader,
    err: Reader,
    cancel: Cancel,
    finished: Arc<Finished>,
}

fn spawned(program: &str, args: &[&str], stdin: Stdio) -> Child {
    Command::new(program)
        .args(args)
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the child starts")
}

/// The child with a reader of its standard output and a reader of `stderr`.
fn read_by(mut child: Child, stderr: impl io::Read + AsFd + Send + 'static) -> Watched {
    let cancel = Cancel::pipe().expect("the cancel pipe opens");
    let finished = Arc::new(Finished::default());
    let out = read_all(
        child.stdout.take().expect("piped"),
        cancel.reader(),
        Arc::clone(&finished),
    )
    .expect("a reader starts");
    let err = read_all(stderr, cancel.reader(), Arc::clone(&finished)).expect("a reader starts");
    Watched {
        child,
        out,
        err,
        cancel,
        finished,
    }
}

fn watched(program: &str, args: &[&str]) -> Watched {
    let mut child = spawned(program, args, Stdio::null());
    let stderr = child.stderr.take().expect("piped");
    read_by(child, stderr)
}

fn hanging() -> Watched {
    watched(
        "/bin/sh",
        &["-c", "trap '' TERM INT HUP; exec /bin/sleep 5"],
    )
}

/// A shell that runs `script` with its standard input open: the script's `read` returns once the
/// input is dropped.
fn gated(script: &str) -> (Watched, ChildStdin) {
    let mut child = spawned("/bin/sh", &["-c", script], Stdio::piped());
    let gate = child.stdin.take().expect("piped");
    let stderr = child.stderr.take().expect("piped");
    (read_by(child, stderr), gate)
}

/// A child that has exited and whose standard output has closed, with the second reader on a pipe
/// that stays open until the writer returned here is dropped. The child leads a process group of
/// its own.
fn held_open() -> (Watched, PipeWriter) {
    use std::os::unix::process::CommandExt;
    let (reader, writer) = io::pipe().expect("a pipe opens");
    let mut child = Command::new("/bin/true")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the child starts");
    drop(child.stderr.take());
    let watched = read_by(child, reader);
    exited(&watched.child);
    closed(&[&watched.out]);
    (watched, writer)
}

fn within_limit(start: Instant, what: &str) {
    assert!(start.elapsed() < Duration::from_secs(30), "{what}");
    thread::sleep(Duration::from_millis(1));
}

/// `settled` returns when `ready()` is true and sleeps for 1 ms before each retry. It panics with
/// `what` if `ready()` returns false on a poll that starts at least 30 s after `start`. A true
/// result takes precedence over the timeout, even after a delayed wakeup.
fn settled(what: &str, mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    loop {
        let late = start.elapsed() >= Duration::from_secs(30);
        if ready() {
            return;
        }
        assert!(!late, "{what}");
        thread::sleep(Duration::from_millis(1));
    }
}

/// Returns once the process whose state `stat` holds has exited and waits to be reaped.
fn zombie(stat: &Path) {
    settled("the child exits", || {
        fs::read_to_string(stat).is_ok_and(|text| text.contains(") Z "))
    });
}

fn exited(child: &Child) {
    zombie(&PathBuf::from(format!("/proc/{}/stat", child.id())));
}

/// Returns once each reader's thread has ended.
fn closed(readers: &[&Reader]) {
    settled("the readers finish", || {
        readers.iter().all(|reader| reader.is_finished())
    });
}

fn ended(watched: &Watched) {
    exited(&watched.child);
    closed(&[&watched.out, &watched.err]);
}

fn gone(child: &Child) -> bool {
    match fs::symlink_metadata(Path::new("/proc").join(child.id().to_string())) {
        Ok(_) => false,
        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
        Err(error) => panic!("/proc/{}: {error}", child.id()),
    }
}

#[test]
fn a_signal_after_the_child_ends_and_its_outputs_close_raises_in_the_wait() {
    let mut watched = watched("/bin/true", &[]);
    ended(&watched);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    record.arm();
    delivered.deliver(Signal::Terminate);
    let Watched {
        child,
        cancel,
        finished,
        ..
    } = &mut watched;
    let waited = wait(
        &mut record,
        child,
        cancel,
        finished,
        Instant::now(),
        SLICE * 600,
        Instant::now,
        Finished::wait,
    );
    assert!(matches!(
        waited,
        Err(Waited::Raised(Interrupted(Signal::Terminate)))
    ));
    assert!(gone(child), "the wait reaps the child");
}

#[test]
fn an_answer_seen_at_or_after_the_cut_is_a_cut() {
    let mut watched = watched("/bin/true", &[]);
    ended(&watched);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let started = Instant::now() - Duration::from_secs(2);
    let Watched {
        child,
        cancel,
        finished,
        ..
    } = &mut watched;
    let waited = wait(
        &mut record,
        child,
        cancel,
        finished,
        started,
        Duration::from_secs(1),
        Instant::now,
        Finished::wait,
    );
    assert!(matches!(waited, Err(Waited::Cut(Ok(())))));
    assert!(gone(child));
    assert!(cancel.write.is_none(), "the cancel pipe is closed");
}

#[test]
fn a_signal_that_may_raise_wins_over_the_cut() {
    let mut watched = watched("/bin/true", &[]);
    ended(&watched);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    record.arm();
    delivered.deliver(Signal::Hangup);
    let started = Instant::now() - Duration::from_secs(2);
    let Watched {
        child,
        cancel,
        finished,
        ..
    } = &mut watched;
    let waited = wait(
        &mut record,
        child,
        cancel,
        finished,
        started,
        Duration::from_secs(1),
        Instant::now,
        Finished::wait,
    );
    assert!(matches!(
        waited,
        Err(Waited::Raised(Interrupted(Signal::Hangup)))
    ));
    assert!(gone(child));
}

/// Turns the wait makes with nearly an hour to the end before the last interval of a case starts. A
/// wait whose timeout doubles from 1 ms at each turn asks for 64 ms, at least one [`SLICE`], at its
/// seventh turn, so six early turns are the fewest that bring it there. With both outputs closed
/// that block lasts its whole timeout and reaches the end, and
/// [`an_exit_after_both_outputs_closed_is_seen_after_a_short_block`] rejects that wait.
const EARLY: usize = 6;
const _: () = assert!(1 << EARLY >= SLICE.as_millis());

/// The end of every wait with a scripted clock stands this long after its start.
const HOUR: Duration = Duration::from_secs(3600);

/// Waits on a shell that runs to the `read` that `gate` holds, and returns what the wait gave. The
/// clock and the block are scripted, so the order of the wait's looks, readings and blocks decides
/// between the answer and the cut. The clock starts one hour before the end. The block stands where
/// `output` passes [`Finished::wait`]: it adds its timeout to the clock while
/// `finished.count() == seen`, and leaves the clock unchanged once a reader has finished since that
/// look. On turn `EARLY + 1` the clock moves to one [`SLICE`] before the end. That reading opens the
/// gate and returns once the child has exited and both readers have finished. Readers of pipes the
/// child held to its exit finish during that reading, after the turn's look; readers of pipes the
/// child closed at its start finished before the wait began.
///
/// The next turn sees the completed reply and reads the time the block left on the clock:
/// `end - SLICE` if the count of readers changed, or that time plus the block's timeout. The helper
/// panics unless one block stands between each two clock readings, the turn that returns makes no
/// block, and the last reading comes by turn `EARLY + 2`. For a wait that answers it also requires
/// each block to get `request`, the count and the timeout of the case's state; a wait that is cut
/// fails its case.
///
/// The child and the readers are real: each [`settled`] call panics if a poll that starts at least
/// 30 s after the call began gets `false` from `ready()`.
fn completed_in_the_last_interval(
    mut watched: Watched,
    gate: ChildStdin,
    request: (usize, Duration),
) -> Result<Option<i32>, Waited> {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let Watched {
        child,
        out,
        err,
        cancel,
        finished,
    } = &mut watched;
    let started = Instant::now();
    let end = started + HOUR;
    let stat = PathBuf::from(format!("/proc/{}/stat", child.id()));
    let pinned = Pinned::child(child);
    let mut gate = Some(gate);
    let clock = Cell::new(started);
    let asked = RefCell::new(Vec::new());
    let mut turns = 0;
    let waited = wait(
        &mut record,
        child,
        cancel,
        finished,
        started,
        HOUR,
        || {
            assert_eq!(asked.borrow().len(), turns, "one block between readings");
            turns += 1;
            assert!(turns <= EARLY + 2, "a reading behind the completed reply's");
            if turns == EARLY + 1 {
                drop(gate.take());
                zombie(&stat);
                closed(&[&*out, &*err]);
                clock.set(end - SLICE);
            }
            clock.get()
        },
        |finished, seen, timeout| {
            asked.borrow_mut().push((seen, timeout));
            if finished.count() == seen {
                clock.set(clock.get() + timeout);
            }
        },
    );
    let asked = asked.into_inner();
    assert_eq!(
        asked.len() + 1,
        turns,
        "the turn that returns makes no block"
    );
    if waited.is_ok() {
        assert_eq!(asked, vec![request; asked.len()], "the blocks of an answer");
    }
    assert!(pinned.reaped(), "the wait reaps the child");
    pinned.released();
    assert_eq!(finished.count(), READERS);
    assert_eq!(cancel.write.is_none(), waited.is_err());
    waited.map(|status| status.code())
}

/// A reply that completes inside the last interval before the end is an answer: the child holds its
/// pipes to its exit, so both readers finish after the turn's look, and the scripted block that
/// follows adds no time before the end.
#[test]
fn a_reply_complete_inside_the_last_interval_is_an_answer() {
    let (watched, gate) = gated("read line; exit 7");
    match completed_in_the_last_interval(watched, gate, (0, SLICE)) {
        Ok(code) => assert_eq!(code, Some(7)),
        Err(_) => panic!("a reply {SLICE:?} before the end is cut"),
    }
}

/// A child that closed both pipes at its start and exits inside the last interval is an answer: its
/// exit is the reply's last event, and the wait sees it after a block of one [`EXIT_PAUSE`], where a
/// block of one [`SLICE`] in that state runs to the end.
#[test]
fn an_exit_after_both_outputs_closed_is_seen_after_a_short_block() {
    let (watched, gate) = gated("exec >&- 2>&-; read line; exit 7");
    closed(&[&watched.out, &watched.err]);
    match completed_in_the_last_interval(watched, gate, (READERS, EXIT_PAUSE)) {
        Ok(code) => assert_eq!(code, Some(7)),
        Err(_) => panic!("an exit {SLICE:?} before the end is cut"),
    }
}

/// The block a turn requests: 1 ms once both readers have finished, one [`SLICE`] of 50 ms while a
/// reader is unfinished, and the time left to the limit where that is shorter.
#[test]
fn a_turn_blocks_an_exit_pause_or_a_slice_and_never_past_the_limit() {
    assert_eq!(EXIT_PAUSE, Duration::from_millis(1));
    assert_eq!(SLICE, Duration::from_millis(50));
    assert_eq!(READERS, 2);
    assert_eq!(block(READERS, HOUR), EXIT_PAUSE);
    for unfinished in 0..READERS {
        assert_eq!(block(unfinished, HOUR), SLICE, "{unfinished}");
        assert_eq!(block(unfinished, SLICE / 2), SLICE / 2, "{unfinished}");
    }
    let short = Duration::from_nanos(1);
    assert_eq!(block(READERS, EXIT_PAUSE / 2), EXIT_PAUSE / 2);
    assert_eq!(block(READERS, short), short);
    assert_eq!(block(0, short), short);
}

/// A reply seen by the look of a turn whose clock reads 1 ns before the end is the answer, at that
/// one reading.
#[test]
fn a_reply_seen_just_before_the_end_is_an_answer() {
    let mut watched = watched("/bin/true", &[]);
    ended(&watched);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let Watched {
        child,
        cancel,
        finished,
        ..
    } = &mut watched;
    let started = Instant::now();
    let end = started + HOUR;
    let mut readings = 0;
    let waited = wait(
        &mut record,
        child,
        cancel,
        finished,
        started,
        HOUR,
        || {
            readings += 1;
            if readings == 1 {
                end - Duration::from_nanos(1)
            } else {
                end
            }
        },
        Finished::wait,
    );
    match waited {
        Ok(status) => assert_eq!(status.code(), Some(0)),
        Err(_) => panic!("a reply seen 1 ns before the end is no answer"),
    }
    assert_eq!(readings, 1);
    assert!(cancel.write.is_some(), "the cancel pipe stays open");
    assert!(gone(child));
}

/// A reply whose last reader finishes at the end is a cut, though the clock read before the end at
/// the turn's reading: the reader finishes during that reading, after which the clock reads the end.
#[test]
fn a_reply_whose_last_reader_finishes_at_the_end_is_a_cut() {
    let (mut watched, held) = held_open();
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let Watched {
        child,
        err,
        cancel,
        finished,
        ..
    } = &mut watched;
    let started = Instant::now();
    let end = started + HOUR;
    let mut held = Some(held);
    let waited = wait(
        &mut record,
        child,
        cancel,
        finished,
        started,
        HOUR,
        || match held.take() {
            Some(writer) => {
                drop(writer);
                closed(&[&*err]);
                end - Duration::from_nanos(1)
            }
            None => end,
        },
        Finished::wait,
    );
    assert!(matches!(waited, Err(Waited::Cut(Ok(())))));
    assert_eq!(finished.count(), READERS, "both readers had finished");
    assert!(gone(child));
    assert!(cancel.write.is_none(), "the cancel pipe is closed");
}

/// A reply whose last event, the child's exit, comes at the end is a cut, though the clock read before
/// the end at the turn's reading: both readers finished earlier, the child exits during that reading,
/// and the clock then reads the end. The turn's look came before its reading and saw the child
/// running, and the turn that first sees the exit reads the end.
#[test]
fn a_reply_whose_exit_comes_at_the_end_is_a_cut() {
    let (mut watched, gate) = gated("exec >&- 2>&-; read line; exit 7");
    closed(&[&watched.out, &watched.err]);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let Watched {
        child,
        cancel,
        finished,
        ..
    } = &mut watched;
    let started = Instant::now();
    let end = started + HOUR;
    let stat = PathBuf::from(format!("/proc/{}/stat", child.id()));
    let mut gate = Some(gate);
    let mut readings = 0;
    let waited = wait(
        &mut record,
        child,
        cancel,
        finished,
        started,
        HOUR,
        || {
            readings += 1;
            match gate.take() {
                Some(gate) => {
                    drop(gate);
                    zombie(&stat);
                    end - Duration::from_nanos(1)
                }
                None => end,
            }
        },
        Finished::wait,
    );
    assert!(matches!(waited, Err(Waited::Cut(Ok(())))));
    assert_eq!(readings, 2);
    assert!(gone(child));
    assert!(cancel.write.is_none(), "the cancel pipe is closed");
    let status = child.try_wait().expect("cached").expect("reaped");
    assert_eq!((status.code(), status.signal()), (Some(7), None));
}

/// One part of a reply is no answer. A child that has exited while one output stays open, and a
/// child that runs on after both outputs closed, are each cut at the end, after two turns that
/// found the part and waited on.
#[test]
fn an_exit_alone_and_two_closed_outputs_alone_are_no_answer() {
    let (exit_alone, held) = held_open();
    let outputs_alone = watched("/bin/sh", &["-c", "exec >&- 2>&-; exec /bin/sleep 30"]);
    closed(&[&outputs_alone.out, &outputs_alone.err]);
    for (mut watched, killed) in [(exit_alone, false), (outputs_alone, true)] {
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let Watched {
            child,
            cancel,
            finished,
            ..
        } = &mut watched;
        let started = Instant::now();
        let mut turns = 0;
        let waited = wait(
            &mut record,
            child,
            cancel,
            finished,
            started,
            HOUR,
            || {
                turns += 1;
                if turns <= 2 { started } else { started + HOUR }
            },
            Finished::wait,
        );
        assert!(
            matches!(waited, Err(Waited::Cut(Ok(())))),
            "killed {killed}"
        );
        assert_eq!(turns, 3, "killed {killed}: each turn reads the clock once");
        assert!(gone(child), "killed {killed}");
        assert!(cancel.write.is_none(), "the cancel pipe is closed");
        let status = child.try_wait().expect("cached").expect("reaped");
        let signal = killed.then_some(libc::SIGKILL);
        assert_eq!(status.signal(), signal, "killed {killed}");
    }
    drop(held);
}

/// A finish counted after the wait's look ends its block at once, and a block with no finish lasts its
/// timeout.
#[test]
fn a_finish_after_the_look_ends_the_block_at_once() {
    let timeout = Duration::from_secs(60);
    let finished = Finished::default();
    let seen = finished.count();
    finished.add();
    let start = Instant::now();
    finished.wait(seen, timeout);
    assert!(start.elapsed() < timeout / 2, "{:?}", start.elapsed());
    let start = Instant::now();
    finished.wait(finished.count(), SLICE);
    assert!(
        start.elapsed() >= SLICE,
        "no finish: the block lasts its timeout"
    );
}

/// A finish counted while the wait is blocked wakes it. The waiter holds the lock from before the
/// other thread starts until its block releases it, so that thread counts its finish only once the
/// waiter has compared the count and blocked; the waiter then returns on the wake alone, long before
/// its timeout of 60 seconds.
#[test]
fn a_finish_during_the_block_wakes_it() {
    let timeout = Duration::from_secs(60);
    let finished = Finished::default();
    let start = Instant::now();
    thread::scope(|scope| {
        let held = finished.lock();
        let seen = *held;
        scope.spawn(|| finished.add());
        finished.wait_locked(held, seen, timeout);
    });
    assert!(start.elapsed() < timeout / 2, "{:?}", start.elapsed());
    assert_eq!(finished.count(), 1);
}

/// A stream whose first read fails with the error given, or panics with none. Its descriptor is the
/// read end of a pipe with no writer, which a poll reports ready at once.
struct Broken(Option<io::ErrorKind>, PipeReader);

impl Broken {
    fn new(kind: Option<io::ErrorKind>) -> Self {
        let (ended, _) = io::pipe().expect("a pipe opens");
        Self(kind, ended)
    }
}

impl AsFd for Broken {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.1.as_fd()
    }
}

impl io::Read for Broken {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        match self.0 {
            Some(kind) => Err(kind.into()),
            None => panic!("the stream breaks"),
        }
    }
}

/// A reader whose read fails or panics counts as finished once, and its call keeps the failure: the
/// read's error, or the sentence for a reader that panicked.
#[test]
fn a_reader_that_fails_or_panics_counts_as_finished() {
    for (broken, message) in [
        (Some(io::ErrorKind::BrokenPipe), "broken pipe"),
        (None, "a reader of the child's output panicked"),
    ] {
        let finished = Arc::new(Finished::default());
        let cancel = Cancel::pipe().expect("the cancel pipe opens");
        let reader = read_all(Broken::new(broken), cancel.reader(), Arc::clone(&finished))
            .expect("a reader starts");
        closed(&[&reader]);
        assert_eq!(finished.count(), 1, "{broken:?}");
        let error = decoded(reader.join()).expect_err("the reader failed");
        assert_eq!(error.to_string(), message, "{broken:?}");
    }
}

/// A reader leaves once the cancel pipe is closed, with its stream still open and silent, and gives
/// no bytes, those it read before included. Its stream then has no reader: a write to it fails with
/// a broken pipe once forked children close their inherited read ends on exec. The reader stays
/// active for 200 ms before cancellation, and the write that precedes the close succeeds.
#[test]
fn a_reader_leaves_at_the_closed_cancel_pipe_while_its_stream_stays_open() {
    use std::io::Write;
    let (stream, mut held) = io::pipe().expect("a pipe opens");
    let mut cancel = Cancel::pipe().expect("the cancel pipe opens");
    let finished = Arc::new(Finished::default());
    let reader = read_all(stream, cancel.reader(), Arc::clone(&finished)).expect("a reader starts");
    held.write_all(b"early")
        .expect("the open stream takes bytes");
    let (start, mut unread) = (Instant::now(), 1 as libc::c_int);
    while unread != 0 {
        // SAFETY: `FIONREAD` writes the pipe's count of unread bytes into `unread`, a `c_int` that
        // outlives the call.
        let counted = unsafe { libc::ioctl(held.as_raw_fd(), libc::FIONREAD, &raw mut unread) };
        assert_eq!(counted, 0, "{}", io::Error::last_os_error());
        within_limit(start, "the reader reads the early bytes");
    }
    thread::sleep(Duration::from_millis(200));
    assert!(
        !reader.is_finished(),
        "the reader stays while the cancel pipe and its stream are open"
    );
    cancel.close();
    closed(&[&reader]);
    assert_eq!(finished.count(), 1);
    assert_eq!(decoded(reader.join()).expect("the reader returns"), "");
    let start = Instant::now();
    loop {
        let mut polled = libc::pollfd {
            fd: held.as_raw_fd(),
            events: 0,
            revents: 0,
        };
        // SAFETY: `polled` is one initialized `pollfd` that outlives the call, and the count is 1.
        unsafe { libc::poll(&mut polled, 1, 0) };
        if polled.revents & libc::POLLERR != 0 {
            break;
        }
        within_limit(start, "the stream has no reader");
    }
    let refused = held
        .write_all(b"late")
        .expect_err("the stream has no reader");
    assert_eq!(refused.kind(), io::ErrorKind::BrokenPipe);
}

/// A duplicate of the cancel pipe's write end stays open across the cancel, as a copy does in a
/// child that another thread forked. The reader leaves at the cancel's byte while its stream stays
/// open and silent.
#[test]
fn a_cancel_reaches_a_reader_while_a_copy_of_the_cancel_s_write_end_stays_open() {
    let (stream, held) = io::pipe().expect("a pipe opens");
    let mut cancel = Cancel::pipe().expect("the cancel pipe opens");
    let write = cancel.write.as_ref().expect("the write end is open");
    let copy = write.try_clone().expect("the write end is duplicated");
    let finished = Arc::new(Finished::default());
    let reader = read_all(stream, cancel.reader(), Arc::clone(&finished)).expect("a reader starts");
    cancel.close();
    closed(&[&reader]);
    assert_eq!(decoded(reader.join()).expect("the reader returns"), "");
    drop((copy, held));
}

#[test]
fn a_cancel_comes_ahead_of_a_ready_stream() {
    use std::io::Write;
    let (stream, mut held) = io::pipe().expect("a pipe opens");
    held.write_all(b"x").expect("the stream takes a byte");
    let mut cancel = Cancel::pipe().expect("the cancel pipe opens");
    let ready = |cancel: &Cancel| readable(stream.as_fd(), cancel.read.as_fd()).ok();
    assert_eq!(ready(&cancel), Some(true));
    cancel.close();
    assert_eq!(ready(&cancel), Some(false));
    let mut hung = Cancel::pipe().expect("the cancel pipe opens");
    drop(hung.write.take());
    let start = Instant::now();
    while ready(&hung) != Some(false) {
        within_limit(start, "a lost write end with no byte cancels");
    }
}

/// A stream whose read takes the byte that made its descriptor poll ready and reports that it would
/// block, as a non-blocking pipe does whose poll reports bytes that the read does not find. The
/// descriptor then polls unready until the case writes again.
struct Spurious {
    ready: PipeReader,
    reads: Arc<std::sync::atomic::AtomicUsize>,
}

impl AsFd for Spurious {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.ready.as_fd()
    }
}

impl io::Read for Spurious {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        (&self.ready).read(&mut buffer[..1])?;
        Err(io::ErrorKind::WouldBlock.into())
    }
}

/// The case counts reads, so a poll that returned at once with no event while the reader read no
/// more would pass it.
#[test]
fn a_read_that_would_block_leads_back_to_the_poll_and_the_cancel_ends_the_reader() {
    use std::io::Write;
    let (ready, mut held) = io::pipe().expect("a pipe opens");
    held.write_all(b"x").expect("the stream takes a byte");
    let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let stream = Spurious {
        ready,
        reads: Arc::clone(&reads),
    };
    let mut cancel = Cancel::pipe().expect("the cancel pipe opens");
    let finished = Arc::new(Finished::default());
    let reader = read_all(stream, cancel.reader(), Arc::clone(&finished)).expect("a reader starts");
    let start = Instant::now();
    for read in 1..=2 {
        while reads.load(Ordering::SeqCst) < read {
            within_limit(start, "the reader reads a stream that polls ready");
        }
        thread::sleep(Duration::from_millis(50));
        let counted = reads.load(Ordering::SeqCst);
        assert_eq!(counted, read, "the reader waits in its poll for a byte");
        if read == 1 {
            held.write_all(b"x").expect("the stream takes a byte");
        }
    }
    assert!(!reader.is_finished(), "the reader stays until the cancel");
    cancel.close();
    closed(&[&reader]);
    assert_eq!(decoded(reader.join()).expect("the reader returns"), "");
}

#[test]
fn the_cut_and_a_raise_each_end_a_child_that_ignores_term_with_sigkill() {
    for raise in [false, true] {
        let mut watched = hanging();
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        record.arm();
        thread::sleep(Duration::from_millis(100));
        if raise {
            delivered.deliver(Signal::Terminate);
        }
        let Watched {
            child,
            cancel,
            finished,
            ..
        } = &mut watched;
        let cut = Duration::from_millis(if raise { 30_000 } else { 200 });
        let waited = wait(
            &mut record,
            child,
            cancel,
            finished,
            Instant::now(),
            cut,
            Instant::now,
            Finished::wait,
        );
        match (raise, &waited) {
            (true, Err(Waited::Raised(Interrupted(Signal::Terminate))))
            | (false, Err(Waited::Cut(Ok(())))) => {}
            (_, _) => panic!("raise {raise}: the wait ended otherwise"),
        }
        assert!(gone(child), "raise {raise}: reaped before the test waits");
        assert!(cancel.write.is_none(), "the cancel pipe is closed");
        let status = child.try_wait().expect("cached").expect("reaped");
        assert_eq!(status.signal(), Some(libc::SIGKILL), "raise {raise}");
    }
}

/// A failed wait closes the cancel pipe, so both readers leave though the stream of one stays open:
/// the test holds that stream's write end until the readers have ended. The case reaps the child
/// itself, so the wait's poll of the child's id fails with `ECHILD`. A shell the case holds joins
/// the group the child leads ahead of that reap and stays in it to the case's end: the kernel keeps
/// an id that names a process group from every new process, so the poll reaches no other process.
#[test]
fn a_failed_wait_abandons_the_readers_and_fails() {
    use std::os::unix::process::CommandExt;
    let (mut watched, held) = held_open();
    let pid = libc::pid_t::try_from(watched.child.id()).expect("a process id");
    let mut member = Command::new("/bin/sh")
        .args(["-c", "read -r line"])
        .process_group(pid)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("a shell joins the group the child leads");
    let joined = libc::pid_t::try_from(member.id()).expect("a process id");
    let joined = crate::process_support::Stat::read(joined).ok().flatten();
    assert_eq!(
        joined.map(|stat| stat.group),
        Some(pid),
        "the shell's group"
    );
    let mut status = 0;
    // SAFETY: `&mut status` provides writable storage for the duration of `waitpid`.
    let reaped = unsafe { libc::waitpid(pid, &mut status, 0) };
    assert_eq!(reaped, pid);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let Watched {
        child,
        out,
        err,
        cancel,
        finished,
    } = &mut watched;
    assert!(!err.is_finished(), "the reader of the held stream reads on");
    let waited = wait(
        &mut record,
        child,
        cancel,
        finished,
        Instant::now(),
        SLICE * 600,
        Instant::now,
        Finished::wait,
    );
    drop(member.stdin.take());
    let left = member.wait().expect("the shell is reaped");
    assert_eq!(
        left.code(),
        Some(1),
        "the shell ends at the end of its input"
    );
    match waited {
        Err(Waited::Failed(error)) => assert_eq!(error.raw_os_error(), Some(libc::ECHILD)),
        _ => panic!("the wait fails"),
    }
    assert!(cancel.write.is_none(), "the cancel pipe is closed");
    closed(&[&*out, &*err]);
    drop(held);
}

/// A setup error stops the child, waits for the readers it is given and keeps its text. The rows are
/// the three states `output` can fail in after the spawn: no cancel pipe and no reader, a cancel pipe
/// and no reader, and a cancel pipe with one reader. The child ignores SIGTERM and holds both
/// streams, so its reap shows the SIGKILL and the wait. The row's reader reads a silent stream the
/// case holds, so the close of the cancel is what ends it, and its thread sets its [`Late`] flag
/// 50 ms into its teardown. The case reads that flag as set at the return of `unready`, which a
/// join of the thread gives. Each row requires the return in less than [`LEAVE`].
#[test]
fn a_setup_error_stops_the_child_and_waits_for_the_readers_it_is_given() {
    let argv = ["judge", "run"];
    let failed = Ended::Failed(CallFailed::no_answer(&argv, "the setup fails"));
    for (cancelled, started) in [(false, false), (true, false), (true, true)] {
        let label = format!("cancel {cancelled}, reader {started}");
        let mut watched = hanging();
        let mut row = Row {
            cancel: cancelled.then(|| Cancel::pipe().expect("a cancel pipe")),
            ..Row::default()
        };
        let reader = started.then(|| row.reader(Kept::Nowhere));
        let (child, cancel) = (&mut watched.child, row.cancel.as_mut());
        let error = io::Error::other("the setup fails");
        let begun = Instant::now();
        let ended = match reader {
            Some(reader) => unready(child, cancel, [reader], &row.finished, &argv, error),
            None => unready(child, cancel, [], &row.finished, &argv, error),
        };
        let joined = row.ended();
        assert!(begun.elapsed() < LEAVE, "{label}: {:?}", begun.elapsed());
        assert_eq!(ended, failed, "{label}");
        assert_eq!(
            joined,
            vec![true; usize::from(started)],
            "{label}: the reader's thread at the return"
        );
        assert!(
            gone(&watched.child),
            "{label}: the child is reaped at the return"
        );
        let closed_cancel = row.cancel.as_ref().map(|cancel| cancel.write.is_none());
        assert_eq!(
            closed_cancel,
            cancelled.then_some(true),
            "{label}: the cancel"
        );
        row.release();
        closed(&[&watched.out, &watched.err]);
    }
}

thread_local! {
    static LATE: std::cell::RefCell<Option<Late>> = const { std::cell::RefCell::new(None) };
}

/// `Late` sets its flag 50 ms into the end of the thread that holds it in [`LATE`], behind the
/// thread's closure. A join of that thread returns with the flag set, and a return without a join
/// comes ahead of the flag by that pause.
struct Late(Arc<AtomicBool>);

impl Drop for Late {
    fn drop(&mut self) {
        thread::sleep(Duration::from_millis(50));
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Where a reader's stream keeps its thread behind the cancel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kept {
    Nowhere,
    InRead,
    InClose,
}

/// A stream the case holds. One kept in its read polls ready and blocks in the read; the others stay
/// silent, so their reader waits in its poll, and one kept in its close blocks in its drop. A blocked
/// stream sets `entered` and returns once the case sets `freed`. It blocks on a reader's thread
/// alone, which [`LATE`] marks: a stream that reached no reader drops at once.
struct Held {
    stream: PipeReader,
    kept: Kept,
    entered: Arc<AtomicBool>,
    freed: Arc<AtomicBool>,
    ended: Arc<AtomicBool>,
}

impl Held {
    fn hold(&self, at: Kept) {
        if self.kept == at && LATE.with_borrow(Option::is_some) {
            self.entered.store(true, Ordering::SeqCst);
            while !self.freed.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

impl AsFd for Held {
    fn as_fd(&self) -> BorrowedFd<'_> {
        LATE.with_borrow_mut(|late| {
            late.get_or_insert_with(|| Late(Arc::clone(&self.ended)));
        });
        self.stream.as_fd()
    }
}

impl io::Read for Held {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        self.hold(Kept::InRead);
        Ok(0)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.hold(Kept::InClose);
    }
}

/// The readers of one row on [`Held`] streams, with what the case holds them by.
#[derive(Default)]
struct Row {
    cancel: Option<Cancel>,
    finished: Arc<Finished>,
    entered: Arc<AtomicBool>,
    freed: Arc<AtomicBool>,
    ended: Vec<Arc<AtomicBool>>,
    writers: std::sync::Mutex<Vec<PipeWriter>>,
}

impl Row {
    /// Starts a reader whose stream is kept at `kept`, and returns once a reader kept in its read
    /// has entered it.
    fn reader(&mut self, kept: Kept) -> Reader {
        let cancel = self
            .cancel
            .get_or_insert_with(|| Cancel::pipe().expect("a cancel pipe"));
        let (stream, writer) = io::pipe().expect("a pipe opens");
        let silent = (kept != Kept::InRead).then_some(writer);
        self.writers
            .lock()
            .expect("the writers lock")
            .extend(silent);
        self.ended.push(Arc::default());
        let held = Held {
            stream,
            kept,
            entered: Arc::clone(&self.entered),
            freed: Arc::clone(&self.freed),
            ended: Arc::clone(&self.ended[self.ended.len() - 1]),
        };
        let reader =
            read_all(held, cancel.reader(), Arc::clone(&self.finished)).expect("a reader starts");
        let start = Instant::now();
        while kept == Kept::InRead && !self.entered.load(Ordering::SeqCst) {
            within_limit(start, "the reader enters its read");
        }
        reader
    }

    fn ended(&self) -> Vec<bool> {
        let ended = |flag: &Arc<AtomicBool>| flag.load(Ordering::SeqCst);
        self.ended.iter().map(ended).collect()
    }

    /// Lets every reader go: a held stream returns, and a silent stream reaches its end.
    fn release(&self) {
        self.freed.store(true, Ordering::SeqCst);
        self.writers.lock().expect("the writers lock").clear();
    }

    /// Cancels and runs `call` on a thread of its own. Returns what the call gave with each
    /// reader's [`Late`] flag as it stood on that thread at the call's return, or `None` for a call
    /// that has not returned within 30 s, which is let go. Every reader's thread has ended at the
    /// return.
    fn cancelled<T: Send>(&mut self, call: impl FnOnce() -> T + Send) -> Option<(T, Vec<bool>)> {
        self.cancel.as_mut().expect("a reader started").close();
        let (done, returned) = mpsc::channel();
        let row = &*self;
        let returned = thread::scope(|scope| {
            scope.spawn(move || {
                let gave = call();
                done.send((gave, row.ended()))
            });
            let returned = returned.recv_timeout(Duration::from_secs(30)).ok();
            if returned.is_none() {
                row.release();
            }
            returned
        });
        self.release();
        let start = Instant::now();
        while self.ended().contains(&false) {
            within_limit(start, "each reader's thread ends once the case lets it go");
        }
        returned
    }
}

/// What the clock of a row reads behind its first reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clock {
    /// The first reading again, so the wait ends at the readers' count alone, and [`LEAVE`] past it
    /// once the row has let its readers go.
    Still,
    /// [`LEAVE`] past the first reading.
    AtBound,
    /// [`LEAVE`] past the first reading, once the case has let the kept reader go and both are
    /// counted.
    Freed,
    /// 1 ns short of [`LEAVE`] twice, then [`LEAVE`].
    Short,
}

/// Each row is one way out of the wait, one reader of standard output and a clock; the reader of
/// standard error leaves at the cancel. A reader that leaves is joined: both threads have ended at
/// the return, which [`Late`] shows. A kept reader's row reads its clock once the kept reader is
/// inside its read or its close and the other reader's thread has ended, so the count stands at 1:
/// the call returns at the reading of [`LEAVE`] with the reader uncounted, the handles dropped and a
/// failure's added sentence. A reader that the case lets go during that reading is joined. The
/// short clock makes the call block twice for 1 ns with the count unchanged, so each block ends by
/// its timeout.
#[test]
fn a_cancel_joins_readers_that_leave_and_returns_without_one_kept_past_the_bound() {
    use Clock::{AtBound, Freed, Short, Still};
    use Kept::{InClose, InRead, Nowhere};
    assert_eq!(LEAVE, Duration::from_secs(2));
    let argv = ["judge", "run"];
    let failed = |reason: &str, joined: bool| {
        let unjoined = ", and a reader of the child's output did not end within 2s";
        let unjoined = if joined { "" } else { unjoined };
        Ended::Failed(CallFailed::no_answer(&argv, format!("{reason}{unjoined}")))
    };
    let cut: fn() -> Waited = || Waited::Cut(Ok(()));
    let unstopped: fn() -> Waited = || Waited::Cut(Err(io::Error::other("the kill fails")));
    let raised: fn() -> Waited = || Waited::Raised(Interrupted(Signal::Terminate));
    let refused: fn() -> Waited = || Waited::Failed(io::Error::other("the wait fails"));
    let interrupted = Ended::Interrupted(Interrupted(Signal::Terminate));
    let (timed, lost) = ("timed out after 1s", "the wait fails");
    let alive = "timed out after 1s, and the child was not stopped: the kill fails";
    let rows = [
        (cut, Nowhere, Still, failed(timed, true)),
        (cut, InRead, AtBound, failed(timed, false)),
        (cut, InClose, AtBound, failed(timed, false)),
        (raised, Nowhere, Still, interrupted.clone()),
        (raised, InRead, AtBound, interrupted.clone()),
        (raised, InClose, AtBound, interrupted),
        (refused, Nowhere, Still, failed(lost, true)),
        (refused, InRead, AtBound, failed(lost, false)),
        (refused, InClose, AtBound, failed(lost, false)),
        (cut, InRead, Freed, failed(timed, true)),
        (cut, InRead, Short, failed(timed, false)),
        (unstopped, Nowhere, Still, failed(alive, true)),
        (unstopped, InRead, AtBound, failed(alive, false)),
    ];
    for (at, (end, kept, clock, expected)) in rows.into_iter().enumerate() {
        let label = format!("row {at} {kept:?} {clock:?}");
        let mut row = Row::default();
        let readers = [row.reader(kept), row.reader(Nowhere)];
        let (finished, entered) = (Arc::clone(&row.finished), Arc::clone(&row.entered));
        let (freed, other) = (Arc::clone(&row.freed), Arc::clone(&row.ended[1]));
        let begun = Instant::now();
        let mut readings = 0;
        let now = || {
            readings += 1;
            let let_go = freed.load(Ordering::SeqCst);
            if readings == 1 || clock == Still {
                return begun + if let_go { LEAVE } else { Duration::ZERO };
            }
            if clock == Freed {
                freed.store(true, Ordering::SeqCst);
            }
            let settled = || match clock {
                Freed => finished.count() == READERS,
                _ => entered.load(Ordering::SeqCst) && other.load(Ordering::SeqCst),
            };
            while !settled() {
                within_limit(
                    begun,
                    "the readers reach the state the row reads its clock in",
                );
            }
            let short = clock == Short && readings <= 3;
            begun + LEAVE - Duration::from_nanos(u64::from(short))
        };
        let (end, cut) = (end(), Duration::from_secs(1));
        let call = || unanswered(end, readers, &finished, &argv, cut, now);
        let returned = row.cancelled(call);
        let (returned, ended) = returned.unwrap_or_else(|| panic!("{label}: no return in 30 s"));
        let joined = matches!(clock, Still | Freed);
        assert_eq!(returned, expected, "{label}");
        assert_eq!(
            ended[0], joined,
            "{label}: the reader's thread at the return"
        );
        assert!(
            ended[1],
            "{label}: the second reader's thread at the return"
        );
        let due = [(AtBound, 2), (Freed, 2), (Short, 4)];
        let due = due.iter().find(|(of, _)| *of == clock);
        assert!(
            due.is_none_or(|(_, due)| *due == readings),
            "{label}: {readings} readings of the clock"
        );
    }
}

/// One reader, as where the second reader's thread cannot start, is joined where it leaves at the
/// cancel and is left behind at the reading of [`LEAVE`] where it is kept in its read.
#[test]
fn the_wait_behind_a_cancel_counts_the_readers_it_is_given() {
    for kept in [Kept::Nowhere, Kept::InRead] {
        let mut row = Row::default();
        let readers = [row.reader(kept)];
        let (finished, freed) = (Arc::clone(&row.finished), Arc::clone(&row.freed));
        let begun = Instant::now();
        let mut readings = 0;
        let now = || {
            readings += 1;
            let passed = kept == Kept::InRead || freed.load(Ordering::SeqCst);
            begun
                + if readings > 1 && passed {
                    LEAVE
                } else {
                    Duration::ZERO
                }
        };
        let returned = row.cancelled(|| join_within(readers, &finished, now));
        let (joined, ended) = returned.unwrap_or_else(|| panic!("{kept:?}: no return in 30 s"));
        assert_eq!(joined, kept == Kept::Nowhere, "{kept:?}");
        assert_eq!(
            ended,
            [joined],
            "{kept:?}: the reader's thread at the return"
        );
    }
}

#[test]
fn a_signal_during_the_search_starts_no_process() {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    record.arm();
    let env = [];
    let call = Call {
        argv: &["sts", "get-caller-identity"],
        retry: true,
        cut: Duration::from_secs(5),
        env: &env,
    };
    let ended = run(&mut record, &call, |_| {
        delivered.deliver(Signal::Terminate);
        Some(PathBuf::from("/dev/null"))
    });
    assert_eq!(
        ended,
        Err(Ended::Interrupted(Interrupted(Signal::Terminate)))
    );
    assert!(!record.is_armed());
    assert_eq!(record.pending(), None);
    let failed = run(&mut record, &call, |_| Some(PathBuf::from("/dev/null")));
    assert!(
        matches!(failed, Err(Ended::Failed(_))),
        "the same search with no signal reaches the spawn: {failed:?}"
    );
}

#[test]
fn the_pause_between_turns_stays_within_a_slice() {
    let mut watched = hanging();
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    record.arm();
    let Watched {
        child,
        cancel,
        finished,
        ..
    } = &mut watched;
    let (waited, late) = thread::scope(|scope| {
        let sender = scope.spawn(|| {
            thread::sleep(Duration::from_millis(1100));
            let at = Instant::now();
            delivered.deliver(Signal::Terminate);
            at
        });
        let waited = wait(
            &mut record,
            child,
            cancel,
            finished,
            Instant::now(),
            SLICE * 600,
            Instant::now,
            Finished::wait,
        );
        let returned = Instant::now();
        (waited, returned - sender.join().expect("the sender ends"))
    });
    assert!(matches!(
        waited,
        Err(Waited::Raised(Interrupted(Signal::Terminate)))
    ));
    assert!(late < Duration::from_millis(500), "{late:?}");
    assert!(gone(child));
}

/// The child of the case below. `turns` prints the count of voluntary context switches of the
/// thread `$1` of the child's parent, which rises once for each sleep of that thread. The child
/// holds both pipes of its call open until that count stands two above its first reading, and
/// then for ten seconds more.
const WATCHER: &str = r#"turns() {
  while read -r name count; do
    [ "$name" != voluntary_ctxt_switches: ] || printf '%s\n' "$count"
  done < "/proc/$PPID/task/$1/status"
}
first=$(turns "$1")
[ -n "$first" ] || exit 64
until [ "$(turns "$1")" -ge "$((first + 2))" ]; do /bin/sleep 0.01; done
exec /bin/sleep 10"#;

/// `output` blocks between the turns of its wait: while its child holds both pipes open, the
/// calling thread sleeps from one look to the next and uses next to no processor time.
///
/// The child, [`WATCHER`], sees the turns. It stays until the calling thread has gone to sleep
/// twice while the child ran, which puts a look of the wait between two blocks of it. A wait
/// whose block returns at once never sleeps, whatever share of a processor the host gives its
/// thread, and a thread that the host holds off its processor does not sleep either: the child
/// of such a call stays until the cut of 60 s ends the call, and the case fails at its result.
///
/// Behind the turns it saw, the child sleeps ten seconds with both pipes open, and the case
/// reads the calling thread's processor time over the whole call against one second. The
/// reading excludes the thread's waits for a processor. A wait that blocks uses a small part of
/// a second in those ten, and a wait whose blocks end too early to rest its thread uses a
/// processor for a large part of them. The child counts no turn behind the two it saw: a wait
/// that blocks for its first turns and returns at once from a later one passes where its thread
/// shares a processor and gets under a second of it in those ten. The call also starts the
/// child and two reader threads on
/// that thread's time, and the one second stands clear of such a start beside other cases.
#[test]
fn output_blocks_between_the_turns_of_its_wait() {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    // SAFETY: `gettid` takes no argument and reads no memory of the caller.
    let caller = unsafe { libc::gettid() }.to_string();
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", WATCHER, "sh", caller.as_str()])
        .stdin(Stdio::null());
    let cut = Duration::from_secs(60);
    let (ended, spent) = with_cpu_time(|| output(&mut record, command, &["watcher"], cut));
    assert_eq!(
        ended,
        Ok(String::new()),
        "the child saw no two sleeps of the calling thread, or the call missed its reply"
    );
    assert!(spent < Duration::from_secs(1), "{spent:?}");
}

#[test]
fn the_last_read_raises_in_place_of_any_result_and_keeps_a_raised_one() {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    for ended in [
        Ok(String::from("{}")),
        Err(Ended::Failed(CallFailed::no_answer(&["sts", "x"], "cut"))),
    ] {
        record.arm();
        delivered.deliver(Signal::Hangup);
        assert_eq!(
            finish(&mut record, ended),
            Err(Ended::Interrupted(Interrupted(Signal::Hangup)))
        );
        assert!(!record.is_armed());
    }
    let raised = Err(Ended::Interrupted(Interrupted(Signal::Terminate)));
    delivered.deliver(Signal::Interrupt);
    assert_eq!(finish(&mut record, raised.clone()), raised);
    assert_eq!(record.pending(), Some(Signal::Interrupt));
    assert_eq!(finish(&mut record, Ok(String::new())), Ok(String::new()));
}
