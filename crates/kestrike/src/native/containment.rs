//! The first `contain` call sends the request; every call returns only after
//! the controller acknowledges it. A lost channel parks each calling thread
//! for the life of the process, with no notice printed.
//!
//! NO TERMINAL SIGNAL ENDS A CONTAINMENT: from a change this module asked for
//! and the host made, on the road that holds a thread here, that signal does
//! not end the process, until the program changes its action. Each call of
//! `contain` asks, as its first statement, ahead of the channel's lock and of
//! the exchange, whose wait on the controller has no bound, for SIGINT,
//! SIGHUP and SIGQUIT to be ignored for the process. It reads no answer to
//! the three changes: one that the host turns down leaves that signal's
//! action as it stood, and the call goes on. The rule starts at a change and
//! not at a containment's notice: a hosted runtime tells its callers ahead of
//! this call and sets the three itself ahead of that telling, and a program
//! that asks this supervisor with no such runtime has this call's changes
//! alone. The rule says nothing of a containment that asks no
//! supervisor. The library sets none of the three back: each change that
//! the host made stands until the program changes that signal's action,
//! behind an acknowledgement, where the release goes on and the process
//! holds what its start acquired less what the release gave back, and
//! behind a lost channel, where the thread parks.
//!
//! The channel carries frames of at most [`FRAME`] bytes, each ended by one
//! `\n`; an acknowledgement matches when the bytes before it are exactly
//! `contained <id>`. An endpoint id is a nonempty single line short enough
//! for both frames, so a request is always one line and an acknowledgement
//! can always match.
//! A frame that reaches the limit without a line break, or an unterminated
//! frame at the end of the stream, ends the exchange: the supervisor reads
//! nothing more and keeps the caller parked instead of buffering an
//! unbounded line. The process stays alive with its memory held, which is
//! the posture a lost channel also takes.
//!
//! NOTHING IS ALLOCATED IN A CONTAINMENT: from the first statement of
//! `contain` to its return the supervisor asks the allocator for nothing. It
//! asks for the three signals to be ignored, which takes the lock of the
//! signals' latch and makes three `signal` calls, and on the lost road it
//! parks, which allocates nothing on a thread that the standard library
//! spawned. The caller asked to contain a device that is not shown stopped,
//! so a refused allocation there would end the process whose held memory is
//! the containment. The expected acknowledgement and the frame's storage are
//! made with the supervisor, ahead of every call. What the channel's two ends
//! ask of the allocator is theirs: a hosted client's are a file and a
//! buffered reader over one, whose buffer is made with the reader.

use std::io::{BufRead, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;

use super::watchdog::Supervisor;

/// The longest frame, in bytes including its line break, the supervisor
/// writes or reads.
pub const FRAME: usize = 4096;

const REQUEST: &str = "contain ";
const ACKNOWLEDGEMENT: &str = "contained ";

/// Reads the next frame of `from` into `frame`, which it clears first: the bytes up to and with the next `\n`, at
/// most [`FRAME`] of them. Returns whether the frame is whole. It is not at the end of the stream, behind a read
/// the stream refused, and where the bytes reach the limit or the stream's end without their line break; `frame`
/// then holds what was read of it. The one reader of the channel's framing: the supervisor's exchange and both
/// sides of the client program's request channel call it.
pub(crate) fn read_frame(from: &mut impl BufRead, frame: &mut Vec<u8>) -> bool {
    frame.clear();
    let read = from.by_ref().take(FRAME as u64).read_until(b'\n', frame);
    matches!(read, Ok(count) if count > 0) && frame.last() == Some(&b'\n')
}

/// Why an endpoint id was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointError {
    /// The id is empty, so a request names nothing.
    Empty,
    /// The id holds `\n` or `\r`, so a request would span frames.
    LineBreak,
    /// `contained <id>` and its line break overrun [`FRAME`].
    Long,
}

/// Whether `id` is an endpoint id: a nonempty single line short enough for both frames. The supervisor's
/// construction calls it, and so does a configuration that names a controller's endpoint ahead of building one.
///
/// # Errors
///
/// [`EndpointError`] when `id` is empty, holds a line break, or makes `contained <id>` overrun [`FRAME`].
pub(crate) fn endpoint(id: &str) -> Result<(), EndpointError> {
    if id.is_empty() {
        return Err(EndpointError::Empty);
    }
    if id.contains(['\n', '\r']) {
        return Err(EndpointError::LineBreak);
    }
    if ACKNOWLEDGEMENT.len() + id.len() + 1 > FRAME {
        return Err(EndpointError::Long);
    }
    Ok(())
}

/// A [`Supervisor`] that asks an external controller to fence and contain
/// the endpoint `id` names: it writes `contain <id>` and reads frames until
/// `contained <id>`, the end of the stream, or an oversized frame. The
/// acknowledgement is the containment it verifies.
pub struct ControllerSupervisor<W, R> {
    id: String,
    /// The acknowledgement's frame, `contained <id>` with its line break.
    expected: Vec<u8>,
    /// The channel's two ends and the storage the exchange reads each frame into.
    channel: Mutex<(W, R, Vec<u8>)>,
    calls: AtomicU32,
    requested: AtomicBool,
    acknowledged: AtomicBool,
}

impl<W: Write + Send, R: BufRead + Send> ControllerSupervisor<W, R> {
    /// A supervisor over the endpoint `id`, requesting on `controller` and
    /// reading `acknowledgements`.
    ///
    /// # Errors
    ///
    /// [`EndpointError`] when `id` is empty, holds a line break, or makes
    /// `contained <id>` overrun [`FRAME`].
    pub fn new(
        id: impl Into<String>,
        controller: W,
        acknowledgements: R,
    ) -> Result<Self, EndpointError> {
        let id = id.into();
        endpoint(&id)?;
        let expected = format!("{ACKNOWLEDGEMENT}{id}\n").into_bytes();
        // NOTHING IS ALLOCATED IN A CONTAINMENT: the storage has room for the longest frame. `read_frame` clears
        // it and appends at most `FRAME` bytes, so no read of the exchange grows it.
        let frame = Vec::with_capacity(FRAME);
        Ok(Self {
            id,
            expected,
            channel: Mutex::new((controller, acknowledgements, frame)),
            calls: AtomicU32::new(0),
            requested: AtomicBool::new(false),
            acknowledged: AtomicBool::new(false),
        })
    }

    /// Calls of `contain` so far, held at `u32::MAX` once the count reaches
    /// it; only the first sends a request.
    pub fn calls(&self) -> u32 {
        self.calls.load(Ordering::Acquire)
    }

    /// Sets the count of calls, under the channel lock as `contain` updates
    /// it, so a test can reach the count's largest value. Call it after the
    /// first `contain` call, with a nonzero count, so that call stays the
    /// only one that makes the exchange.
    #[cfg(test)]
    pub(crate) fn set_calls(&self, calls: u32) {
        let _channel = self.channel.lock().unwrap_or_else(PoisonError::into_inner);
        self.calls.store(calls, Ordering::Release);
    }

    /// Whether the request was written and flushed.
    pub fn requested(&self) -> bool {
        self.requested.load(Ordering::Acquire)
    }

    /// Whether the controller acknowledged the request.
    pub fn acknowledged(&self) -> bool {
        self.acknowledged.load(Ordering::Acquire)
    }

    /// Writes and flushes the request, then reads frames until the
    /// acknowledgement, the end of the stream or an oversized frame; returns
    /// whether the acknowledgement arrived. It compares each frame with the
    /// expected one the supervisor holds and reads into the supervisor's own
    /// storage.
    fn exchange(&self, (controller, acknowledgements, frame): &mut (W, R, Vec<u8>)) -> bool {
        if writeln!(controller, "{REQUEST}{}", self.id)
            .and_then(|()| controller.flush())
            .is_err()
        {
            return false;
        }
        self.requested.store(true, Ordering::Release);
        loop {
            if !read_frame(acknowledgements, frame) {
                return false;
            }
            if *frame == self.expected {
                return true;
            }
        }
    }
}

impl<W: Write + Send, R: BufRead + Send> Supervisor for ControllerSupervisor<W, R> {
    fn contain(&self) {
        // NO TERMINAL SIGNAL ENDS A CONTAINMENT: each asking thread asks for the three here, ahead of the channel's lock. The call takes the latch's lock alone and returns it ahead of the channel's, so neither lock is taken under the other.
        crate::net::serving::ignore_terminal_signals();
        let mut channel = self.channel.lock().unwrap_or_else(PoisonError::into_inner);
        // The count stops at `u32::MAX`, so it is zero only before the first
        // call and only that call makes the exchange.
        let first = self
            .calls
            .try_update(Ordering::AcqRel, Ordering::Acquire, |calls| {
                calls.checked_add(1)
            })
            == Ok(0);
        if first && self.exchange(&mut channel) {
            self.acknowledged.store(true, Ordering::Release);
        }
        drop(channel);
        while !self.acknowledged() {
            thread::park();
        }
    }

    fn verified(&self) -> bool {
        self.acknowledged()
    }
}
