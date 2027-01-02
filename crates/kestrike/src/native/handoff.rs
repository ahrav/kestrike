//! The process side of a line writer that runs on an owner's thread: a handoff that takes a line whole or
//! refuses it, without a wait, and a thread of its own that writes each taken line to the descriptor.
//!
//! An incarnation offers its open line, its recovery line and its clock line to writers its caller passes, on
//! the owner's thread, and asks of each that it never blocks and takes a line whole or takes nothing. A port
//! offers the lines of its driver's reset log the same way, on the thread that polls it, to the writer lent to
//! it by the bring-up that attached it, and its line of a stop that is not shown in storage it took from
//! that writer ahead, which the queue takes as it stands. A
//! descriptor of the process is no such writer: a full pipe holds a blocking write, and a write at the file
//! size limit, to a closed pipe or, under the terminal's `TOSTOP`, to the terminal from a background job is
//! answered with a signal whose default action ends or stops the process with its custody held. [`Handoff`] is
//! the writer in front of such a descriptor, and [`ignore_write_signals`] sets the three signals' dispositions.
//! A handoff's drain thread also blocks the three signals on itself, and both stand: the block holds where
//! no caller set the dispositions, and the dispositions serve the caller's other writers.
//!
//! Invariants owned by this module:
//!
//! - WHOLE-OR-NOTHING: a write to a [`Handoff`] puts the whole line into the queue and answers its length,
//!   or puts nothing there and answers an error. No write takes a part of a line.
//! - NO-WAIT: a write to a [`Handoff`], and a read of its tally, wait for no reader of the descriptor and for
//!   no write of the drain thread: the queue is bounded, and a line that finds it full is refused.
//! - A LINE THAT GETS NO MEMORY IS REFUSED: the queue's copy of a line is asked of the allocator by a call
//!   that can fail, and a line whose copy is refused is refused and counted as any refused line is. No write
//!   to a [`Handoff`] ends the process for want of memory.
//! - ONE-WRITER: the drain thread alone writes to the descriptor, one taken line at a time, in the order the
//!   lines were taken. Behind a line the sink may hold a part of, one it refused behind its first byte or
//!   one whose flush failed, it writes no later line: each is counted as failed, so a reader of lines finds
//!   no line joined to a part.
//! - THE LAST LINE NEEDS NO MEMORY: a [`Drained`] offers a line in storage that its holder took from the
//!   handoff ahead ([`Drained::room`], [`Drained::offer_made`]) and waits for the drain thread by a call that
//!   hands its error back ([`Drained::within`]). So a process that ends behind a handoff's lines, by its own
//!   status, makes and offers its last line and waits for it with no call of the allocator and with no wait
//!   that panics on an answer of the kernel. A `Drained` holds the queue's end weakly: it keeps neither the
//!   queue nor the drain thread's loop alive past the handoff's end.
//! - NO-DETACH: a drain thread's handle is joined once its thread has ended and is never dropped unjoined. A
//!   handoff that ends while its thread is still inside a write leaves the handle to a list a static holds,
//!   and each later handoff joins the list's ended threads where it is built and where it ends behind its
//!   bound. A write that never returns keeps its thread, its descriptor and its queued lines until the
//!   descriptor's reader or the process's end releases it, so the list grows by the handoffs a process builds:
//!   one for each descriptor it writes lines to, and none for each line.

use std::io::{self, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kept_threads::{Kept, forget_payload};

/// The handles of drain threads that were still inside a write when their handoff ended (NO-DETACH).
static UNFINISHED: Kept<()> = Kept::new();

/// What a handoff counted since it was built. A line is counted once it is offered, as taken or as refused, and
/// a taken line once more by the drain thread, as written or as failed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    /// Lines the handoff took whole.
    pub taken: u64,
    /// Lines the handoff refused: the queue was full, the line was empty or longer than the handoff's bound,
    /// the queue's copy of the line got no memory, or the drain thread had ended.
    pub refused: u64,
    /// Taken lines whose write and flush the sink answered `Ok`. The count is the sink's own answer, and no
    /// proof of a reader.
    pub written: u64,
    /// Taken lines that were not written whole: one whose write or flush the sink answered with an error,
    /// one taken behind a line the sink may hold a part of, which the drain thread does not write
    /// (ONE-WRITER), and every line of a drain thread that could not block the write signals. A failed line
    /// is not proven absent: a sink that took a part of it holds that part without its line feed, and one
    /// whose flush failed may hold it whole.
    pub failed: u64,
}

impl Tally {
    /// Whether every line offered was taken whole and counted written. It reads false while a taken line
    /// waits for its write.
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
/// A taken line is not a delivered one: the drain thread writes it once the descriptor takes it, or counts it
/// as failed behind a line the descriptor may hold a part of, and [`Handoff::finish`] says how many it wrote.
/// One `write` call carries one line with its line feed: the
/// handoff reads no framing, so `write!` and `writeln!`, which hand a writer a line in parts, offer each part
/// as a line of its own.
pub struct Handoff {
    /// The queue's sending end; `None` once the handoff has ended. A [`Drained`] reaches it through a weak
    /// handle.
    lines: Option<Arc<SyncSender<Vec<u8>>>>,
    counts: Arc<Counts>,
    /// The longest line the handoff takes, in bytes.
    line_bytes: usize,
    drain: Option<JoinHandle<()>>,
    /// Disconnects when the drain thread's loop has ended.
    ended: Mutex<Receiver<()>>,
}

/// A handle on a [`Handoff`] for the thread that ends the process behind the handoff's lines: it offers one
/// last line and waits, within a bound, until the drain thread has written what the handoff took (THE LAST
/// LINE NEEDS NO MEMORY). It outlives no handoff's queue: behind the handoff's end its offer is refused as a
/// write is.
#[derive(Clone)]
pub struct Drained {
    counts: Arc<Counts>,
    lines: Weak<SyncSender<Vec<u8>>>,
    line_bytes: usize,
}

impl Drained {
    /// Waits until the drain thread has written, or failed, every line the handoff took, for `bound` at the
    /// most, and answers whether it has. Between two looks it waits a millisecond in [`crate::bind::idle`],
    /// which asks the allocator for nothing and hands the answer of its system call back.
    ///
    /// # Errors
    ///
    /// The error of a wait that the host turned down: the look ends there, ahead of the bound, with lines
    /// that the drain thread may not have written.
    pub fn within(&self, bound: Duration) -> io::Result<bool> {
        let began = Instant::now();
        loop {
            let tally = self.counts.tally();
            if tally.written + tally.failed >= tally.taken {
                return Ok(true);
            }
            if began.elapsed() >= bound {
                return Ok(false);
            }
            crate::bind::idle(Duration::from_millis(1))?;
        }
    }

    /// Storage for one line of the handoff, as [`Handoff::room`] gives it, for a holder that makes it
    /// ahead of the moment it wants its last line.
    pub fn room(&self) -> Vec<u8> {
        room(self.line_bytes)
    }

    /// Takes `line` whole or refuses it, as [`Handoff::offer_made`] does, with no call of the allocator,
    /// and counts it in the handoff's tally either way.
    ///
    /// # Errors
    ///
    /// As a write to the handoff: `WouldBlock` for a line that found the queue full, `InvalidInput` for an
    /// empty line and for one longer than the handoff's bound, and `BrokenPipe` once the handoff or its
    /// drain thread has ended. Nothing of a refused line was taken.
    pub fn offer_made(&self, line: Vec<u8>) -> io::Result<usize> {
        let lines = self.lines.upgrade();
        let (lines, bytes) = (lines.as_deref(), line.len());
        queued(&self.counts, self.line_bytes, lines, bytes, || Some(line))
    }
}

/// Storage for one line of at most `line_bytes` bytes and one byte more, or empty storage where it cannot be
/// had ([`Handoff::room`]).
fn room(line_bytes: usize) -> Vec<u8> {
    let mut room = Vec::new();
    let _ = room.try_reserve_exact(line_bytes.saturating_add(1));
    room
}

/// Queues on `lines` the line of `bytes` bytes that `line` gives, where the line is one the handoff takes,
/// of `line_bytes` bytes at the most, or refuses it, and counts it in `counts` either way. `line` is called
/// for a line the handoff would take, and gives `None` where the line's storage cannot be had. `lines` is
/// `None` once the handoff has ended.
fn queued(
    counts: &Counts,
    line_bytes: usize,
    lines: Option<&SyncSender<Vec<u8>>>,
    bytes: usize,
    line: impl FnOnce() -> Option<Vec<u8>>,
) -> io::Result<usize> {
    let refused = |kind: io::ErrorKind| {
        counts.refused.fetch_add(1, Ordering::AcqRel);
        Err(kind.into())
    };
    if bytes == 0 || bytes > line_bytes {
        return refused(io::ErrorKind::InvalidInput);
    }
    let Some(lines) = lines else {
        return refused(io::ErrorKind::BrokenPipe);
    };
    let Some(line) = line() else {
        return refused(io::ErrorKind::OutOfMemory);
    };
    // The count rises ahead of the send, so the drain thread's count of a line follows its `taken`.
    counts.taken.fetch_add(1, Ordering::AcqRel);
    let kind = match lines.try_send(line) {
        Ok(()) => return Ok(bytes),
        Err(TrySendError::Full(_)) => io::ErrorKind::WouldBlock,
        Err(TrySendError::Disconnected(_)) => io::ErrorKind::BrokenPipe,
    };
    counts.taken.fetch_sub(1, Ordering::AcqRel);
    refused(kind)
}

impl Handoff {
    /// A handoff over `sink` whose queue holds at most `lines` taken lines, each of at most `line_bytes` bytes,
    /// beside the one line the drain thread holds while it writes: `lines + 1` unwritten lines and
    /// `(lines + 1) * line_bytes` bytes at most, and one byte more for each of them that came in a
    /// [`room`](Self::room), which the queue holds as it came. With `lines` of 0 a line is taken only while the drain thread
    /// waits for one. The handoff starts its drain thread under `name`; the thread owns `sink` and drops it.
    /// The thread blocks `SIGXFSZ`, `SIGPIPE` and `SIGTTOU` on itself for its life ahead of its first write,
    /// so a write of it that one of them would answer fails as a write under any disposition of the process;
    /// where that block fails, it writes no line and counts each taken line as failed.
    ///
    /// [`Tally::written`] counts the sink's own answers, so a caller passes a descriptor it owns, as a
    /// duplicate in a `File`: the standard library's `stdout()` and `stderr()` answer `Ok` for a write to a
    /// closed descriptor.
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
        // NO-DETACH: the drain threads of earlier handoffs that ended behind their handoff's end are joined.
        UNFINISHED.join_finished(forget_payload);
        let (sender, queued) = mpsc::sync_channel::<Vec<u8>>(lines);
        let (ending, ended) = mpsc::sync_channel::<()>(0);
        let counts = Arc::new(Counts::default());
        let counted = Arc::clone(&counts);
        let drain = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                // Dropped as the loop ends, which disconnects `ended`. It is declared ahead of `sink`, so the
                // sink drops first: a handoff that reads the disconnect joins a thread that holds no sink.
                let _ending = ending;
                let mut sink = sink;
                // ONE-WRITER: set by a line the sink may hold a part of, behind which no line is written. A
                // thread that could not block the write signals writes no line at all.
                let mut torn = !write_signals_blocked();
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
            lines: Some(Arc::new(sender)),
            counts,
            line_bytes,
            drain: Some(drain),
            ended: Mutex::new(ended),
        })
    }

    /// The counts as they stand.
    pub fn tally(&self) -> Tally {
        self.counts.tally()
    }

    /// A handle for the thread that ends the process behind this handoff's lines (THE LAST LINE NEEDS NO
    /// MEMORY). It asks the allocator for nothing.
    pub fn drained(&self) -> Drained {
        Drained {
            counts: Arc::clone(&self.counts),
            lines: self.lines.as_ref().map_or_else(Weak::new, Arc::downgrade),
            line_bytes: self.line_bytes,
        }
    }

    /// Takes `line` whole or refuses it, and counts it either way.
    fn offer(&self, line: &[u8]) -> io::Result<usize> {
        self.offer_behind(&[], line)
    }

    /// Takes `ahead` and `line` behind it as one line, whole, or refuses both, and counts the one line
    /// either way: the native log's count of dropped lines rides so with the line behind it. The queue's
    /// copy is one allocation of the line's length, asked by a call that can fail (A LINE THAT GETS NO
    /// MEMORY IS REFUSED).
    pub(super) fn offer_behind(&self, ahead: &[u8], line: &[u8]) -> io::Result<usize> {
        let bytes = ahead.len() + line.len();
        self.queue(bytes, || {
            let mut copy = Vec::new();
            copy.try_reserve_exact(bytes).ok()?;
            copy.extend_from_slice(ahead);
            copy.extend_from_slice(line);
            Some(copy)
        })
    }

    /// Storage for one line, which a caller makes ahead of the moment it wants the line: room for the
    /// handoff's longest line and one byte more, so a line that fills the room is longer than the handoff
    /// takes and is refused as any such line is. A room that cannot be had is empty, and a line written into
    /// it is refused as an empty line is.
    pub(crate) fn room(&self) -> Vec<u8> {
        room(self.line_bytes)
    }

    /// Takes `line` whole or refuses it, as a write does, and counts it either way. The queue takes the
    /// storage the line stands in and copies nothing, so a line that was written into [`room`](Self::room)
    /// is taken or refused with no call of the allocator.
    pub(crate) fn offer_made(&self, line: Vec<u8>) -> io::Result<usize> {
        self.queue(line.len(), || Some(line))
    }

    /// Queues the line of `bytes` bytes that `line` gives, or refuses it, and counts it either way. `line`
    /// is called for a line the handoff would take, and gives `None` where the line's storage cannot be
    /// had.
    fn queue(&self, bytes: usize, line: impl FnOnce() -> Option<Vec<u8>>) -> io::Result<usize> {
        let lines = self.lines.as_deref();
        queued(&self.counts, self.line_bytes, lines, bytes, line)
    }

    /// Ends the handoff: takes no further line, waits at most `bound` for the drain thread to write the lines
    /// the queue holds, and returns the counts as they stand at the return. Where the thread's loop ended and
    /// its sink dropped inside `bound`, the thread is joined, which waits for its exit alone, its thread-local
    /// destructors among them. A thread still inside a write keeps the descriptor and the queued lines, and
    /// its handle goes to the process's list (NO-DETACH): it goes on writing behind the return, with no later
    /// count, so the lines such a tally shows taken and neither written nor failed are a report of that moment.
    /// A drain thread that a panic of its sink ended leaves the line it held and the queued lines counted the
    /// same way. Behind a line the sink may hold a part of, every later taken line is counted as failed
    /// (ONE-WRITER). A whole tally says that each line's write returned `Ok`; it says nothing of a join.
    #[must_use = "the tally says whether every taken line was written"]
    pub fn finish(mut self, bound: Duration) -> Tally {
        self.end(bound);
        self.counts.tally()
    }

    fn end(&mut self, bound: Duration) {
        // The queue's sender, which is its last but for a `Drained` in the middle of an offer: the drain
        // thread's loop ends behind the lines the queue holds.
        drop(self.lines.take());
        let Some(drain) = self.drain.take() else {
            return;
        };
        let ended = self.ended.get_mut().unwrap_or_else(PoisonError::into_inner);
        match ended.recv_timeout(bound) {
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

/// Blocks `SIGXFSZ`, `SIGPIPE` and `SIGTTOU` on the calling thread and returns whether the mask took them.
/// Behind the block a write of the thread that one of the three would answer fails with an error, or goes to
/// the terminal, whatever the process's dispositions are. The block stays for the thread's life: the kernel
/// leaves the signal of a refused write pending on the thread, and an unblock would deliver it.
pub(crate) fn write_signals_blocked() -> bool {
    let mut signals = crate::net::serving::only(libc::SIGXFSZ);
    // SAFETY: `signals` is an initialized set on this thread's stack, `SIGPIPE` and `SIGTTOU` are signals'
    // numbers, a null old mask is valid, and `pthread_sigmask` changes the mask of the calling thread alone.
    unsafe {
        libc::sigaddset(&mut signals, libc::SIGPIPE) == 0
            && libc::sigaddset(&mut signals, libc::SIGTTOU) == 0
            && libc::pthread_sigmask(libc::SIG_BLOCK, &signals, std::ptr::null_mut()) == 0
    }
}

impl Drop for Handoff {
    /// A handoff dropped without [`Handoff::finish`] ends with no wait for a write of its drain thread. Where
    /// the thread's loop has already ended, it joins the thread, which waits for that thread's exit alone.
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
    /// longer than the handoff's bound, `OutOfMemory` for a line whose copy for the queue got no memory,
    /// and `BrokenPipe` once the drain thread has ended. Nothing of a refused line was taken.
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        self.offer(line)
    }

    /// Returns at once: the drain thread flushes behind each line it writes. A returned `Ok` proves no
    /// delivery; [`Handoff::finish`] and the tally state what was written.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Write for Handoff {
    /// Takes `line`, one line with its line feed, whole, or refuses it (WHOLE-OR-NOTHING, NO-WAIT).
    ///
    /// # Errors
    ///
    /// `WouldBlock` for a line that found the queue full, `InvalidInput` for an empty line and for one
    /// longer than the handoff's bound, `OutOfMemory` for a line whose copy for the queue got no memory,
    /// and `BrokenPipe` once the drain thread has ended. Nothing of a refused line was taken.
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        self.offer(line)
    }

    /// Returns at once: the drain thread flushes behind each line it writes. A returned `Ok` proves no
    /// delivery; [`Handoff::finish`] and the tally state what was written.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Sets `SIGXFSZ`, `SIGPIPE` and `SIGTTOU` ignored for the process, on every thread of it. Behind it a write
/// that one of them would answer no longer ends or stops the process: a write that starts at or past the file
/// size limit fails with `EFBIG`, a write that would raise `SIGPIPE`, as one to a pipe whose reader closed,
/// fails with `EPIPE`, and a write to the controlling terminal from a background job, which raises `SIGTTOU`
/// under the terminal's `TOSTOP`, goes to the terminal. A caller whose writers reach a descriptor calls it
/// ahead of its first custody: the default action of the first two ends the process, and of the third stops
/// it, with that custody held. A program the process starts inherits each of the three dispositions that its
/// starter does not set back across the `exec`.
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
pub(super) mod tests;
