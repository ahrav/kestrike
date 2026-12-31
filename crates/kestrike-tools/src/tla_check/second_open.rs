//! A second open of a caller's output pipe, for a tool that waits in `poll` with a check between two
//! polls.
//!
//! A `poll` that reports room says nothing of the write behind it: another writer of the pipe can take
//! that room between the two, and on a descriptor that blocks the write then sleeps until the pipe's
//! reader takes data, with no check. The second open has a file description of its own, so its
//! `O_NONBLOCK` is its own and the caller's descriptor keeps its status flags.
//!
//! The flag ends the wait for room alone. An open and a write can still wait for the kernel's lock of
//! the pipe while another process holds it.

use std::fs::File;
use std::os::fd::BorrowedFd;
use std::time::Duration;

/// The pause between two tries of a write that a full pipe refused. A `poll` that waits for room stands
/// between them too, but one that fails returns at once, and the tries would then follow each other with
/// no pause.
pub(crate) const REFUSED_PAUSE: Duration = Duration::from_millis(20);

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
