//! The loop of [`put_all`] on pipes whose room the case sets.

use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::{Unwritten, piece, put_all, put_at_once, second_open};
use crate::process_support::{answering, continued, polls_refused, value};

/// A short text goes behind the last byte of a pipe that reports no room. The pipe has one page, which
/// holds one byte: its one slot is in use, so a `poll` reports no room, and the page takes the text all
/// the same. A loop that asks ahead of its first write ends here on the case's check, with nothing written.
#[test]
fn a_text_that_fits_the_last_page_of_a_pipe_without_a_free_slot_waits_for_nothing() {
    let (mut reader, mut writer) = io::pipe().expect("the pipe is made");
    // SAFETY: `fcntl` with `F_SETPIPE_SZ` takes the open descriptor of `writer` and an integer.
    let size = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_SETPIPE_SZ, 1) };
    assert!(size > 0, "{}", io::Error::last_os_error());
    writer.write_all(b".").expect("the pipe takes a byte");
    let mut polled = libc::pollfd {
        fd: writer.as_raw_fd(),
        events: libc::POLLOUT,
        revents: 0,
    };
    // SAFETY: `polled` is one initialized `pollfd` that outlives the call, and the count is 1.
    let ready = unsafe { libc::poll(&raw mut polled, 1, 0) };
    assert_eq!(ready, 0, "premise: the pipe reports no room");
    let second = second_open(writer.as_fd()).expect("the pipe opens a second time");
    let put = put_all(writer.as_fd(), Some(&second), b"a line\n", || Err(()));
    assert!(put.is_ok(), "the text waits for room");
    drop((writer, second));
    let mut held = Vec::new();
    reader.read_to_end(&mut held).expect("the pipe is read");
    assert_eq!(held, b".a line\n");
}

/// [`put_all`] parts a text between two of its characters. The pipe is in packet mode, in which a read takes
/// one write, and the text is one byte ahead of characters of two bytes, so `PIPE_BUF` bytes of it end
/// inside a character: the first write is a byte shorter, and the second holds that character whole. No third
/// one follows. The case takes the packets while the text waits for room and behind its end, and no read of it
/// waits: a pipe with one free slot takes the second packet once the
/// first is read, and a process that another case starts can hold a copy of the write end for a while.
#[test]
fn a_text_longer_than_one_write_is_parted_between_two_characters() {
    let (mut reader, writer) = io::pipe().expect("the pipe is made");
    for (end, flags) in [
        (writer.as_raw_fd(), libc::O_DIRECT),
        (reader.as_raw_fd(), libc::O_NONBLOCK),
    ] {
        // SAFETY: `fcntl` with `F_SETFL` takes the open descriptor of one end and an integer.
        let set = unsafe { libc::fcntl(end, libc::F_SETFL, flags) };
        assert_eq!(set, 0, "{}", io::Error::last_os_error());
    }
    let second = second_open(writer.as_fd()).expect("the pipe opens a second time");
    let text = format!(".{}", "é".repeat(libc::PIPE_BUF / 2));
    let mut packets = Vec::new();
    let mut taken = || {
        let mut packet = vec![0; 2 * libc::PIPE_BUF];
        while let Ok(count @ 1..) = reader.read(&mut packet) {
            packets.push(packet[..count].to_vec());
        }
    };
    let put = put_all(writer.as_fd(), Some(&second), text.as_bytes(), || {
        taken();
        Ok::<_, ()>(())
    });
    assert!(put.is_ok(), "the text is written");
    taken();
    let (first, second) = text.as_bytes().split_at(libc::PIPE_BUF - 1);
    let lengths: Vec<usize> = packets.iter().map(Vec::len).collect();
    assert!(packets == [first, second], "{lengths:?}");
}

/// A stop that is recorded in the pause behind a refused write ends the text ahead of the next try, which would
/// find room. The kernel refuses each `poll` of the text's thread, so the second try meets the full pipe too and
/// the pause stands behind it. The case takes the thread's sleep, records the stop there and reads a page. A
/// loop that asks its check ahead of the pause writes the text.
#[test]
fn a_stop_that_is_recorded_in_the_pause_ends_the_text_ahead_of_the_next_try() {
    let (mut reader, writer) = io::pipe().expect("the pipe is made");
    let mut second = second_open(writer.as_fd()).expect("the pipe opens a second time");
    let mut fill = 0;
    while let Ok(count) = second.write(&[b'x'; libc::PIPE_BUF]) {
        fill += count;
    }
    let stopped = Arc::new(AtomicBool::new(false));
    let (stop, mut paused) = (Arc::clone(&stopped), reader.try_clone().expect("a copy"));
    let put = std::thread::spawn(move || {
        let _pauses = answering(libc::SYS_clock_nanosleep, move |_| {
            stop.store(true, Ordering::Release);
            let mut page = vec![0; libc::PIPE_BUF];
            paused.read_exact(&mut page).expect("a page is read");
            value(0)
        });
        polls_refused().expect("premise: the kernel refuses each poll");
        let mut asked = 0;
        put_all(writer.as_fd(), Some(&second), b"a line\n", || {
            asked += 1;
            let stop = stopped.load(Ordering::Acquire);
            // A sleep that the case does not take would leave the text waiting for good.
            if stop || asked == 500 {
                Err(stop)
            } else {
                Ok(())
            }
        })
    });
    let put = put.join().expect("the text's thread returns");
    assert!(
        matches!(put, Err(Unwritten::Stopped(true))),
        "no stop is seen"
    );
    let mut held = Vec::new();
    reader.read_to_end(&mut held).expect("the pipe is read");
    assert!(held == vec![b'x'; fill - libc::PIPE_BUF], "{}", held.len());
}

/// A stop that stands behind a write which took a part of its piece, or which a signal ended, ends the text
/// ahead of the next write, through a second open and without one. The case answers each `write` of the text's
/// thread, the first with one byte or with
/// `EINTR` and a later one with the rest of the line: a loop that asks no check there writes the line whole.
#[test]
fn a_stop_behind_a_write_that_took_a_part_or_was_interrupted_ends_the_text_ahead_of_the_next_write()
{
    let interrupted = || libc::seccomp_notif_resp {
        error: -libc::EINTR,
        ..value(0)
    };
    for (short, twice) in [(true, true), (true, false), (false, true), (false, false)] {
        let (_reader, writer) = io::pipe().expect("the pipe is made");
        let second = second_open(writer.as_fd()).expect("the pipe opens a second time");
        let count = Arc::new(AtomicUsize::new(0));
        let writes = Arc::clone(&count);
        let put = std::thread::spawn(move || {
            let _writes = answering(libc::SYS_write, move |index| {
                writes.fetch_add(1, Ordering::Relaxed);
                match (index, short) {
                    (0, true) => value(1),
                    (0, false) => interrupted(),
                    (_, true) => value(6),
                    (_, false) => value(7),
                }
            });
            let second = twice.then_some(&second);
            put_all(writer.as_fd(), second, b"a line\n", || Err(()))
        });
        let put = put.join().expect("the text's thread returns");
        let stopped = matches!(put, Err(Unwritten::Stopped(())));
        let seen = (stopped, count.load(Ordering::Relaxed));
        assert_eq!(seen, (true, 1), "short {short}, second open {twice}");
    }
}

/// A line that is worth no wait is written whole though a signal ends its first write, through a second open and
/// without one. The case answers the first `write` of the line's thread with `EINTR` and lets the kernel run each
/// later one. A writer that drops the line at an interrupted write leaves the pipe empty.
#[test]
fn a_line_worth_no_wait_is_written_behind_an_interrupted_write() {
    for twice in [true, false] {
        let (mut reader, writer) = io::pipe().expect("the pipe is made");
        std::thread::spawn(move || {
            let second = second_open(writer.as_fd()).expect("the pipe opens a second time");
            let _writes = answering(libc::SYS_write, |index| match index {
                0 => libc::seccomp_notif_resp {
                    error: -libc::EINTR,
                    ..value(0)
                },
                _ => continued(),
            });
            put_at_once(writer.as_fd(), twice.then_some(&second), b"a line\n");
        })
        .join()
        .expect("the line's thread returns");
        let mut held = Vec::new();
        reader.read_to_end(&mut held).expect("the pipe is read");
        assert_eq!(held, b"a line\n", "second open {twice}");
    }
}

/// One write takes `PIPE_BUF` bytes, one to three fewer where the cut would part a character, and
/// `PIPE_BUF` of bytes that hold no character's edge there.
#[test]
fn one_write_ends_at_the_last_character_s_edge_within_its_bound() {
    let bound = libc::PIPE_BUF;
    for (ahead, character, taken) in [
        (0, "é", bound),
        (1, "é", bound - 1),
        (0, "\u{1f980}", bound),
        (1, "\u{1f980}", bound - 3),
        (2, "\u{1f980}", bound - 2),
        (3, "\u{1f980}", bound - 1),
    ] {
        let text = format!("{}{}", ".".repeat(ahead), character.repeat(bound));
        assert_eq!(piece(text.as_bytes()).len(), taken, "{ahead} {character}");
    }
    assert_eq!(piece(&vec![0x80; bound + 1]).len(), bound);
    assert_eq!(piece("é".as_bytes()), "é".as_bytes());
}
