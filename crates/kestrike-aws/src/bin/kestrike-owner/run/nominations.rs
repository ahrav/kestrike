//! The producer of the link's nominations in a lab build: a thread of the start that reads whole Nominate
//! frames of the link codec from standard input and delivers each to the link's inbox.
//!
//! A standby's wait takes its nominations from the link's inbox. On a host with an agent the agent's detector
//! sends them. This process holds no agent, and no code outside the tests feeds an owner's inbox on this tree,
//! so in a lab build the process's standard input stands for the agent's side of the link: whoever starts the
//! run writes each nomination there as one frame, as the link codec encodes it.
//!
//! Invariants this file keeps:
//!
//! - WHOLE-FRAMES: the producer reads [`NOMINATE_LEN`] bytes a frame, the link codec's own length of a
//!   nomination, and delivers nothing of a frame it did not read whole and decode as a nomination.
//! - NO-TERMINAL: standard input that is a terminal is never read: a read of the terminal from a background
//!   job is answered with a signal that stops the process with its custody held. Such a run takes no
//!   nomination.
//! - ENDS-ONCE: an end of input, a read that fails, a frame cut short, a frame that does not decode and a
//!   frame of another kind than a nomination each end the producer, which leaves one line that says why. Behind
//!   that end the wait goes on and takes no nomination: a standby then waits until its stop request or a
//!   changed role.
//! - CARRIES-VALUES: a nomination starts a takeover's sequence and decides nothing of it: the sequence's first
//!   step and its compare-and-swap do (LINK-CARRIES-VALUES of the link). The inbox keeps the nomination that
//!   expires last and holds at most the link's bound of messages.
//! - NO-DETACH: the thread belongs to the start. At the tenure's end the start tells it to end and joins it
//!   where its loop ended within [`JOIN`]. A thread still inside a read of standard input cannot be ended from
//!   outside: its handle goes to a list a static holds and is never dropped unjoined, as the line handoff's
//!   drain thread is kept.

use std::cell::Cell;
use std::io::{self, IsTerminal, Read};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kept_threads::{Kept, forget_payload};
use kestrike::host::link::{self, Inbound, Inbox, Link, Message, NOMINATE_LEN};

/// The handles of producers that were still inside a read when their run's tenure ended (NO-DETACH).
static UNFINISHED: Kept<()> = Kept::new();

/// How long the tenure's end waits for a producer whose loop is ending.
pub(crate) const JOIN: Duration = Duration::from_millis(100);
/// How long the producer waits between two tries of a delivery the inbox refused: the owner's thread holds
/// the inbox for one drain.
const RETRY: Duration = Duration::from_millis(1);

/// The producer of one run, and the place of its one line.
pub(crate) struct Nominations {
    /// Set at the tenure's end: the producer ends at its next frame.
    ending: Arc<AtomicBool>,
    /// The producer's one line, which it leaves as its loop ends (ENDS-ONCE).
    line: Receiver<String>,
    /// The producer's thread, until the tenure's end takes it.
    thread: Cell<Option<JoinHandle<()>>>,
}

impl Nominations {
    /// The producer over the process's standard input, for `link`'s inbox. Standard input that is a terminal
    /// starts no thread and leaves its line at once (NO-TERMINAL).
    ///
    /// # Errors
    ///
    /// The error of a thread that could not start.
    pub(crate) fn standard(link: Arc<Link>) -> io::Result<Self> {
        let input = io::stdin();
        if input.is_terminal() {
            let (said, line) = mpsc::sync_channel(1);
            let _ = said.try_send("standard input is a terminal and is not read".to_owned());
            return Ok(Self {
                ending: Arc::default(),
                line,
                thread: Cell::new(None),
            });
        }
        Self::over(input, link)
    }

    /// The producer over `frames`, for `link`'s inbox, on a thread of its own.
    ///
    /// # Errors
    ///
    /// The error of a thread that could not start; `frames` is dropped then.
    pub(crate) fn over(frames: impl Read + Send + 'static, link: Arc<Link>) -> io::Result<Self> {
        let ending = Arc::new(AtomicBool::new(false));
        let (said, line) = mpsc::sync_channel(1);
        let told = Arc::clone(&ending);
        let thread = std::thread::Builder::new()
            .name("owner-nominations".to_owned())
            .spawn(move || {
                let why = feed(frames, &link.inbox, &told);
                // The channel holds one line and the loop leaves one, so the send never waits.
                let _ = said.try_send(why);
            })?;
        Ok(Self {
            ending,
            line,
            thread: Cell::new(Some(thread)),
        })
    }

    /// The producer's line, once, where its loop has ended and no call took the line yet (ENDS-ONCE). It
    /// returns at once.
    pub(crate) fn ended(&self) -> Option<String> {
        self.line.try_recv().ok()
    }

    /// Ends the producer at the tenure's end (NO-DETACH): tells it to end, waits at most `bound` for its loop
    /// to end and joins it there; a thread still inside a read is kept on the process's list. Returns the
    /// producer's line where no call took it, and whether no thread of this producer is left unjoined: a
    /// second call, and a producer that started no thread, answer that none is.
    pub(crate) fn finish(&self, bound: Duration) -> (Option<String>, bool) {
        self.ending.store(true, Ordering::Release);
        let Some(thread) = self.thread.take() else {
            return (self.ended(), true);
        };
        let waiting = Instant::now();
        while !thread.is_finished() && waiting.elapsed() < bound {
            std::thread::sleep(RETRY);
        }
        let joined = thread.is_finished();
        match joined {
            true => forget_payload(thread.join()),
            false => {
                UNFINISHED.keep_and_join_finished([thread], forget_payload);
            }
        }
        (self.ended(), joined)
    }
}

/// How one read of a frame ended.
enum Frame {
    Whole,
    /// The input ended at a frame's start.
    End,
    /// The input ended inside a frame.
    Cut,
    Failed(io::ErrorKind),
}

/// Reads one frame of [`NOMINATE_LEN`] bytes into `frame`. A read the kernel interrupted is taken again.
fn read_frame(frames: &mut impl Read, frame: &mut [u8; NOMINATE_LEN]) -> Frame {
    let mut filled = 0;
    while filled < NOMINATE_LEN {
        match frames.read(&mut frame[filled..]) {
            Ok(0) if filled == 0 => return Frame::End,
            Ok(0) => return Frame::Cut,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Frame::Failed(error.kind()),
        }
    }
    Frame::Whole
}

/// The producer's loop: delivers each whole nomination of `frames` to `inbox` until the input ends, a frame
/// is refused or `ending` is set, and returns the words of its end (WHOLE-FRAMES, ENDS-ONCE). A delivery the
/// inbox refuses, which it does while the owner's thread holds it, is tried again until it is taken or
/// `ending` is set.
fn feed(mut frames: impl Read, inbox: &Inbox, ending: &AtomicBool) -> String {
    let mut frame = [0_u8; NOMINATE_LEN];
    loop {
        let read = read_frame(&mut frames, &mut frame);
        if ending.load(Ordering::Acquire) {
            return "the nominations' producer ended with the tenure".to_owned();
        }
        let why = match read {
            Frame::Whole => match link::decode(&frame) {
                Ok(Message::Inbound(nomination @ Inbound::Nominate(_))) => {
                    while !inbox.deliver(nomination) {
                        if ending.load(Ordering::Acquire) {
                            return "the nominations' producer ended with the tenure".to_owned();
                        }
                        std::thread::sleep(RETRY);
                    }
                    continue;
                }
                Ok(_) => "a frame of another kind than a nomination".to_owned(),
                Err(error) => format!("a frame that does not decode ({error:?})"),
            },
            Frame::End => "the input ended".to_owned(),
            Frame::Cut => "the input ended inside a frame".to_owned(),
            Frame::Failed(kind) => format!("a read failed ({kind})"),
        };
        return format!(
            "the nominations' producer ended: {why}; the wait takes no further nomination"
        );
    }
}

/// The producers the process's list holds, behind a join of each whose thread has ended (NO-DETACH).
#[cfg(test)]
pub(crate) fn kept() -> usize {
    UNFINISHED.join_finished(forget_payload);
    UNFINISHED.held()
}
