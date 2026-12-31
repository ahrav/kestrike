//! The loop of [`put_all`] on pipes whose room the case sets.

use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd};

use super::{piece, put_all, second_open};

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
/// inside a character: the first write is a byte shorter, and the second holds that character whole.
#[test]
fn a_text_longer_than_one_write_is_parted_between_two_characters() {
    let (mut reader, writer) = io::pipe().expect("the pipe is made");
    // SAFETY: `fcntl` with `F_SETFL` takes the open descriptor of `writer` and an integer.
    let set = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_SETFL, libc::O_DIRECT) };
    assert_eq!(set, 0, "{}", io::Error::last_os_error());
    let second = second_open(writer.as_fd()).expect("the pipe opens a second time");
    let text = format!(".{}", "é".repeat(libc::PIPE_BUF / 2));
    let put = put_all(writer.as_fd(), Some(&second), text.as_bytes(), || Err(()));
    assert!(put.is_ok(), "the pipe has room for two packets");
    let mut packet = vec![0; 2 * libc::PIPE_BUF];
    let mut taken = || reader.read(&mut packet).expect("a packet is read");
    assert_eq!([taken(), taken()], [libc::PIPE_BUF - 1, 2]);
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
