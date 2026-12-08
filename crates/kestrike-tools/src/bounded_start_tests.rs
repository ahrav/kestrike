//! A pipe's write end can stay open in a child that another test's thread forks until that child's
//! `exec`, so a case that closes a write end waits for `POLLHUP` on the read end before it judges.

use std::cell::Cell;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::{
    Bounds, CHUNK, Capture, Cut, Ended, Found, LINE, NAMES, Reader, Shared, TRIES, Watch,
    concluded, held, judged, merged, nonblocking, polled, probed, queued, unsigned,
};
use crate::json::Integer;
use crate::process::{Interrupt, Leader};

const PATIENCE: Duration = Duration::from_secs(30);

fn bounds(seconds: u64, bytes: u64) -> Bounds {
    Bounds::new(&Integer::from(seconds), &Integer::from(bytes)).expect("the bounds hold")
}

fn hung_up(fd: BorrowedFd<'_>) {
    let begun = Instant::now();
    while polled(fd).expect("the pipe polls") & libc::POLLHUP == 0 {
        assert!(begun.elapsed() < PATIENCE, "the pipe hangs up");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn seeded(bytes: &[u8]) -> File {
    let (reader, mut writer) = io::pipe().expect("the tool's pipe is made");
    writer.write_all(bytes).expect("the bytes are written");
    drop(writer);
    let reader = OwnedFd::from(reader);
    nonblocking(reader.as_fd()).expect("the read end is made nonblocking");
    hung_up(reader.as_fd());
    File::from(reader)
}

fn open() -> (File, io::PipeWriter) {
    let (reader, writer) = io::pipe().expect("the tool's pipe is made");
    let reader = OwnedFd::from(reader);
    nonblocking(reader.as_fd()).expect("the read end is made nonblocking");
    (File::from(reader), writer)
}

/// The test drives each watch on the returned `Reader` directly. Each read of it takes `chunk`
/// bytes at most, and `exited` is the leader's exit as the reader sees it.
fn reader(pipe: File, at: usize, bound: usize, chunk: usize, exited: bool) -> Reader {
    let (_, wake) = UnixStream::pair().expect("the wake socket pair is made");
    let shared = Shared {
        exited: AtomicBool::new(exited),
        stopped: AtomicBool::new(false),
        found: Mutex::new([None, None]),
        wake,
    };
    Reader {
        shared: Arc::new(shared),
        pipe: Arc::new(pipe),
        at,
        bound,
        bytes: Vec::new(),
        chunk: vec![0; chunk],
        tries: TRIES,
        due: None,
    }
}

/// `reopened` models an external writer that acquires a write end through the reader's `/proc`
/// entry.
fn reopened(pipe: &File) -> File {
    File::options()
        .write(true)
        .open(format!("/proc/self/fd/{}", pipe.as_raw_fd()))
        .expect("the pipe opens for writing")
}

/// `reported` waits until the reader of stream `at` has stored its finding.
fn reported(shared: &Shared, at: usize) {
    let begun = Instant::now();
    let stored = || {
        let found = shared.found.lock();
        found.unwrap_or_else(PoisonError::into_inner)[at].is_some()
    };
    while !stored() {
        assert!(begun.elapsed() < PATIENCE, "the reader reports");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn found(watch: Watch) -> Found {
    match watch {
        Watch::Found(found) => found,
        Watch::Idle => panic!("the watch left the pipe idle"),
        Watch::Busy => panic!("the watch used its reads"),
    }
}

fn is_held(found: Found, name: &str) {
    match found {
        Found::Held(reason) => assert_eq!(reason, held(name)),
        other => panic!("{name}: {other:?}"),
    }
}

/// The capture's streams are at their end, so the second read alone decides each row.
#[test]
fn a_leader_running_at_the_cutoff_is_read_again_and_an_exit_read_there_is_clean() {
    let (requester, _held) = io::pipe().expect("the requester's pipe is made");
    let interrupt = Interrupt::new();
    let rereads = Cell::new(0);
    let reread = |state: Leader| {
        let rereads = &rereads;
        move || {
            rereads.set(rereads.get() + 1);
            Ok(state)
        }
    };
    let limit = Err("the limit of 2 seconds passed".to_owned());
    let rows = [
        (Leader::Exited, Some(Ok(()))),
        (Leader::Running, Some(limit)),
        (Leader::Reaped, None),
    ];
    for (state, end) in rows {
        let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
        let decided = concluded(
            Ok(Leader::Running),
            reread(state),
            &mut capture,
            &interrupt,
            bounds(2, 16),
        );
        assert_eq!(decided, end, "{state:?}");
    }
    assert_eq!(rereads.get(), 3);
}

fn never() -> io::Result<Leader> {
    panic!("the leader is read a second time")
}

#[test]
fn a_signal_a_cut_or_a_reap_is_judged_with_no_second_read() {
    let (requester, _held) = io::pipe().expect("the requester's pipe is made");
    let signalled = Interrupt::new();
    signalled.record(libc::SIGTERM);
    let quiet = Interrupt::new();
    let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
    let decided = concluded(
        Ok(Leader::Running),
        never,
        &mut capture,
        &signalled,
        bounds(2, 16),
    );
    assert_eq!(decided, Some(Err("took signal 15".to_owned())));
    let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
    capture.cut = Some(Cut::Requester);
    let decided = concluded(
        Ok(Leader::Running),
        never,
        &mut capture,
        &quiet,
        bounds(2, 16),
    );
    let reason = "the requester's end of standard input closed or sent a byte";
    assert_eq!(decided, Some(Err(reason.to_owned())));
    let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
    let decided = concluded(
        Ok(Leader::Reaped),
        never,
        &mut capture,
        &quiet,
        bounds(2, 16),
    );
    assert_eq!(decided, None);
}

/// Each pipe holds a byte ahead of the exit; the rows differ in whether the case still holds the
/// write end, as a process the leader started would.
#[test]
fn a_writer_behind_the_exit_names_its_stream_whatever_the_pipe_holds() {
    for (at, name) in NAMES.into_iter().enumerate() {
        for kept in [true, false] {
            let (requester, _held) = io::pipe().expect("the requester's pipe is made");
            let (reader, mut writer) = io::pipe().expect("the tool's pipe is made");
            writer.write_all(b"x").expect("the byte is written");
            let writer = kept.then_some(writer);
            if !kept {
                hung_up(reader.as_fd());
            }
            let mut capture =
                Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
            let started = capture.reading(at, OwnedFd::from(reader));
            assert_eq!(started, Ok(()), "{name}");
            let interrupt = Interrupt::new();
            let decided = concluded(
                Ok(Leader::Exited),
                never,
                &mut capture,
                &interrupt,
                bounds(2, 16),
            );
            if kept {
                assert_eq!(decided, Some(Err(held(name))));
            } else {
                assert_eq!(decided, Some(Ok(())), "{name}");
                let mut streams = [Vec::new(), Vec::new()];
                streams[at] = b"x".to_vec();
                let (stdout, stderr) = capture.streams();
                assert_eq!([stdout, stderr], streams, "{name}");
            }
            assert_eq!(capture.joined(), None, "{name}");
            drop(writer);
        }
    }
}

/// The pipe holds two bytes, each read takes one and each watch makes one read, so a drain that
/// stops behind one watch leaves a byte unread. The case publishes the leader's exit ahead of the
/// reader's start, so each watch of the reader's thread runs behind the exit.
#[test]
fn a_pipe_whose_writers_are_gone_is_read_to_its_end_past_one_watch() {
    let mut one = reader(seeded(b"pp"), 0, 64, 1, false);
    one.tries = 1;
    assert!(matches!(one.watch(), Watch::Busy), "one watch ends");
    assert_eq!(one.bytes, b"p", "one watch leaves a byte");
    let (requester, _held) = io::pipe().expect("the requester's pipe is made");
    let mut capture = Capture::reserved(64, requester.as_fd()).expect("the capture reserves");
    capture.tries = 1;
    capture.spare[0] = Some((Vec::new(), vec![0; 1]));
    capture.shared.exited.store(true, Ordering::SeqCst);
    let started = capture.reading(0, OwnedFd::from(seeded(b"pp")));
    assert_eq!(started, Ok(()));
    let interrupt = Interrupt::new();
    let decided = concluded(
        Ok(Leader::Exited),
        never,
        &mut capture,
        &interrupt,
        bounds(2, 64),
    );
    assert_eq!(decided, Some(Ok(())));
    assert!(
        capture.open[0].is_none(),
        "the drain reached the pipe's end"
    );
    assert_eq!(capture.streams().0, b"pp");
    assert_eq!(capture.joined(), None);
}

/// The first reader's one-byte buffer makes `bytes.len()` count reads; the second reader can keep
/// up to `CHUNK` bytes per read, and a read of the source can return fewer.
#[test]
fn one_watch_reads_a_pipe_at_most_its_tries() {
    let zeros = || File::open("/dev/zero").expect("the null source opens");
    let mut counted = reader(zeros(), 0, 1 << 30, 1, false);
    assert!(matches!(counted.watch(), Watch::Busy));
    assert_eq!(counted.bytes.len(), TRIES);
    let mut whole = reader(zeros(), 0, 1 << 30, CHUNK, false);
    assert!(matches!(whole.watch(), Watch::Busy));
    assert!(whole.bytes.len() <= TRIES * CHUNK, "{}", whole.bytes.len());
}

/// The requester holds a byte from the start, and each row stores a reader's finding ahead of the
/// watch, so a watch that polled the requester first would record the requester's cut.
#[test]
fn a_watch_takes_the_readers_findings_ahead_of_its_poll_of_the_requester() {
    let (requester, mut sender) = io::pipe().expect("the requester's pipe is made");
    sender.write_all(b"x").expect("the byte is sent");
    for at in [0, 1] {
        let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
        capture.shared.report(at, Found::Cut(Cut::Lines));
        assert!(capture.watch());
        assert!(matches!(capture.cut, Some(Cut::Lines)), "{:?}", capture.cut);
    }
    let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
    assert!(capture.watch());
    assert!(
        matches!(capture.cut, Some(Cut::Requester)),
        "{:?}",
        capture.cut
    );
}

#[test]
fn a_watch_that_takes_both_ends_leaves_the_requester_s_close_to_the_next_watch() {
    let (requester, sender) = io::pipe().expect("the requester's pipe is made");
    let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
    for at in [0, 1] {
        let started = capture.reading(at, OwnedFd::from(seeded(b"")));
        assert_eq!(started, Ok(()));
        reported(&capture.shared, at);
    }
    assert!(!capture.watch(), "the requester is idle");
    assert!(
        capture.open.iter().all(Option::is_none),
        "both ends are taken"
    );
    drop(sender);
    hung_up(requester.as_fd());
    assert!(capture.watch());
    assert!(
        matches!(capture.cut, Some(Cut::Requester)),
        "{:?}",
        capture.cut
    );
    assert_eq!(capture.joined(), None);
}

/// The pipe's writer stays open and idle, so only the cutoff, the signal or the window ends a turn,
/// and the reader waits in its poll until the join closes the wake socket.
#[test]
fn a_turn_ends_at_the_cutoff_or_a_signal_and_otherwise_at_its_window() {
    let (requester, _held) = io::pipe().expect("the requester's pipe is made");
    let (reader, _writer) = io::pipe().expect("the tool's pipe is made");
    let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
    let started = capture.reading(0, OwnedFd::from(reader));
    assert_eq!(started, Ok(()));
    let quiet = Interrupt::new();
    assert!(
        capture.turn(&quiet, Instant::now()),
        "the cutoff ends the turn"
    );
    let later = Instant::now() + Duration::from_secs(3600);
    let signalled = Interrupt::new();
    signalled.record(libc::SIGHUP);
    assert!(capture.turn(&signalled, later), "the signal ends the turn");
    let begun = Instant::now();
    assert!(!capture.turn(&quiet, later), "the window ends the turn");
    assert!(begun.elapsed() >= capture.window, "{:?}", begun.elapsed());
    assert!(capture.cut.is_none(), "{:?}", capture.cut);
    assert_eq!(capture.joined(), None, "the idle reader ends at the join");
}

/// The writer sends each byte once the pipe is empty and then closes. The turn's window of 120
/// seconds outlasts the case, so the turn returns at the reader's report of the pipe's end.
#[test]
fn a_turn_returns_at_the_pipe_s_end_with_the_bytes_that_arrived() {
    let (requester, _held) = io::pipe().expect("the requester's pipe is made");
    let (reader, mut writer) = io::pipe().expect("the tool's pipe is made");
    let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
    capture.window = Duration::from_secs(120);
    let started = capture.reading(0, OwnedFd::from(reader));
    assert_eq!(started, Ok(()));
    let sender = std::thread::spawn(move || {
        for byte in *b"abc" {
            writer.write_all(&[byte]).expect("the byte is written");
            let begun = Instant::now();
            while queued(writer.as_fd()).expect("the pipe counts") > 0 {
                assert!(begun.elapsed() < PATIENCE, "the byte is read");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    });
    let later = Instant::now() + Duration::from_secs(3600);
    let begun = Instant::now();
    assert!(
        !capture.turn(&Interrupt::new(), later),
        "the pipe's end ends the turn"
    );
    assert!(begun.elapsed() < capture.window, "{:?}", begun.elapsed());
    sender.join().expect("the writer ends");
    assert!(capture.open[0].is_none(), "the turn took the pipe's end");
    assert_eq!(capture.streams().0, b"abc");
    assert_eq!(capture.joined(), None);
}

/// The case holds the write end, so the pipe is open and empty at each read. The control is the
/// same read while the leader runs, which leaves the pipe idle.
#[test]
fn a_read_that_blocks_on_an_open_pipe_behind_the_exit_is_the_held_stream_end() {
    for (at, name) in NAMES.into_iter().enumerate() {
        let (pipe, _writer) = open();
        let mut reader = reader(pipe, at, 16, CHUNK, false);
        assert!(matches!(reader.reads(false), Watch::Idle), "{name}");
        is_held(found(reader.reads(true)), name);
    }
}

/// The empty capture models both streams at their end, so the case isolates the requester's end.
#[test]
fn an_exit_behind_both_streams_ends_is_refused_where_the_requester_reached_its_end() {
    let (requester, sender) = io::pipe().expect("the requester's pipe is made");
    drop(sender);
    hung_up(requester.as_fd());
    let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
    let interrupt = Interrupt::new();
    let decided = concluded(
        Ok(Leader::Exited),
        never,
        &mut capture,
        &interrupt,
        bounds(2, 16),
    );
    let reason = "the requester's end of standard input closed or sent a byte";
    assert_eq!(decided, Some(Err(reason.to_owned())));
}

/// The pipe holds three bytes and reports `POLLHUP` when the reader counts it. The test then
/// reopens a write end and keeps the writer active. The test waits until the queue exceeds three
/// bytes. Each row makes one call that may make one read: `watch` polls again and reports the
/// writer with no byte read, while `reads` keeps the three counted bytes of a longer read and
/// reports the writer.
#[test]
fn a_pipe_kept_readable_behind_the_count_is_the_held_stream_end_in_one_watch() {
    for polls in [true, false] {
        let mut reader = reader(seeded(b"abc"), 0, 1 << 30, CHUNK, true);
        reader.tries = 1;
        assert_eq!(reader.counted(), Ok(()));
        assert_eq!(reader.due, Some(3));
        let mut writer = reopened(&reader.pipe);
        let left = Arc::new(AtomicBool::new(false));
        let leaves = Arc::clone(&left);
        let filler = std::thread::spawn(move || {
            while !leaves.load(Ordering::SeqCst) && writer.write_all(&[0; 16]).is_ok() {}
        });
        let begun = Instant::now();
        while queued(reader.pipe.as_fd()).expect("the pipe counts") <= 3 {
            assert!(begun.elapsed() < PATIENCE, "the writer fills the pipe");
            std::thread::sleep(Duration::from_millis(1));
        }
        let watch = if polls {
            reader.watch()
        } else {
            reader.reads(true)
        };
        is_held(found(watch), NAMES[0]);
        let kept = std::mem::take(&mut reader.bytes);
        left.store(true, Ordering::SeqCst);
        drop(reader);
        filler.join().expect("the writer ends");
        assert_eq!(kept, if polls { &b""[..] } else { b"abc" }, "{polls}");
    }
}

/// Each row's pipe reports `POLLHUP` at every poll of its reader. In the first row a writer opens
/// the pipe between the reader's count and its first poll, writes one byte and closes, so the read
/// returns four bytes against a count of three. The control row reads the three bytes and the
/// end.
#[test]
fn a_byte_past_the_count_shows_a_writer_that_came_and_left_ahead_of_the_poll() {
    for writes in [true, false] {
        let mut reader = reader(seeded(b"abc"), 0, 16, CHUNK, true);
        assert_eq!(reader.counted(), Ok(()));
        if writes {
            let mut writer = reopened(&reader.pipe);
            writer.write_all(b"d").expect("the byte is written");
            drop(writer);
            hung_up(reader.pipe.as_fd());
        }
        match (writes, found(reader.watch())) {
            (true, found) => is_held(found, NAMES[0]),
            (false, Found::End(bytes)) => assert_eq!(bytes, b"abc"),
            (false, other) => panic!("{other:?}"),
        }
    }
}

/// The first watch reads one of the two bytes. When the writer opens, the second watch reports the
/// writer before reading the remaining byte. The control row keeps the write end closed and reads
/// both bytes and the end.
#[test]
fn a_writer_that_opens_the_pipe_between_two_watches_is_found_at_the_next_poll() {
    for opens in [true, false] {
        let mut reader = reader(seeded(b"pp"), 1, 16, 1, true);
        reader.tries = 1;
        assert!(matches!(reader.watch(), Watch::Busy), "{opens}");
        assert_eq!(reader.due, Some(1), "{opens}");
        let writer = opens.then(|| reopened(&reader.pipe));
        if opens {
            is_held(found(reader.watch()), NAMES[1]);
            assert_eq!(reader.bytes, b"p");
        } else {
            assert!(matches!(reader.watch(), Watch::Busy));
            match found(reader.watch()) {
                Found::End(bytes) => assert_eq!(bytes, b"pp"),
                other => panic!("{other:?}"),
            }
        }
        drop(writer);
    }
}

/// Each row counts a pipe whose bytes fit the stream's bound. A writer then adds `extra`, which
/// passes the bound named in the row, and closes. The read keeps the counted bytes and reports the
/// writer. In each control the counted bytes themselves pass the bound, and the cut stands.
#[test]
fn bytes_past_the_count_are_a_writer_s_and_not_the_stream_s_own_past_its_bound() {
    type Row = (usize, usize, &'static [u8], &'static [u8], &'static str);
    let rows: [Row; 3] = [
        (0, 3, b"abc", b"d", "standard output passed 3 bytes"),
        (
            1,
            16,
            b"a\n",
            b"b",
            "standard error held more than one line",
        ),
        (
            1,
            3,
            b"abc",
            b"d",
            "standard error held a line of more than",
        ),
    ];
    for (at, bound, seed, extra, cut) in rows {
        let mut first = reader(seeded(seed), at, bound, CHUNK, true);
        assert_eq!(first.counted(), Ok(()));
        let mut writer = reopened(&first.pipe);
        writer.write_all(extra).expect("the bytes are written");
        drop(writer);
        hung_up(first.pipe.as_fd());
        is_held(found(first.watch()), NAMES[at]);
        assert_eq!(first.bytes, seed, "{cut}");
        let whole = [seed, extra].concat();
        let mut control = reader(seeded(&whole), at, bound, CHUNK, true);
        match found(control.watch()) {
            Found::Cut(found) => assert!(found.reason(3).starts_with(cut), "{found:?}"),
            other => panic!("{cut}: {other:?}"),
        }
    }
}

/// The reader's bound of 16 bytes is below `LINE`. The pipe stays open, so the read behind the
/// sixteenth byte returns `Watch::Idle`. The seventeenth byte makes the line exceed the reader's
/// bound and triggers `Found::Cut(Cut::Long)`.
#[test]
fn a_line_of_standard_error_is_long_one_byte_past_its_reader_s_bound() {
    const { assert!(16 < LINE) };
    let (pipe, mut writer) = open();
    let mut reader = reader(pipe, 1, 16, CHUNK, false);
    writer.write_all(&[b'a'; 16]).expect("the line is written");
    assert!(matches!(reader.watch(), Watch::Idle));
    assert_eq!(reader.bytes.len(), 16);
    writer.write_all(b"a").expect("the byte is written");
    match found(reader.watch()) {
        Found::Cut(Cut::Long) => {}
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_cut_of_the_same_watch_stands_ahead_of_a_held_stream() {
    let (requester, _held) = io::pipe().expect("the requester's pipe is made");
    for (cut, reason) in [
        (true, "standard error held more than one line".to_owned()),
        (false, held(NAMES[0])),
    ] {
        let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
        capture.shared.report(0, Found::Held(held(NAMES[0])));
        if cut {
            capture.shared.report(1, Found::Cut(Cut::Lines));
        }
        let decided = concluded(
            Ok(Leader::Exited),
            never,
            &mut capture,
            &Interrupt::new(),
            bounds(2, 16),
        );
        assert_eq!(decided, Some(Err(reason)), "{cut}");
    }
}

/// The open stream models a reader blocked in a kernel read. While the writer is open, the drain
/// detects the writer by polling the pipe.
#[test]
fn the_drain_ends_at_a_writer_and_at_its_bound_while_a_reader_reports_nothing() {
    let (requester, _held) = io::pipe().expect("the requester's pipe is made");
    for (at, name) in NAMES.into_iter().enumerate() {
        let (pipe, writer) = open();
        let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
        capture.drain = Duration::from_secs(1);
        capture.open[at] = Some(Arc::new(pipe));
        let interrupt = Interrupt::new();
        assert_eq!(capture.drained(&interrupt), Err(held(name)));
        drop(writer);
        let pipe = capture.open[at].as_ref().expect("the stream stays open");
        hung_up(pipe.as_fd());
        let begun = Instant::now();
        let reason =
            format!("the tool exited and its {name} was not read to its end within 1 seconds");
        assert_eq!(capture.drained(&interrupt), Err(reason));
        assert!(begun.elapsed() >= capture.drain, "{name}");
    }
}

/// Each row checks that [`concluded`] returns the row's reason while its closer is unfinished
/// and the exit is unpublished.
#[test]
fn the_wait_for_the_closer_returns_at_a_signal_a_requester_s_byte_or_close_and_a_reader_s_cut() {
    let (release, released) = std::sync::mpsc::channel::<()>();
    let released = Arc::new(Mutex::new(released));
    let requester = "the requester's end of standard input closed or sent a byte";
    let rows = [
        ("signal", "took signal 15"),
        ("byte", requester),
        ("close", requester),
        ("cut", "standard error held more than one line"),
    ];
    for (row, reason) in rows {
        let (input, writer) = io::pipe().expect("the requester's pipe is made");
        let mut writer = Some(writer);
        let mut capture = Capture::reserved(16, input.as_fd()).expect("the capture reserves");
        let released = Arc::clone(&released);
        capture.closer = Some(std::thread::spawn(move || {
            let released = released.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = released.recv_timeout(PATIENCE);
        }));
        let interrupt = Interrupt::new();
        match (row, writer.as_mut()) {
            ("signal", _) => interrupt.record(libc::SIGTERM),
            ("byte", Some(writer)) => writer.write_all(b"x").expect("the byte is written"),
            ("close", _) => {
                drop(writer.take());
                hung_up(input.as_fd());
            }
            _ => capture.shared.report(1, Found::Cut(Cut::Lines)),
        }
        let begun = Instant::now();
        let decided = concluded(
            Ok(Leader::Exited),
            never,
            &mut capture,
            &interrupt,
            bounds(2, 16),
        );
        assert_eq!(decided, Some(Err(reason.to_owned())), "{row}");
        assert!(begun.elapsed() < capture.drain, "{row}: the wait returned");
        let pending = |closer: &std::thread::JoinHandle<()>| !closer.is_finished();
        assert!(capture.closer.as_ref().is_some_and(pending), "{row}");
        assert!(!capture.shared.exited.load(Ordering::SeqCst), "{row}");
    }
    drop(release);
}

/// When `ended` is true, `judged` returns `Err(held(name))` for either `0` or `POLLIN | POLLHUP`:
/// the first result indicates an open writer; the second indicates unread data after the writer
/// closed.
#[test]
fn one_poll_answer_decides_a_stream_and_a_byte_behind_its_end_is_a_writer_s() {
    const IN: libc::c_short = libc::POLLIN;
    const HUP: libc::c_short = libc::POLLHUP;
    let name = NAMES[0];
    let reported = Err(format!("a poll of the tool's {name} reported an error"));
    let rows = [
        (0, true, Err(held(name))),
        (IN | HUP, true, Err(held(name))),
        (IN, true, Err(held(name))),
        (HUP, true, Ok(())),
        (0, false, Err(held(name))),
        (IN, false, Err(held(name))),
        (IN | HUP, false, Ok(())),
        (HUP, false, Ok(())),
        (HUP | libc::POLLERR, true, reported.clone()),
        (IN | HUP | libc::POLLNVAL, false, reported),
    ];
    for (events, ended, decided) in rows {
        assert_eq!(judged(Ok(events), name, ended), decided, "{events} {ended}");
    }
    for ended in [true, false] {
        let failed = io::Error::from_raw_os_error(libc::ENOMEM);
        let reason = format!("a poll of the tool's {name} failed: {failed}");
        assert_eq!(judged(Err(failed), name, ended), Err(reason), "{ended}");
    }
}

/// The test starts the reader before publishing the leader's exit; the reader may enter its poll
/// before or after publication. The test keeps the writer open and checks the report from the
/// reader's own watch. The case writes again while the reader has reported nothing, since the
/// reader may read the first byte in a watch it began ahead of the exit.
#[test]
fn a_running_reader_reports_a_writer_that_writes_behind_the_exit() {
    for (at, name) in NAMES.into_iter().enumerate() {
        let (requester, _held) = io::pipe().expect("the requester's pipe is made");
        let (pipe, mut writer) = io::pipe().expect("the tool's pipe is made");
        let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
        assert_eq!(capture.reading(at, OwnedFd::from(pipe)), Ok(()));
        capture.shared.exited.store(true, Ordering::SeqCst);
        let stored = |shared: &Shared| {
            let found = shared.found.lock();
            found.unwrap_or_else(PoisonError::into_inner)[at].take()
        };
        let mut reported = None;
        for _ in 0..8 {
            writer.write_all(b"x").expect("the byte is written");
            let begun = Instant::now();
            while reported.is_none() && begun.elapsed() < Duration::from_secs(2) {
                reported = stored(&capture.shared);
                std::thread::sleep(Duration::from_millis(1));
            }
            if reported.is_some() {
                break;
            }
        }
        is_held(reported.expect("the reader reports"), name);
        assert_eq!(capture.joined(), None, "{name}");
    }
}

fn in_read(fd: i32) -> bool {
    let opening = format!("{} 0x{fd:x} ", libc::SYS_read);
    let tasks = std::fs::read_dir("/proc/self/task").expect("the threads list");
    tasks.flatten().any(|task| {
        let record = std::fs::read_to_string(task.path().join("syscall"));
        record.is_ok_and(|record| record.starts_with(&opening))
    })
}

/// A thread of the case sits in `splice` from a socket into the pipe's write end. The socket's
/// low-water mark of two bytes keeps the call waiting behind the one byte it moves into the pipe,
/// with the pipe's lock held, until the case sends the second byte. The splicing thread blocks
/// every signal `pthread_sigmask` permits it to block before entering `splice`. An interrupting
/// signal can make `splice` return after the first byte and release the pipe lock. The case
/// starts the reader
/// once the pipe polls readable and waits until the reader's thread is inside its read. The turn
/// then returns at an expired cutoff, and the join names the reader at its bound of 200 ms. After
/// the second byte the reader's read returns, and the reader drops its share of the state.
#[test]
fn a_reader_inside_a_read_that_the_kernel_holds_delays_neither_the_turn_nor_the_join() {
    let (requester, _held) = io::pipe().expect("the requester's pipe is made");
    let (pipe, writer) = io::pipe().expect("the tool's pipe is made");
    let (source, mut sink) = UnixStream::pair().expect("the socket pair is made");
    let low: libc::c_int = 2;
    let size = libc::socklen_t::try_from(size_of::<libc::c_int>()).expect("a size fits");
    // SAFETY: `setsockopt` reads `size` bytes at the address of `low`, which outlives the call.
    let set = unsafe {
        let value = (&raw const low).cast();
        libc::setsockopt(
            source.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_RCVLOWAT,
            value,
            size,
        )
    };
    assert_eq!(set, 0, "{}", io::Error::last_os_error());
    sink.write_all(b"x")
        .expect("the socket's first byte is written");
    let splicer = std::thread::spawn(move || {
        // SAFETY: all-zero bytes are a valid `sigset_t`, which `sigfillset` initializes;
        // `pthread_sigmask` reads the set and stores no old mask through null.
        let blocked = unsafe {
            let mut all: libc::sigset_t = std::mem::zeroed();
            libc::sigfillset(&mut all);
            libc::pthread_sigmask(libc::SIG_BLOCK, &all, std::ptr::null_mut())
        };
        assert_eq!(blocked, 0, "{}", io::Error::from_raw_os_error(blocked));
        let null = std::ptr::null_mut();
        // SAFETY: `splice` takes both descriptors, the length and the flags by value, and reads a
        // null offset as the descriptor's own position. The thread owns both descriptors.
        unsafe { libc::splice(source.as_raw_fd(), null, writer.as_raw_fd(), null, 65536, 0) }
    });
    let begun = Instant::now();
    while polled(pipe.as_fd()).expect("the pipe polls") & libc::POLLIN == 0 {
        assert!(begun.elapsed() < PATIENCE, "the splice moves its byte");
        std::thread::sleep(Duration::from_millis(1));
    }
    let fd = pipe.as_raw_fd();
    let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
    capture.join = Duration::from_millis(200);
    assert_eq!(capture.reading(0, OwnedFd::from(pipe)), Ok(()));
    while !in_read(fd) {
        assert!(begun.elapsed() < PATIENCE, "the reader enters its read");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(capture.turn(&Interrupt::new(), Instant::now()));
    assert!(capture.cut.is_none(), "{:?}", capture.cut);
    let shared = Arc::clone(&capture.shared);
    let left = capture.joined();
    let reason = "the reader of the tool's standard output did not end within 0 seconds";
    assert_eq!(left.as_deref(), Some(reason));
    sink.write_all(b"y")
        .expect("the socket's second byte is written");
    let moved = splicer.join().expect("the splice returns");
    assert!(moved > 0, "{}", io::Error::last_os_error());
    while Arc::strong_count(&shared) > 1 {
        assert!(begun.elapsed() < PATIENCE, "the reader ends");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The test holds `release` through every join, so each waiting thread is unfinished there unless
/// its wait of 30 seconds expires first. The panicking thread has ended ahead of the join.
#[test]
fn the_join_names_each_reader_it_leaves_or_finds_panicked_and_joins_the_rest() {
    let (requester, _held) = io::pipe().expect("the requester's pipe is made");
    let (release, released) = std::sync::mpsc::channel::<()>();
    let released = Arc::new(Mutex::new(released));
    let waits = || {
        let released = Arc::clone(&released);
        std::thread::spawn(move || {
            let released = released.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = released.recv_timeout(PATIENCE);
        })
    };
    let ended = |panics: bool| {
        let thread = std::thread::spawn(move || {
            if panics {
                std::panic::resume_unwind(Box::new(()));
            }
        });
        let begun = Instant::now();
        while !thread.is_finished() {
            assert!(begun.elapsed() < PATIENCE, "the thread ends");
            std::thread::sleep(Duration::from_millis(1));
        }
        thread
    };
    let unfinished =
        |name: &str| format!("the reader of the tool's {name} did not end within 0 seconds");
    let rows = [
        (
            [Some(waits()), Some(ended(false))],
            Some(unfinished(NAMES[0])),
        ),
        (
            [Some(waits()), Some(waits())],
            Some(format!(
                "{}; {}",
                unfinished(NAMES[0]),
                unfinished(NAMES[1])
            )),
        ),
        (
            [Some(ended(false)), Some(ended(true))],
            Some("the reader of the tool's standard error panicked".to_owned()),
        ),
        ([Some(ended(false)), None], None),
    ];
    for (readers, left) in rows {
        let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
        capture.join = Duration::from_millis(50);
        capture.readers = readers;
        assert_eq!(capture.joined(), left);
    }
    let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
    capture.join = Duration::from_millis(50);
    capture.closer = Some(waits());
    let left = "the closer of the tool's write ends did not end within 0 seconds";
    assert_eq!(capture.joined().as_deref(), Some(left));
    drop(release);
}

#[test]
fn a_reader_left_by_the_join_stops_a_clean_end_and_follows_every_other_reason() {
    let clean = || Ended::Clean {
        code: 0,
        stdout: b"out".to_vec(),
        stderr: Vec::new(),
    };
    let left = || Some("left".to_owned());
    assert_eq!(merged(None, clean()), clean());
    assert_eq!(merged(left(), clean()), Ended::Stopped("left".to_owned()));
    let stopped = Ended::Stopped("the limit of 2 seconds passed".to_owned());
    let both = Ended::Stopped("the limit of 2 seconds passed; left".to_owned());
    assert_eq!(merged(left(), stopped), both);
    let refused = Ended::Refused("took signal 15".to_owned());
    let both = Ended::Refused("took signal 15; left".to_owned());
    assert_eq!(merged(left(), refused), both);
}

#[test]
fn a_count_of_two_gibibytes_or_more_keeps_its_value() {
    let wide = |count: u32| usize::try_from(count).expect("a `usize` of Linux holds 32 bits");
    assert_eq!(unsigned(libc::c_int::MIN), wide(1 << 31));
    assert_eq!(unsigned(-1), wide(u32::MAX));
    assert_eq!(unsigned(3), 3);
}

/// The test expects `probed` to return `Ok(())` for `/bin/sleep 0`; the child can exit before or
/// during the probe.
#[test]
fn the_probe_passes_on_an_ended_child_and_kills_one_that_outlasts_its_patience() {
    let spawned = |program: &str, arg: &str| {
        let mut command = std::process::Command::new(program);
        command.arg(arg).stdin(std::process::Stdio::null());
        command.spawn().expect("the child starts")
    };
    let id = |child: &std::process::Child| libc::pid_t::try_from(child.id()).expect("an id fits");
    let mut ended = spawned("/bin/sleep", "0");
    assert_eq!(probed(id(&ended), PATIENCE), Ok(()));
    assert!(ended.wait().expect("the child is reaped").success());
    let mut sleeps = spawned("/bin/sleep", "300");
    let refused = probed(id(&sleeps), Duration::from_millis(100));
    let status = sleeps.wait().expect("the child is reaped");
    let reason = "the probe's child did not end within 0 seconds";
    assert_eq!(refused, Err(reason.to_owned()));
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
}
