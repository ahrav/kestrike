//! A second open of a caller's output pipe, and the loop with which `plant-runner`, `model-links`,
//! `pre-push-checks` and `suite-with-selection` write to a stream that another process may hold.
//!
//! A `poll` that reports room says nothing of the write behind it: another writer of the pipe can take
//! that room between the two, and on a descriptor that blocks the write then sleeps until the pipe's
//! reader takes data, with no check. The second open has a file description of its own, so its
//! `O_NONBLOCK` is its own and the caller's descriptor keeps its status flags.
//!
//! The flag ends the wait for room alone. An open and a write can still wait for the kernel's lock of
//! the pipe while another process holds it.

use std::fs::File;
use std::io::{self, Write};
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
use std::os::fd::{AsFd, BorrowedFd};
use std::time::Duration;

use crate::stream::{Unbuffered, writable};

/// The pause between two tries of a write that a full pipe refused. A `poll` that waits for room stands
/// between them too, but one that fails returns at once, and the tries would then follow each other with
/// no pause.
pub(crate) const REFUSED_PAUSE: Duration = Duration::from_millis(20);

/// Why [`put_all`] left the rest of a text unwritten.
pub(crate) enum Unwritten<E> {
    /// The caller's check ended the wait for room, or the text behind a write that took a part of its piece or
    /// that a signal ended.
    Stopped(E),
    /// A write failed.
    Failed(io::Error),
}

/// `put_all` writes `text` to `stream`: through `second`, a [`second_open`] of its pipe, or on `stream`
/// itself where there is none. One write takes at most `PIPE_BUF` bytes, which a pipe takes whole or not
/// at all, so a refused write is made again with the same bytes and each byte is written once. In UTF-8
/// text each write ends at a character's edge.
///
/// Through a second open `put_all` writes first and waits in [`writable`] behind a refusal alone. A `poll`
/// reports room only once a whole slot of the pipe is free, so a short text would wait there although the
/// pipe's last page has room for it. On `stream` itself a write can block, so there each write stands
/// behind the wait; where another writer takes the room between the two, the write waits until the pipe's
/// reader takes data, with no check.
///
/// `check` runs while `put_all` waits for room, behind a write that took a part of its piece and behind one
/// that a signal ended, and at no other time. A stream with room so takes the whole text whatever `check`
/// answers, but for such a write: a stop that stands behind it leaves the prefix that is written by then. A
/// write that takes a part, as one does at a file's size limit, can be
/// followed by one that fails: a stop that stands by then is the end, and not that failure. A write that is
/// refused behind a `poll` is made again behind a pause of
/// [`REFUSED_PAUSE`]. `check` runs behind each refusal and its pause, so a stop that arrives in the pause
/// ends the wait ahead of the next try.
///
/// # Errors
///
/// [`Unwritten::Stopped`] with the error of `check`, and [`Unwritten::Failed`] with a write's error other
/// than `EINTR` and `EAGAIN`. Either can leave a prefix of `text` written.
pub(crate) fn put_all<E>(
    stream: BorrowedFd<'_>,
    second: Option<&File>,
    text: &[u8],
    mut check: impl FnMut() -> Result<(), E>,
) -> Result<(), Unwritten<E>> {
    let through = second.map_or(stream, File::as_fd);
    let mut left = text;
    let mut waits = second.is_none();
    while !left.is_empty() {
        if waits {
            writable(through, &mut check).map_err(Unwritten::Stopped)?;
        }
        let piece = piece(left);
        match Unbuffered(through).write(piece) {
            Ok(0) => return Err(Unwritten::Failed(io::ErrorKind::WriteZero.into())),
            Ok(count) => {
                left = &left[count..];
                waits = second.is_none();
                if count < piece.len() {
                    check().map_err(Unwritten::Stopped)?;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                check().map_err(Unwritten::Stopped)?;
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if waits {
                    std::thread::sleep(REFUSED_PAUSE);
                }
                check().map_err(Unwritten::Stopped)?;
                waits = true;
            }
            Err(error) => return Err(Unwritten::Failed(error)),
        }
    }
    Ok(())
}

/// `put_at_once` writes `text` for a line that is worth no wait: through `second`, a [`second_open`] of the
/// pipe of `stream`, or on `stream` itself where there is none. A piece has [`put_all`]'s size. Through a second
/// open a full pipe refuses the piece at once; on `stream` itself one `poll` with no wait stands ahead of each.
/// Where the pipe refuses a piece, where the `poll` reports no room or fails, and behind a write that moves no
/// byte or fails, the rest of `text` is dropped. A write that takes a part, or that a signal ended, is followed
/// by the next try. On `stream` itself, behind a report of room that another writer took, a write waits until
/// the stream's reader takes data.
#[cfg(target_os = "linux")]
pub(crate) fn put_at_once(stream: BorrowedFd<'_>, second: Option<&File>, text: &[u8]) {
    let through = second.map_or(stream, File::as_fd);
    let mut left = text;
    while !left.is_empty() {
        let mut polled = libc::pollfd {
            fd: stream.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        // SAFETY: `polled` is one initialized `pollfd` that outlives the call, and the count is 1.
        if second.is_none() && unsafe { libc::poll(&raw mut polled, 1, 0) } != 1 {
            return;
        }
        match Unbuffered(through).write(piece(left)) {
            Ok(count @ 1..) => left = &left[count..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Ok(0) | Err(_) => return,
        }
    }
}

/// The start of `left` that one write takes: at most `PIPE_BUF` bytes, and up to three fewer to end at a
/// character's edge. Bytes that hold no edge there are no UTF-8 text and are cut at `PIPE_BUF`.
fn piece(left: &[u8]) -> &[u8] {
    let most = left.len().min(libc::PIPE_BUF);
    let edge = |&end: &usize| left.get(end).is_none_or(|byte| byte & 0xc0 != 0x80);
    let end = (most.saturating_sub(3)..=most).rev().find(edge);
    &left[..end.unwrap_or(most)]
}

/// `second_open` opens the pipe of `stream` a second time for writing, through [`open_pipe`], so that a
/// write that finds it full fails with `EAGAIN` at once. A tool whose text has to go out then polls the
/// pipe again, and one whose line is worth no wait drops what is left. A pipe takes a write of at most
/// `PIPE_BUF` bytes whole or not at all.
///
/// It returns `None` for a stream that is no pipe and for each refusal of [`open_pipe`], among them a
/// stream opened for reading alone, a thread whose descriptors have no entry under `/proc`, and an open
/// that the kernel refuses, as of a pipe that another user made. The tool then writes on the caller's
/// descriptor, and a write behind a `poll` can wait there until the stream takes it.
///
/// The pipe's type and identity are read through the descriptor's entry under `/proc`. On a procfs that
/// entry leads to the descriptor's own file; nothing here holds `/proc` to be one, and over another file
/// system the entry could name another pipe. A descriptor opened as a path alone reads as one opened for
/// reading under glibc's `O_ACCMODE` and is refused. The mask of musl holds `O_PATH`, so a build for musl
/// would take such a descriptor for one opened for writing.
///
/// [`open_pipe`]: super::command::open_pipe
#[cfg(target_os = "linux")]
pub(crate) fn second_open(stream: BorrowedFd<'_>) -> Option<File> {
    super::command::open_pipe(stream).ok().flatten()
}

/// A descriptor has an entry under `/proc` on Linux alone, so no second open is made.
#[cfg(not(target_os = "linux"))]
pub(crate) fn second_open(_stream: BorrowedFd<'_>) -> Option<File> {
    None
}

#[cfg(all(test, target_os = "linux"))]
#[path = "second_open_tests.rs"]
mod tests;
