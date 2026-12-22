//! The process side of a line writer that runs on an owner's thread: a handoff that takes a line whole or
//! refuses it, without a wait, and a thread of its own that writes each taken line to the descriptor.
//!
//! An incarnation offers its open line, its recovery line and its clock line to writers its caller passes, on
//! the owner's thread, and asks of each that it never blocks and takes a line whole or takes nothing. A
//! descriptor of the process is no such writer: a full pipe holds a blocking write, and a write at the file
//! size limit, to a closed pipe or to the terminal from a background job is answered with a signal whose
//! default action ends or stops the process with its custody held. [`Handoff`] is the writer in front of
//! such a descriptor, and [`ignore_write_signals`] sets the three signals' dispositions.
//!
//! Invariants owned by this module:
//!
//! - WHOLE-OR-NOTHING: a write to a [`Handoff`] puts the whole line into the queue and answers its length,
//!   or puts nothing there and answers an error. No write takes a part of a line.
//! - NO-WAIT: a write to a [`Handoff`], and a read of its tally, wait for no reader of the descriptor and for
//!   no write of the drain thread: the queue is bounded, and a line that finds it full is refused.
//! - ONE-WRITER: the drain thread alone writes to the descriptor, one taken line at a time, in the order the
//!   lines were taken. Behind a line the sink may hold a part of, one it refused behind its first byte or
//!   one whose flush failed, it writes no later line: each is counted as failed, so a reader of lines finds
//!   no line joined to a part.
//! - NO-DETACH: a drain thread's handle is joined once its thread has ended and is never dropped unjoined. A
//!   handoff that ends while its thread is still inside a write leaves the handle to a list a static holds.

use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::thread::JoinHandle;
use std::time::Duration;

use kept_threads::{Kept, forget_payload};

/// The handles of drain threads that were still inside a write when their handoff ended (NO-DETACH).
static UNFINISHED: Kept<()> = Kept::new();

/// What a handoff counted since it was built. A line is counted once it is offered, as taken or as refused, and
/// a taken line once more when the drain thread's write of it returned, as written or as failed. A tally read
/// on another thread than the one that offers can count a line as taken while its offer is under way, which
/// that offer then counts as refused.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    /// Lines the handoff took whole.
    pub taken: u64,
    /// Lines the handoff refused: the queue was full, the line was empty or longer than the handoff's bound,
    /// or the drain thread had ended.
    pub refused: u64,
    /// Taken lines the descriptor took whole.
    pub written: u64,
    /// Taken lines that were not written whole: one whose write or flush the sink answered with an error,
    /// and one taken behind a line the sink may hold a part of, which the drain thread does not write
    /// (ONE-WRITER). A sink that took a part of a failed line holds that part without its line feed.
    pub failed: u64,
}

impl Tally {
    /// Whether every line offered was taken whole and written whole.
    pub fn whole(&self) -> bool {
        self.refused == 0 && self.failed == 0 && self.written == self.taken
    }
}

#[derive(Default)]
struct Counts {
    taken: AtomicU64,
    refused: AtomicU64,
    written: AtomicU64,
    failed: AtomicU64,
}

impl Counts {
    fn tally(&self) -> Tally {
        // `written` and `failed` are read first: the drain thread counts a line behind its `taken`, so a tally
        // never shows more lines written than taken.
        let (written, failed) = (
            self.written.load(Ordering::Acquire),
            self.failed.load(Ordering::Acquire),
        );
        Tally {
            taken: self.taken.load(Ordering::Acquire),
            refused: self.refused.load(Ordering::Acquire),
            written,
            failed,
        }
    }
}

/// A writer that takes a line whole or refuses it, without a wait (WHOLE-OR-NOTHING, NO-WAIT), in front of a
/// descriptor that a thread of the handoff's own writes to (ONE-WRITER). A shared borrow of it is a writer as
/// well, so one handoff serves several of its caller's writers.
///
/// A taken line is not a delivered one: the drain thread writes it once the descriptor takes it, and
/// [`Handoff::finish`] says how many it wrote.
pub struct Handoff {
    /// The queue's sending end; `None` once the handoff has ended.
    lines: Option<SyncSender<Box<[u8]>>>,
    counts: Arc<Counts>,
    /// The longest line the handoff takes, in bytes.
    line_bytes: usize,
    drain: Option<JoinHandle<()>>,
    /// Disconnects when the drain thread's loop has ended.
    ended: Receiver<()>,
}

impl Handoff {
    /// A handoff over `sink` that holds at most `lines` taken lines at a time, each of at most `line_bytes`
    /// bytes, and starts its drain thread under `name`. The thread owns `sink` and drops it.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a `name` that holds a NUL byte, ahead of the queue and the thread, and the error
    /// of a thread that could not start; `sink` is dropped in both.
    ///
    /// # Panics
    ///
    /// Where the queue's `lines` slots cannot be allocated: the standard library's bounded channel
    /// allocates them at once.
    pub fn over<W: Write + Send + 'static>(
        sink: W,
        name: &str,
        lines: usize,
        line_bytes: usize,
    ) -> io::Result<Self> {
        if name.as_bytes().contains(&0) {
            let refused = "a drain thread's name holds no NUL byte";
            return Err(io::Error::new(io::ErrorKind::InvalidInput, refused));
        }
        let (sender, queued) = mpsc::sync_channel::<Box<[u8]>>(lines);
        let (ending, ended) = mpsc::sync_channel::<()>(0);
        let counts = Arc::new(Counts::default());
        let counted = Arc::clone(&counts);
        let drain = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                // Dropped as the loop ends, which disconnects `ended`.
                let _ending = ending;
                let mut sink = sink;
                // ONE-WRITER: set by a line the sink may hold a part of, behind which no line is written.
                let mut torn = false;
                for line in queued {
                    let written = !torn
                        && match put(&mut sink, &line) {
                            Ok(()) => true,
                            Err(part) => {
                                torn = part;
                                false
                            }
                        };
                    let count = if written {
                        &counted.written
                    } else {
                        &counted.failed
                    };
                    count.fetch_add(1, Ordering::AcqRel);
                }
            })?;
        Ok(Self {
            lines: Some(sender),
            counts,
            line_bytes,
            drain: Some(drain),
            ended,
        })
    }

    /// The counts as they stand.
    pub fn tally(&self) -> Tally {
        self.counts.tally()
    }

    /// Takes `line` whole or refuses it, and counts it either way.
    fn offer(&self, line: &[u8]) -> io::Result<usize> {
        let refused = |kind: io::ErrorKind| {
            self.counts.refused.fetch_add(1, Ordering::AcqRel);
            Err(kind.into())
        };
        if line.is_empty() || line.len() > self.line_bytes {
            return refused(io::ErrorKind::InvalidInput);
        }
        let Some(lines) = &self.lines else {
            return refused(io::ErrorKind::BrokenPipe);
        };
        // The count rises ahead of the send, so the drain thread's count of a line follows its `taken`.
        self.counts.taken.fetch_add(1, Ordering::AcqRel);
        let sent = lines.try_send(line.into());
        if sent.is_ok() {
            return Ok(line.len());
        }
        self.counts.taken.fetch_sub(1, Ordering::AcqRel);
        match sent {
            Err(TrySendError::Full(_)) => refused(io::ErrorKind::WouldBlock),
            _ => refused(io::ErrorKind::BrokenPipe),
        }
    }

    /// Ends the handoff: takes no further line, waits at most `bound` for the drain thread to write the lines
    /// the queue holds, and returns the counts. The thread is joined where its loop ended inside `bound`; a
    /// thread still inside a write keeps the descriptor and the queued lines, and its handle goes to the
    /// process's list (NO-DETACH), so the counts then show fewer lines written and failed than taken.
    pub fn finish(mut self, bound: Duration) -> Tally {
        self.end(bound);
        self.counts.tally()
    }

    fn end(&mut self, bound: Duration) {
        // The queue's last sender: the drain thread's loop ends behind the lines the queue holds.
        drop(self.lines.take());
        let Some(drain) = self.drain.take() else {
            return;
        };
        match self.ended.recv_timeout(bound) {
            // The loop ended and the thread is at its exit: the join waits for that exit alone.
            Err(RecvTimeoutError::Disconnected) => forget_payload(drain.join()),
            // The thread sends nothing on this channel, so every other answer is the bound's.
            Ok(()) | Err(RecvTimeoutError::Timeout) => {
                UNFINISHED.keep_and_join_finished([drain], forget_payload);
            }
        }
    }
}

/// Writes `line` to `sink` and flushes it. The error says whether the sink may hold a part of the line: it
/// took a byte of it ahead of the write it refused, or its flush failed behind the line's last byte.
fn put(sink: &mut impl Write, line: &[u8]) -> Result<(), bool> {
    let mut rest = line;
    while !rest.is_empty() {
        match sink.write(rest) {
            Ok(took) if took > 0 => rest = &rest[took..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Ok(_) | Err(_) => return Err(rest.len() < line.len()),
        }
    }
    sink.flush().map_err(|_| true)
}

impl Drop for Handoff {
    /// A handoff dropped without [`Handoff::finish`] ends with no wait for its drain thread.
    fn drop(&mut self) {
        self.end(Duration::ZERO);
    }
}

impl Write for &Handoff {
    /// Takes `line`, one line with its line feed, whole, or refuses it (WHOLE-OR-NOTHING, NO-WAIT).
    ///
    /// # Errors
    ///
    /// `WouldBlock` for a line that found the queue full, `InvalidInput` for an empty line and for one
    /// longer than the handoff's bound, and `BrokenPipe` once the drain thread has ended. Nothing of a
    /// refused line was taken.
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        self.offer(line)
    }

    /// Returns at once: the drain thread flushes behind each line it writes.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Write for Handoff {
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        self.offer(line)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Sets `SIGXFSZ`, `SIGPIPE` and `SIGTTOU` ignored for the process. Behind it a write that starts at or past
/// the file size limit fails with `EFBIG`, a write to a pipe or a socket whose reader closed fails with
/// `EPIPE`, and a write to the controlling terminal from a background job goes to the terminal, on every
/// thread of the process. A caller whose writers reach a descriptor calls it ahead of its first custody: the
/// default action of the first two ends the process, and of the third stops it, with that custody held.
///
/// # Errors
///
/// The error of the first signal whose disposition the kernel refused; the earlier ones stay ignored.
pub fn ignore_write_signals() -> io::Result<()> {
    for signal in [libc::SIGXFSZ, libc::SIGPIPE, libc::SIGTTOU] {
        // SAFETY: `SIG_IGN` selects the kernel's ignore disposition, and the call changes the disposition of
        // `signal` alone.
        if unsafe { libc::signal(signal, libc::SIG_IGN) } == libc::SIG_ERR {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "handoff_tests.rs"]
mod tests;
