//! The suffix log under a timed span of fills: two samples of it, and the gate that they hold the span's line to.
//!
//! A tenure's log can stand open for a whole span with every block of it certified by the steps of the setup. The gate
//! tells such a log from one that was at work while the span's fills were recorded.
//!
//! Invariants:
//!
//! - ONE-READ: a sample is one closure under one try of the capture mutex. It returns the log's recorded suffix, its head
//!   and its durable end, and changes nothing of the log. The recorded suffix holds the reserved end.
//! - TRIED-AGAIN: a try that finds the mutex held is made again at a later turn, at most [`TURNS`] times. Each holder of
//!   the mutex keeps it for a read or a change of the log and for no store call. A sample that is unread behind that many
//!   turns shows that no try of them succeeded, and not why: a stuck mutex and many short holds read alike.
//! - ONE-LOG: the gate compares two samples only where both read the tenure's one log open and each one's own ends stand
//!   in the order that a log keeps them in. Any other pair shows no movement, and none is stated of it.
//! - CERTIFIED-INSIDE: the gate passes only where the closing certified end stands [`ABOVE`] or more above the opening
//!   head. The block at that head can hold a record from ahead of the span. The one behind it cannot, so its certificate
//!   shows that one or more certifying steps ran inside the span, each behind a committed store write. The figures count
//!   blocks, and no figure counts steps.

use crate::failover::records::Suffix;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{CaptureError, Storage};

/// The later turns at which a sample is tried again.
pub(super) const TURNS: u32 = 1_024;
/// The blocks by which the closing certified end stands above the opening head, at the least.
pub(super) const ABOVE: u64 = 2;

/// The log at one instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Sample {
    /// The log's session, its first block, its certified end and its reserved end. A log that never opened has the
    /// session 0, and one that closed keeps its own.
    pub(super) recorded: Suffix,
    /// Whether the log admitted records at that instant.
    pub(super) open: bool,
    /// The block that the next sealed one takes.
    pub(super) head: u64,
    /// The end of the blocks that are durable.
    pub(super) durable: u64,
}

/// The blocks by which each end of a log moved between two samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Moved {
    pub(super) certified: i64,
    pub(super) reserved: i64,
    pub(super) head: i64,
    pub(super) durable: i64,
}

impl Sample {
    /// # Errors
    ///
    /// [`CaptureError::Unavailable`] where the one try found the capture mutex held. Any other answer is the last that
    /// the storage gives.
    pub(super) fn read(storage: &Storage<TestPlatform>) -> Result<Self, CaptureError> {
        storage.with_suffix(|log| Self {
            recorded: log.recorded(),
            open: log.is_open(),
            head: log.head(),
            durable: log.durable(),
        })
    }

    /// Whether a span of the tenure of `session` can open behind this sample: the log is that tenure's and stands open.
    pub(super) fn opens(&self, session: u64) -> bool {
        self.open && session != 0 && self.recorded.session == session
    }

    /// Whether the sample's own ends stand in the order that a log keeps: it certifies durable blocks alone, holds as durable
    /// what it sealed, and seals up to its reserved end.
    fn ordered(&self) -> bool {
        let recorded = &self.recorded;
        [
            recorded.start,
            recorded.certified,
            self.durable,
            self.head,
            recorded.end,
        ]
        .is_sorted()
    }

    pub(super) fn since(&self, opening: &Self) -> Moved {
        // A block's number is under 2^48.
        let moved = |end: u64, from: u64| end.cast_signed() - from.cast_signed();
        Moved {
            certified: moved(self.recorded.certified, opening.recorded.certified),
            reserved: moved(self.recorded.end, opening.recorded.end),
            head: moved(self.head, opening.head),
            durable: moved(self.durable, opening.durable),
        }
    }
}

/// One sample of a span, over the turns that its tries take.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Sampling {
    /// The turns whose try found the capture mutex held.
    pub(super) held: u32,
    /// The last try's answer, once no further turn is asked.
    pub(super) ended: Option<Result<Sample, CaptureError>>,
}

impl Sampling {
    /// Takes the answer of one turn's try. Returns whether the sample asks no further turn.
    pub(super) fn turn(&mut self, answer: Result<Sample, CaptureError>) -> bool {
        self.held += u32::from(answer == Err(CaptureError::Unavailable));
        if answer != Err(CaptureError::Unavailable) || self.held > TURNS {
            self.ended = Some(answer);
        }
        self.ended.is_some()
    }

    pub(super) fn sample(&self) -> Option<Sample> {
        self.ended?.ok()
    }
}

/// The blocks by which the ends of the log of `session` moved between a span's two samples.
///
/// # Errors
///
/// The word of why the two show no movement of one log: `unread`, a sample that no turn read; `another`, samples of two
/// logs, of a log that never opened or of another tenure's; `closed`, a log that admitted no record at one of the two
/// instants; and `crossed`, a sample whose own ends contradict one another.
pub(super) fn compared(
    session: u64,
    (opening, closing): (Option<Sample>, Option<Sample>),
) -> Result<Moved, &'static str> {
    let (Some(opening), Some(closing)) = (opening, closing) else {
        return Err("unread");
    };
    let log = |sample: &Sample| (sample.recorded.session, sample.recorded.start);
    if session == 0 || opening.recorded.session != session || log(&opening) != log(&closing) {
        return Err("another");
    }
    if !(opening.open && closing.open) {
        return Err("closed");
    }
    match opening.ordered() && closing.ordered() {
        true => Ok(closing.since(&opening)),
        false => Err("crossed"),
    }
}

/// Holds a span to a log of the tenure of `session` that was at work between its two samples.
///
/// # Errors
///
/// The word of why the span's line is held back: one of [`compared`]; `back`, an end that reads lower at the close; and
/// `idle`, a closing certified end under [`ABOVE`] blocks above the opening head, which is a measured figure.
pub(super) fn gate(
    session: u64,
    (opening, closing): (Option<Sample>, Option<Sample>),
) -> Result<Moved, &'static str> {
    let moved = compared(session, (opening, closing))?;
    if [moved.certified, moved.reserved, moved.head, moved.durable]
        .iter()
        .any(|&blocks| blocks < 0)
    {
        return Err("back");
    }
    let above = opening.zip(closing).is_some_and(|(opening, closing)| {
        closing.recorded.certified >= opening.head.saturating_add(ABOVE)
    });
    above.then_some(moved).ok_or("idle")
}
