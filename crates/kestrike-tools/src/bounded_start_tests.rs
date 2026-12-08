//! A pipe's write end can stay open in a child that another test's thread forks until that child's
//! `exec`, so a case that closes a write end waits for `POLLHUP` on the read end before it judges.

use std::cell::Cell;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use super::{
    Bounds, CHUNK, Capture, Cut, Found, NAMES, Reader, TRIES, Watch, concluded, held, nonblocking,
    polled, queued,
};
use crate::json::Integer;
use crate::process::{Interrupt, Leader};

const PATIENCE: Duration = Duration::from_secs(30);

fn bounds(seconds: u64, bytes: u64) -> Bounds {
    Bounds::new(&Integer::from(seconds), &Integer::from(bytes)).expect("the bounds hold")
}

fn read_end(reader: io::PipeReader) -> File {
    let reader = OwnedFd::from(reader);
    nonblocking(reader.as_fd()).expect("the read end is made nonblocking");
    File::from(reader)
}

fn hung_up(fd: BorrowedFd<'_>) {
    let begun = Instant::now();
    while polled(fd).expect("the pipe polls") & libc::POLLHUP == 0 {
        assert!(begun.elapsed() < PATIENCE, "the pipe hangs up");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// `packets` makes a pipe in packet mode whose read end holds `count` packets of one byte each and
/// reports `POLLHUP`. The write end is nonblocking, so a pipe with fewer slots than `count` fails
/// the case at the first packet past them.
fn packets(count: usize) -> File {
    let mut fds = [-1; 2];
    // SAFETY: `fds` has room for the two descriptors that `pipe2` writes.
    let made = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_DIRECT | libc::O_CLOEXEC) };
    assert_eq!(made, 0, "{}", io::Error::last_os_error());
    // SAFETY: `pipe2` returned both descriptors, and each `OwnedFd` alone owns its descriptor.
    let (reader, writer) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    nonblocking(writer.as_fd()).expect("the write end is made nonblocking");
    let mut writer = File::from(writer);
    for packet in 1..=count {
        if let Err(error) = writer.write_all(b"p") {
            panic!("packet {packet} of {count} does not fit the pipe: {error}");
        }
    }
    drop(writer);
    nonblocking(reader.as_fd()).expect("the read end is made nonblocking");
    hung_up(reader.as_fd());
    File::from(reader)
}

/// The test drives each watch on the returned `Reader` directly.
fn reader(pipe: File, at: usize, bound: usize, tries: usize) -> Reader {
    Reader {
        pipe: Arc::new(pipe),
        at,
        bound,
        held: Vec::new(),
        chunk: vec![0; CHUNK],
        tries,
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
fn reported(capture: &Capture<'_>, at: usize) {
    let begun = Instant::now();
    let stored = || {
        let found = capture.shared.found.lock();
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
            let started = capture.reading(at, Some(OwnedFd::from(reader)));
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

/// The pipe holds more packets than one watch reads, so a drain that stops behind one watch leaves
/// packets unread.
#[test]
fn a_pipe_whose_writers_are_gone_is_read_to_its_end_past_one_watch() {
    let (tries, count) = (1, 2);
    let mut one = reader(packets(count), 0, 64, tries);
    assert!(matches!(one.watch(false), Watch::Busy), "one watch ends");
    assert_eq!(one.held.len(), tries, "one watch leaves packets");
    let (requester, _held) = io::pipe().expect("the requester's pipe is made");
    let mut capture = Capture::reserved(64, requester.as_fd()).expect("the capture reserves");
    capture.tries = tries;
    let started = capture.reading(0, Some(OwnedFd::from(packets(count))));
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
    assert_eq!(capture.streams().0, vec![b'p'; count]);
    assert_eq!(capture.joined(), None);
}

#[test]
fn one_watch_reads_a_pipe_at_most_its_tries() {
    let zeros = File::open("/dev/zero").expect("the null source opens");
    let mut reader = reader(zeros, 0, 1 << 30, TRIES);
    assert!(matches!(reader.watch(false), Watch::Busy));
    assert_eq!(reader.held.len(), TRIES * CHUNK);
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
        let (reader, writer) = io::pipe().expect("the tool's pipe is made");
        drop(writer);
        hung_up(reader.as_fd());
        let started = capture.reading(at, Some(OwnedFd::from(reader)));
        assert_eq!(started, Ok(()));
        reported(&capture, at);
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
    let started = capture.reading(0, Some(OwnedFd::from(reader)));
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
    assert!(!capture.turn(&quiet, later), "the window ends the turn");
    assert!(capture.cut.is_none(), "{:?}", capture.cut);
    assert_eq!(capture.joined(), None, "the idle reader ends at the join");
}

/// The writer sends each byte once the pipe is empty, so a turn that returned behind its first
/// watch would leave bytes unsent and the pipe open. The window outlasts the case.
#[test]
fn a_turn_takes_bytes_as_they_arrive_until_the_pipe_s_end() {
    let (requester, _held) = io::pipe().expect("the requester's pipe is made");
    let (reader, mut writer) = io::pipe().expect("the tool's pipe is made");
    let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
    capture.window = Duration::from_secs(120);
    let started = capture.reading(0, Some(OwnedFd::from(reader)));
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
    assert!(
        !capture.turn(&Interrupt::new(), later),
        "the pipe's end ends the turn"
    );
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
        let (pipe, _writer) = io::pipe().expect("the tool's pipe is made");
        let mut reader = reader(read_end(pipe), at, 16, TRIES);
        assert!(matches!(reader.reads(false), Watch::Idle), "{name}");
        match found(reader.reads(true)) {
            Found::Held(reason) => assert_eq!(reason, held(name)),
            other => panic!("{name}: {other:?}"),
        }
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
/// reopens a write end and starts a thread that writes zeros. The test waits until the queue
/// exceeds three bytes. Each row's first call returns the held-stream end with at most `CHUNK`
/// bytes kept: `watch` polls again and sees the writer, while `reads` detects the held stream by
/// reading more than the counted three bytes. The bound of 1 GiB is the only other end of the
/// reads.
#[test]
fn a_pipe_kept_readable_behind_the_first_poll_is_the_held_stream_end_in_one_watch() {
    for polls in [true, false] {
        let (pipe, mut writer) = io::pipe().expect("the tool's pipe is made");
        writer.write_all(b"abc").expect("the bytes are written");
        drop(writer);
        let pipe = read_end(pipe);
        hung_up(pipe.as_fd());
        let mut reader = reader(pipe, 0, 1 << 30, TRIES);
        assert_eq!(reader.counted(), Ok(()));
        assert_eq!(reader.due, Some(3));
        let mut writer = reopened(&reader.pipe);
        let left = Arc::new(AtomicBool::new(false));
        let leaves = Arc::clone(&left);
        let filler = std::thread::spawn(move || {
            while !leaves.load(Ordering::SeqCst) && writer.write_all(&[0; 4096]).is_ok() {}
        });
        let begun = Instant::now();
        while queued(reader.pipe.as_fd()).expect("the pipe counts") <= 3 {
            assert!(begun.elapsed() < PATIENCE, "the writer fills the pipe");
            std::thread::sleep(Duration::from_millis(1));
        }
        let watch = if polls {
            reader.watch(true)
        } else {
            reader.reads(true)
        };
        match found(watch) {
            Found::Held(reason) => assert_eq!(reason, held(NAMES[0]), "{polls}"),
            other => panic!("{polls}: {other:?}"),
        }
        let kept = reader.held.len();
        left.store(true, Ordering::SeqCst);
        drop(reader);
        filler.join().expect("the writer ends");
        assert!(kept <= CHUNK, "{polls}: the reader kept {kept} bytes");
    }
}

/// Each row's pipe reports `POLLHUP` at every poll of its reader. In the first row a writer opens
/// the pipe behind the reader's count, writes two bytes and closes, so the next read returns five
/// bytes against a count of three. The control row reads the three bytes and the end.
#[test]
fn bytes_past_the_count_of_the_first_poll_show_a_writer_that_came_and_left() {
    for writes in [true, false] {
        let (pipe, mut writer) = io::pipe().expect("the tool's pipe is made");
        writer.write_all(b"abc").expect("the bytes are written");
        drop(writer);
        let pipe = read_end(pipe);
        hung_up(pipe.as_fd());
        let mut reader = reader(pipe, 0, 16, TRIES);
        assert_eq!(reader.counted(), Ok(()));
        if writes {
            let mut writer = reopened(&reader.pipe);
            writer.write_all(b"de").expect("the bytes are written");
            drop(writer);
            hung_up(reader.pipe.as_fd());
        }
        match (writes, found(reader.watch(true))) {
            (true, Found::Held(reason)) => assert_eq!(reason, held(NAMES[0])),
            (false, Found::End(bytes)) => assert_eq!(bytes, b"abc"),
            (_, other) => panic!("{writes}: {other:?}"),
        }
    }
}

/// The first watch reads one of the pipe's two packets. In the first row the case opens a write
/// end behind the first watch and holds it, so the second watch's poll reports a writer while one
/// counted packet remains unread. The control row keeps the write end closed and reads both
/// packets and the end.
#[test]
fn a_writer_that_opens_the_pipe_between_two_watches_is_found_at_the_next_poll() {
    for opens in [true, false] {
        let mut reader = reader(packets(2), 1, 16, 1);
        assert!(matches!(reader.watch(true), Watch::Busy), "{opens}");
        assert_eq!(reader.due, Some(1), "{opens}");
        let writer = opens.then(|| reopened(&reader.pipe));
        if opens {
            match found(reader.watch(true)) {
                Found::Held(reason) => assert_eq!(reason, held(NAMES[1])),
                other => panic!("{other:?}"),
            }
            assert_eq!(reader.held, b"p");
        } else {
            assert!(matches!(reader.watch(true), Watch::Busy));
            match found(reader.watch(true)) {
                Found::End(bytes) => assert_eq!(bytes, b"pp"),
                other => panic!("{other:?}"),
            }
        }
        drop(writer);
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
        let (pipe, writer) = io::pipe().expect("the tool's pipe is made");
        let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
        capture.drain = Duration::from_secs(1);
        capture.open[at] = Some(Arc::new(read_end(pipe)));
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

/// The first thread waits for the case's release and so is unfinished at the join's bound; the
/// second has returned.
#[test]
fn a_reader_unfinished_at_the_join_s_bound_is_named_and_a_finished_one_is_joined() {
    let (requester, _held) = io::pipe().expect("the requester's pipe is made");
    let (release, released) = std::sync::mpsc::channel::<()>();
    let waits = std::thread::spawn(move || {
        let _ = released.recv_timeout(PATIENCE);
    });
    let returned = std::thread::spawn(|| {});
    let begun = Instant::now();
    while !returned.is_finished() {
        assert!(begun.elapsed() < PATIENCE, "the second thread returns");
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
    capture.join = Duration::from_millis(50);
    capture.readers = [Some(waits), Some(returned)];
    let left = capture.joined();
    drop(release);
    let reason = "the reader of the tool's standard output did not end within 0 seconds";
    assert_eq!(left.as_deref(), Some(reason));
}
