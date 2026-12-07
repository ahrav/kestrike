//! A pipe's write end can stay open in a child that another test's thread forks until that child's
//! `exec`, so a case that closes a write end waits for `POLLHUP` on the read end before it judges.

use std::cell::Cell;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

use super::{Bounds, CHUNK, Capture, Cut, NAMES, TRIES, concluded, nonblocking, polled};
use crate::json::Integer;
use crate::process::{Interrupt, Leader};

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
        assert!(
            begun.elapsed() < Duration::from_secs(30),
            "the pipe hangs up"
        );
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

/// The capture's pipes are at their end, so the second read alone decides each row.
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
        for held in [true, false] {
            let (requester, _held) = io::pipe().expect("the requester's pipe is made");
            let (reader, mut writer) = io::pipe().expect("the tool's pipe is made");
            writer.write_all(b"x").expect("the byte is written");
            let writer = held.then_some(writer);
            let reader = read_end(reader);
            if !held {
                hung_up(reader.as_fd());
            }
            let mut capture =
                Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
            capture.pipes[at] = Some(reader);
            let interrupt = Interrupt::new();
            let decided = concluded(
                Ok(Leader::Exited),
                never,
                &mut capture,
                &interrupt,
                bounds(2, 16),
            );
            if held {
                let reason =
                    format!("the tool exited and a process it started holds its {name} open");
                assert_eq!(decided, Some(Err(reason)));
            } else {
                assert_eq!(decided, Some(Ok(())), "{name}");
                let mut streams = [Vec::new(), Vec::new()];
                streams[at] = b"x".to_vec();
                let (stdout, stderr) = capture.streams();
                assert_eq!([stdout, stderr], streams, "{name}");
            }
            drop(writer);
        }
    }
}

/// The pipe holds more packets than one watch reads, so a drain that stops behind one watch leaves
/// packets unread.
#[test]
fn a_pipe_whose_writers_are_gone_is_read_to_its_end_past_one_watch() {
    let (tries, count) = (1, 2);
    let (requester, _held) = io::pipe().expect("the requester's pipe is made");
    let mut capture = Capture::reserved(64, requester.as_fd()).expect("the capture reserves");
    capture.tries = tries;
    capture.pipes[0] = Some(packets(count));
    assert!(!capture.watch(), "one watch ends with no cut");
    assert_eq!(capture.read[0].len(), tries);
    assert!(capture.pipes[0].is_some(), "one watch leaves packets");
    let mut capture = Capture::reserved(64, requester.as_fd()).expect("the capture reserves");
    capture.tries = tries;
    capture.pipes[0] = Some(packets(count));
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
        capture.pipes[0].is_none(),
        "the drain reached the pipe's end"
    );
    assert_eq!(capture.streams().0, vec![b'p'; count]);
}

/// The requester holds a byte from the start, so a watch that polled it ahead of the reads would
/// read nothing.
#[test]
fn one_watch_reads_a_pipe_at_most_its_tries_and_then_polls_the_requester() {
    let (requester, mut sender) = io::pipe().expect("the requester's pipe is made");
    sender.write_all(b"x").expect("the byte is sent");
    let mut capture = Capture::reserved(1 << 30, requester.as_fd()).expect("the capture reserves");
    capture.pipes[0] = Some(File::open("/dev/zero").expect("the null source opens"));
    assert!(capture.watch());
    assert_eq!(capture.read[0].len(), TRIES * CHUNK);
    assert!(
        matches!(capture.cut, Some(Cut::Requester)),
        "{:?}",
        capture.cut
    );
}

#[test]
fn a_watch_that_reads_both_ends_leaves_the_requester_s_close_to_the_next_watch() {
    let (requester, sender) = io::pipe().expect("the requester's pipe is made");
    let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
    for pipe in &mut capture.pipes {
        let (reader, writer) = io::pipe().expect("the tool's pipe is made");
        drop(writer);
        let reader = read_end(reader);
        hung_up(reader.as_fd());
        *pipe = Some(reader);
    }
    assert!(!capture.watch(), "the requester is idle");
    assert!(
        capture.pipes.iter().all(Option::is_none),
        "both ends are read"
    );
    drop(sender);
    hung_up(requester.as_fd());
    assert!(capture.watch());
    assert!(
        matches!(capture.cut, Some(Cut::Requester)),
        "{:?}",
        capture.cut
    );
}

/// The pipe's writer stays open and idle, so only the cutoff, the signal or the window ends a turn.
#[test]
fn a_turn_ends_at_the_cutoff_or_a_signal_and_otherwise_at_its_window() {
    let (requester, _held) = io::pipe().expect("the requester's pipe is made");
    let (reader, _writer) = io::pipe().expect("the tool's pipe is made");
    let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
    capture.pipes[0] = Some(read_end(reader));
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
}

fn queued(writer: &io::PipeWriter) -> libc::c_int {
    let mut count: libc::c_int = 0;
    // SAFETY: `writer` is an open pipe end, and `FIONREAD` writes one `c_int` into `count`.
    let asked = unsafe { libc::ioctl(writer.as_raw_fd(), libc::FIONREAD, &raw mut count) };
    assert_eq!(asked, 0, "{}", io::Error::last_os_error());
    count
}

/// The writer sends each byte once the pipe is empty, so a turn that returned behind its first
/// watch would leave bytes unsent and the pipe open. The window outlasts the case.
#[test]
fn a_turn_reads_bytes_as_they_arrive_until_the_pipe_s_end() {
    let (requester, _held) = io::pipe().expect("the requester's pipe is made");
    let (reader, mut writer) = io::pipe().expect("the tool's pipe is made");
    let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
    capture.window = Duration::from_secs(120);
    capture.pipes[0] = Some(read_end(reader));
    let sender = std::thread::spawn(move || {
        for byte in *b"abc" {
            writer.write_all(&[byte]).expect("the byte is written");
            let begun = Instant::now();
            while queued(&writer) > 0 {
                assert!(
                    begun.elapsed() < Duration::from_secs(30),
                    "the byte is read"
                );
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
    assert!(capture.pipes[0].is_none(), "the turn read the pipe's end");
    assert_eq!(capture.read[0], b"abc");
}

/// Each row's pipe is empty with its write end open, the state a writer that reopened the pipe
/// behind the poll leaves. A thread holds the write end and closes it once the drain returned or 5
/// seconds passed, so a drain that reads on while the pipe is open returns at that close.
#[test]
fn a_read_that_blocks_on_an_open_pipe_behind_the_exit_is_the_held_stream_end() {
    for (at, name) in NAMES.into_iter().enumerate() {
        let (requester, _held) = io::pipe().expect("the requester's pipe is made");
        let (reader, writer) = io::pipe().expect("the tool's pipe is made");
        let (returned, closes) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let _ = closes.recv_timeout(Duration::from_secs(5));
            drop(writer);
        });
        let mut capture = Capture::reserved(16, requester.as_fd()).expect("the capture reserves");
        capture.pipes[at] = Some(read_end(reader));
        let decided = capture.emptied(&Interrupt::new());
        let _ = returned.send(());
        holder.join().expect("the holder ends");
        let reason = format!("the tool exited and a process it started holds its {name} open");
        assert_eq!(decided, Err(reason), "{name}");
    }
}

/// Both pipes reached their end during the wait, so the drain's watch polls the requester alone
/// and sees its end.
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
