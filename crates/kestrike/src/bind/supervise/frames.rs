//! The status pipe between an owner and its supervisor: each status the owner's relay takes from its link's
//! cell travels as one status message of the link codec (`host::link`), one frame a write, from the child's
//! end to the parent's, and a status that a later one replaced in that cell ahead of the relay's take is not
//! written. The supervisor's side is [`pipe`] and [`next`]; the child's is [`sink`], [`write`], [`relay`]
//! and [`finish`].
//!
//! Invariants owned by this module:
//!
//! - ONE-FRAME-A-WRITE: the pipe is in packet mode and neither end waits. A frame is one `write` of the
//!   codec's status length, which the pipe takes whole or refuses, and one `read` returns one frame, whatever
//!   the frames around it hold: a frame that is cut short or too long is one refused frame, and the next read
//!   starts at the next frame.
//! - LINK-CODEC-ONLY: a frame is read by the link's decoder, which refuses a link version it does not read
//!   before it reads a field, a length that is not the status's and a byte outside its encoding. This module
//!   adds the refusal of a message that is no status, and no layout of its own.
//! - WRITE-END-BY-NUMBER: the supervisor leaves the pipe's write end open across its child's exec under the
//!   number it has in the supervisor, names that number on the child's command line and closes its own copy
//!   behind the spawn. The child takes a descriptor of its own on that end ([`sink`]) once the number reads as
//!   the write end of a pipe that neither waits nor splits a write, and marks the number close-on-exec, so
//!   the pipe ends with the child.
//! - LAST-FRAMES-BEHIND-THE-RELAY: the relay ends when its publisher drops the sender it holds, and takes
//!   nothing behind that. Each status the cell holds then, and a final status the publisher kept out of the
//!   cell, are written behind the relay's join ([`finish`]), so a run's last status rests on no ordering
//!   between the publisher's thread and the relay's.
//!
//! Packet mode needs Linux 3.4 or later (`pipe2` with `O_DIRECT`).

use std::convert::Infallible;
use std::fs::File;
use std::io::{self, PipeReader, Read, Write};
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::FileTypeExt;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::host::duties::STATUS_US;
use crate::host::gone::Named;
use crate::host::link::{self, LinkError, Message, STATUS_LEN, STATUS_MOST, Status, StatusCell};

/// How often the relay looks at the cell it reads.
const RELAY: Duration = Duration::from_millis(10);
/// The flags of a status pipe's two ends beside their direction: neither end waits, and a write is a packet.
const PACKETS: libc::c_int = libc::O_DIRECT | libc::O_NONBLOCK;

// A pipe takes a write of at most `PIPE_BUF` bytes whole or not at all.
const _: () = assert!(STATUS_LEN <= STATUS_MOST && STATUS_MOST <= libc::PIPE_BUF);

/// The two ends of a new status pipe: the supervisor's read end and the end its child writes to. Both are
/// close-on-exec (ONE-FRAME-A-WRITE).
///
/// # Errors
///
/// The `pipe2` error, `EINVAL` on a kernel without packet mode among them.
pub fn pipe() -> io::Result<(PipeReader, OwnedFd)> {
    let mut ends: [libc::c_int; 2] = [-1; 2];
    // SAFETY: `ends` is storage for the two descriptor numbers `pipe2` writes, and it outlives the call.
    if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC | PACKETS) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `pipe2` returned 0, so the two numbers are new descriptors of this process that no other value
    // owns: the read end and the write end of the new pipe.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
    Ok((PipeReader::from(read), write))
}

/// A descriptor of the calling process on the write end of the status pipe that its starter left open for
/// it as descriptor `number` (WRITE-END-BY-NUMBER).
///
/// # Errors
///
/// `InvalidInput` for a number of a standard stream and for a descriptor that is no write end of a pipe in
/// packet mode that does not wait; the error of a refused call otherwise, `EBADF` for a number that names
/// no open descriptor among them.
pub fn sink(number: RawFd) -> io::Result<File> {
    let refused = |what: &str| io::Error::new(io::ErrorKind::InvalidInput, what.to_owned());
    if number <= libc::STDERR_FILENO {
        return Err(refused(
            "a status descriptor stands above the standard streams",
        ));
    }
    // SAFETY: `fcntl` with `F_DUPFD_CLOEXEC` takes its arguments by value and reads no memory of the caller:
    // it answers with a new descriptor of the calling process, or with -1.
    let own = unsafe { libc::fcntl(number, libc::F_DUPFD_CLOEXEC, number) };
    if own < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `own` is the descriptor the call above made, which no other value owns.
    let pipe = File::from(unsafe { OwnedFd::from_raw_fd(own) });
    // SAFETY: `fcntl` with `F_GETFL` takes its arguments by value and reads the descriptor's status flags.
    let flags = unsafe { libc::fcntl(own, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    let writes = flags & libc::O_ACCMODE == libc::O_WRONLY;
    if !pipe.metadata()?.file_type().is_fifo() || !writes || flags & PACKETS != PACKETS {
        return Err(refused(
            "the status descriptor is no write end of a pipe in packet mode that does not wait",
        ));
    }
    // SAFETY: `fcntl` with `F_SETFD` takes its arguments by value and sets one flag of the calling process's
    // own descriptor `number`, which the checks above read as the starter's write end.
    if unsafe { libc::fcntl(number, libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(pipe)
}

/// The status `frame` holds (LINK-CODEC-ONLY).
///
/// # Errors
///
/// The link decoder's refusal: `Version` for a frame of a link version the decoder does not read, `Length`
/// for a frame that is shorter or longer than a status, `Field` or `Entry` for a byte outside its encoding;
/// and `Kind` for a message that is no status.
pub fn decode(frame: &[u8]) -> Result<Box<Status>, LinkError> {
    #[cfg(test)]
    let planted = tests::versioned(frame);
    #[cfg(test)]
    let frame = planted.as_deref().unwrap_or(frame);
    match link::decode(frame)? {
        Message::Status(status) => Ok(status),
        Message::Inbound(_) => Err(LinkError::Kind),
    }
}

/// Writes `status` to `pipe` as one frame, in one `write` (ONE-FRAME-A-WRITE).
///
/// # Errors
///
/// `InvalidInput` for a status the link's encoder refuses; the error of the write, `WouldBlock` for a pipe
/// with no room for the frame among them; and `WriteZero` for a write that took a part of the frame, which
/// a pipe in packet mode does not do.
pub fn write(status: &Status, pipe: &mut impl Write) -> io::Result<()> {
    let mut frame = [0; STATUS_LEN];
    link::encode_status(status, &mut frame)
        .map_err(|refused| io::Error::new(io::ErrorKind::InvalidInput, format!("{refused:?}")))?;
    match pipe.write(&frame)? {
        STATUS_LEN => Ok(()),
        _ => Err(io::ErrorKind::WriteZero.into()),
    }
}

/// Takes each status `cell` holds and writes it to `pipe` as a frame, every [`RELAY`], until the sender of
/// `ended` is dropped: the publisher of the cell holds that sender for as long as it publishes, so it ends
/// the relay by its own end, an unwind among them. A frame the pipe refuses is dropped (ONE-FRAME-A-WRITE).
/// What the cell holds at the relay's return is its caller's to write ([`finish`]).
pub fn relay(cell: &StatusCell, pipe: &mut impl Write, ended: Receiver<Infallible>) {
    while ended.recv_timeout(RELAY) == Err(RecvTimeoutError::Timeout) {
        if let Some(status) = cell.take() {
            let _ = write(&status, pipe);
        }
    }
}

/// Writes the last frames of a publisher that has ended and whose relay has returned: each status `cell`
/// still holds, in the order of its takes, and behind them `unpublished`, the final status the publisher
/// kept out of the cell. The cell holds a final status that follows its incarnation's statuses beside a
/// status of the incarnation (`StatusCell` of `host::link`), that of a bring-up held on a load that ended
/// `collided` or `metadata-failed` among them, so two takes leave it empty. A frame the pipe refuses is
/// dropped.
pub fn finish(cell: &StatusCell, pipe: &mut impl Write, unpublished: Option<&Status>) {
    let left = [cell.take(), cell.take()];
    for status in left.iter().flatten().chain(unpublished) {
        let _ = write(status, pipe);
    }
}

const AGAIN: Duration = Duration::from_micros(STATUS_US);
const FIRST: Duration = Duration::from_micros(2 * STATUS_US);
pub const OFFERS: u32 = 200;

pub struct Relayed<'r> {
    pub cell: &'r StatusCell,
    pub named: Named,
}

struct Told {
    last: Option<Status>,
    next: Instant,
}

fn each_taken(relayed: &Relayed<'_>, told: &mut Told, pipe: &mut impl Write) {
    for status in [relayed.cell.take(), relayed.cell.take()]
        .into_iter()
        .flatten()
    {
        let _ = write(&status, pipe);
        *told = Told {
            last: Some(status),
            next: Instant::now() + FIRST,
        };
    }
}

pub fn relay_each(owners: &[Relayed<'_>], pipe: &mut impl Write, ended: Receiver<Infallible>) {
    let next = Instant::now() + FIRST;
    let mut told: Vec<Told> = owners.iter().map(|_| Told { last: None, next }).collect();
    while ended.recv_timeout(RELAY) == Err(RecvTimeoutError::Timeout) {
        for (relayed, told) in owners.iter().zip(&mut told) {
            each_taken(relayed, told, pipe);
            let now = Instant::now();
            if now < told.next {
                continue;
            }
            let gone = relayed.cell.gone();
            if let Some(status) =
                gone.and_then(|gone| gone.status(told.last.as_ref(), relayed.named))
            {
                let _ = write(&status, pipe);
                told.next = now + AGAIN;
            }
        }
    }
}

/// After [`relay_each`] returns, `finish_each` offers each cell's remaining frames to the pipe.
pub fn finish_each(owners: &[Relayed<'_>], pipe: &mut impl Write) -> Vec<(usize, io::Error)> {
    let mut offers = OFFERS;
    let mut refused = Vec::new();
    for (owner, relayed) in owners.iter().enumerate() {
        let left = [relayed.cell.take(), relayed.cell.take()];
        let written = left.iter().flatten().try_for_each(|status| {
            loop {
                match write(status, pipe) {
                    Err(full) if full.kind() == io::ErrorKind::WouldBlock && offers > 0 => {
                        offers -= 1;
                        std::thread::sleep(RELAY);
                    }
                    written => return written,
                }
            }
        });
        if let Err(error) = written {
            refused.push((owner, error));
        }
    }
    refused
}

/// What one read of a status pipe's read end found.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    /// One frame: the status it holds, or the refusal of [`decode`].
    Frame(Result<Box<Status>, LinkError>),
    /// The pipe holds no frame now.
    Empty,
    /// Every write end is closed and no frame is left, or the read failed.
    Closed,
}

/// Reads the next frame of `pipe` without a wait (ONE-FRAME-A-WRITE). The read asks for one byte more than a
/// status, so a frame that is too long reads as too long, and the pipe drops what the read did not take of
/// it.
pub fn next(pipe: &mut PipeReader) -> Next {
    let mut frame = [0; STATUS_MOST + 1];
    loop {
        return match pipe.read(&mut frame) {
            Ok(0) => Next::Closed,
            Ok(count) => Next::Frame(decode(&frame[..count])),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Next::Empty,
            Err(_) => Next::Closed,
        };
    }
}

#[cfg(test)]
#[path = "frames_tests.rs"]
mod tests;
