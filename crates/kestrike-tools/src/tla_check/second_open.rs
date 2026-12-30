//! A second open of a caller's output pipe, for a tool that waits in `poll` with a check between two
//! polls.
//!
//! A `poll` that reports room says nothing of the write behind it: another writer of the pipe can take
//! that room between the two, and on a descriptor that blocks the write then sleeps until the pipe's
//! reader takes data, with no check. The second open has a file description of its own, so its
//! `O_NONBLOCK` is its own and the caller's descriptor keeps its status flags.

use std::fs::File;
use std::os::fd::BorrowedFd;

/// `second_open` opens the pipe of `stream` a second time for writing, through [`open_pipe`], so that a
/// write that finds it full fails with `EAGAIN` and the tool polls it again. A pipe takes a write of at
/// most `PIPE_BUF` bytes whole or not at all.
///
/// It returns `None` where no second open is made: for a stream that is no pipe, for one opened for
/// reading alone, where the thread's descriptors have no entry under `/proc`, and where the open is
/// refused, as of a pipe that another user made. The tool then writes on the caller's descriptor, and a
/// write behind a `poll` can wait there until the stream takes it.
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
