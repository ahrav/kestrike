//! One child of the supervisor's shell: its launch, the hook that runs in the forked child ahead of its
//! exec, and what the shell holds of the child until it has read its end.
//!
//! Invariants owned by this module:
//!
//! - DESCRIPTOR-OR-NO-CHILD: a launch ends in one of three ways, which its caller tells apart
//!   ([`Launch`]). It started a child and holds the process descriptor that
//!   `kept_threads::descriptor::of_child` opened for it, behind that function's wait and parent check; it
//!   made no child; or it made a child and holds no descriptor of it. Only the first is a child the shell
//!   supervises: every wait and every signal of the shell goes through that descriptor.
//! - ORPHAN-ENDS: the hook asks the kernel to send the child `SIGTERM` when the thread that started it
//!   ends, and ends the child with `_exit` where it reads another parent than the process that started it,
//!   so a child whose supervisor died ahead of the request executes nothing. The request is tied to the
//!   starting thread, which is why a supervisor starts its children from the thread it runs on to its end.
//!   `SIGTERM` is a lab owner's stop request: an owner that outlives its supervisor takes its teardown.
//! - OUTPUT-NEVER-BLOCKS-THE-SHELL: the read end of the child's standard output is set nonblocking ahead of
//!   the spawn, so a failure of that call makes no child, and no read of the shell waits for the child. The
//!   status pipe is made nonblocking at both ends (`frames`).
//! - STATUS-END-TO-THE-CHILD: a launch makes the child's status pipe, gives the caller the number of its
//!   write end for the child's command line, and has the hook leave that one number open across the exec.
//!   The shell's own copy of the write end closes behind the spawn, made or failed, so the read end reads
//!   closed once the child and every process it gave the end to have ended.

use std::ffi::OsString;
use std::io::{self, PipeReader, Read};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use super::super::tool::nonblocking;
use super::frames::{self, Next};
use crate::failover::report::Ended;
use crate::host::link::{Incarnation, LinkError, Status};

/// The status a forked child that reads another parent than its starter ends with, ahead of its exec.
const ORPHANED: libc::c_int = 127;

/// The longest line of a child's standard output the shell takes, in bytes, without its line feed: the bound
/// of the handoff in front of an owner's standard output.
pub(super) const LINE_BYTES: usize = 4096;

/// A child the shell started and supervises.
#[derive(Debug)]
pub(super) struct Child {
    /// The incarnation the core's start carried.
    pub(super) incarnation: Incarnation,
    /// The exit label the core's start carried, which an exit code that names none of its own keeps.
    pub(super) carried: Option<Ended>,
    /// The process ID the spawn returned, for the record's `start` line alone.
    pub(super) pid: u32,
    /// The process descriptor every wait and signal of the shell goes through.
    pub(super) descriptor: OwnedFd,
    /// The read end of the child's standard output, until its end of file or a failed read.
    pub(super) out: Option<PipeReader>,
    /// The read end of the child's status pipe, until it reads closed.
    statuses: Option<PipeReader>,
    /// The words of the child's command line, behind the program's name.
    pub(super) words: Vec<OsString>,
    /// The newest status the shell took from the child, which names the child's incarnation.
    pub(super) newest: Option<Box<Status>>,
    /// The part of a line of standard output read so far.
    line: Lines,
}

/// How a launch ended (DESCRIPTOR-OR-NO-CHILD).
#[derive(Debug)]
pub(super) enum Launch {
    Started(Child),
    /// No child was made: the pipe, its flag or the spawn failed.
    None(io::Error),
    /// A child was made and the shell holds no descriptor of it.
    Partial {
        pid: u32,
        error: io::Error,
    },
}

/// Starts `program` as the child of `incarnation`, whose start carried `carried`, with the words that
/// `words` gives for the number of the status pipe's write end (DESCRIPTOR-OR-NO-CHILD, ORPHAN-ENDS,
/// OUTPUT-NEVER-BLOCKS-THE-SHELL, STATUS-END-TO-THE-CHILD). The child's standard input is the null device
/// and its standard error the caller's own.
pub(super) fn launch(
    program: &Path,
    words: &dyn Fn(RawFd) -> Vec<OsString>,
    incarnation: Incarnation,
    carried: Option<Ended>,
) -> Launch {
    let piped = io::pipe().and_then(|(out, theirs)| {
        nonblocking(out.as_raw_fd())?;
        Ok((out, theirs, frames::pipe()?))
    });
    let (out, theirs, (statuses, status)) = match piped {
        Ok(piped) => piped,
        Err(error) => return Launch::None(error),
    };
    let number = status.as_raw_fd();
    let words = words(number);
    let mut command = Command::new(program);
    command.args(&words).stdin(Stdio::null()).stdout(theirs);
    let starter = std::process::id();
    // SAFETY: the hook runs in the forked child ahead of its exec and makes four calls, `prctl`, `getppid`,
    // `_exit` and `fcntl`, each of which is async-signal-safe, takes its arguments by value and touches no
    // memory of the parent's image. It allocates nothing and takes no lock.
    unsafe { command.pre_exec(move || orphan_ends(starter).and_then(|()| kept_open(number))) };
    let spawned = command.spawn();
    drop(status);
    let pid = match spawned {
        Ok(child) => child.id(),
        Err(error) => return Launch::None(error),
    };
    match kept_threads::descriptor::of_child(pid) {
        Ok(descriptor) => Launch::Started(Child {
            incarnation,
            carried,
            pid,
            descriptor,
            out: Some(out),
            statuses: Some(statuses),
            words,
            newest: None,
            line: Lines::default(),
        }),
        Err(error) => Launch::Partial { pid, error },
    }
}

/// Leaves the descriptor `number` open across the exec of the forked child that calls it
/// (STATUS-END-TO-THE-CHILD).
///
/// # Errors
///
/// The `fcntl` error, which the spawn reports as its own.
fn kept_open(number: RawFd) -> io::Result<()> {
    // SAFETY: `fcntl` with `F_SETFD` takes its arguments by value and clears the close-on-exec flag of the
    // calling process's own descriptor.
    match unsafe { libc::fcntl(number, libc::F_SETFD, 0) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// The hook of a forked child ahead of its exec (ORPHAN-ENDS): asks for `SIGTERM` at the end of the thread
/// that started the child, then ends the child where its parent is no longer `starter`.
///
/// # Errors
///
/// The `prctl` error, which the spawn reports as its own.
fn orphan_ends(starter: u32) -> io::Result<()> {
    let none: libc::c_ulong = 0;
    // SAFETY: this `prctl` option takes integer arguments and changes the calling process's own state.
    let asked = unsafe {
        libc::prctl(
            libc::PR_SET_PDEATHSIG,
            libc::SIGTERM as libc::c_ulong,
            none,
            none,
            none,
        )
    };
    if asked != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `getppid` takes no argument and returns the caller's parent as the kernel reads it.
    if unsafe { libc::getppid() }.cast_unsigned() != starter {
        // SAFETY: the calling process is a forked child whose starter has ended. `_exit` ends it in the
        // kernel, with none of the parent image's destructors or exit handlers run.
        unsafe { libc::_exit(ORPHANED) }
    }
    Ok(())
}

impl Child {
    /// Reads what the child's standard output holds, without a wait, and passes each whole line to `each`,
    /// without its line feed. An end of file or a failed read closes the stream; a read that would block
    /// leaves it open. `reads` bounds the reads of one call, so a writer that never stops cannot hold the
    /// shell here.
    pub(super) fn lines(&mut self, reads: usize, mut each: impl FnMut(&[u8])) {
        let mut chunk = [0; LINE_BYTES];
        for _ in 0..reads {
            let Some(out) = self.out.as_mut() else {
                return;
            };
            match out.read(&mut chunk) {
                Ok(0) => self.out = None,
                Ok(count) => self.line.take(&chunk[..count], &mut each),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return,
                Err(_) => self.out = None,
            }
        }
    }

    /// The read end of the status pipe, while it is open, for the shell's `poll`.
    pub(super) fn statuses(&self) -> Option<RawFd> {
        self.statuses.as_ref().map(AsRawFd::as_raw_fd)
    }

    /// Reads the next frame of the child's status pipe, without a wait: the status it holds or the refusal
    /// of the frame, and `None` where the pipe holds no frame now. A pipe that reads closed is dropped.
    pub(super) fn frame(&mut self) -> Option<Result<Box<Status>, LinkError>> {
        match frames::next(self.statuses.as_mut()?) {
            Next::Frame(frame) => Some(frame),
            Next::Empty => None,
            Next::Closed => {
                self.statuses = None;
                None
            }
        }
    }
}

/// The lines of a byte stream. A line longer than [`LINE_BYTES`] is cut there: the bytes past the bound,
/// up to its line feed, are dropped. The part behind the stream's last line feed is no line.
#[derive(Debug, Default)]
struct Lines {
    held: Vec<u8>,
}

impl Lines {
    fn take(&mut self, bytes: &[u8], each: &mut impl FnMut(&[u8])) {
        for byte in bytes {
            match byte {
                b'\n' => {
                    each(&self.held);
                    self.held.clear();
                }
                byte if self.held.len() < LINE_BYTES => self.held.push(*byte),
                _ => {}
            }
        }
    }
}
