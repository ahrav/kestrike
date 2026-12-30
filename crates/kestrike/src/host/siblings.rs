//! The two words that the two owner threads of one split volume give each other at an exit of the volume's leading
//! range. Range 0's thread asks range 1 to stand down, and range 1's thread answers for itself. A volume has
//! [`RANGES`] ranges and no other count, since its controller grants two I/O queue pairs.
//!
//! Invariants:
//!
//! - NO-AUTHORITY: a word takes service away and grants none. [`Siblings::ask`] tells range 1 to drain, to stop and to
//!   stay out, and [`Siblings::say`] tells range 0 that range 1 is out or failed to get there. A range that stood down
//!   opens again as at any start, behind its own Report and its own follow, whatever the words read.
//! - ONE-WRITER: range 0's thread alone writes the ask, and range 1's thread alone writes the answer.
//! - NUMBERED: each ask carries the number of its exit, and an answer counts for the exit it names alone. An answer that
//!   arrives behind its exit's end is no answer to the next one.
//! - OUT-STAYS-OUT: while the ask of an exit stands, a range 1 that said it is out for that exit is not started
//!   ([`Siblings::holds`]). Range 0 withdraws behind that answer and takes its ask back only at a resume, so range 1
//!   serves nothing on this host behind range 0's planned withdrawal.
//! - LEAVES-STANDS: an ask to leave is never taken back. Range 0 makes it ahead of a flip request, and the volume can be
//!   flipped at any time behind that request.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::failover::planned::Follower;

/// The ranges of a split volume.
pub const RANGES: usize = 2;

/// What an exit of range 0 asks of range 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// Drain, certify and stop: the volume starts again on this host.
    Restarts,
    /// Drain, certify and stop with every write ended: the volume moves to another host.
    Moves,
    /// Stop serving at once: range 0 asks for a flip of the volume.
    Leaves,
}

impl Ask {
    const fn code(self) -> u64 {
        match self {
            Self::Restarts => 1,
            Self::Moves => 2,
            Self::Leaves => 3,
        }
    }

    const fn of(word: u64) -> Option<Self> {
        match word & 3 {
            1 => Some(Self::Restarts),
            2 => Some(Self::Moves),
            3 => Some(Self::Leaves),
            _ => None,
        }
    }
}

/// One ask as range 1 read it: the number of the exit and what it asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asked {
    exit: u64,
    pub ask: Ask,
}

const OUT: u64 = 1;
const FAILED: u64 = 2;

/// The words of one process over one split volume.
#[derive(Debug, Default)]
pub struct Siblings {
    /// The number of the last exit above the low two bits, which hold its [`Ask`] and zero once it was taken back.
    asked: AtomicU64,
    /// Range 1's last answer: the number of the exit above the low two bits, which hold [`OUT`] or [`FAILED`], and zero
    /// ahead of the first answer.
    said: AtomicU64,
}

impl Siblings {
    fn standing(&self) -> Option<Asked> {
        let word = self.asked.load(Ordering::Acquire);
        let exit = word >> 2;
        Ask::of(word).map(|ask| Asked { exit, ask })
    }

    /// Range 1's answer to exit `exit`, [`OUT`] or [`FAILED`].
    fn answer(&self, exit: u64) -> Option<u64> {
        let word = self.said.load(Ordering::Acquire);
        (word >> 2 == exit).then_some(word & 3)
    }

    /// Range 0 asks range 1 to stand down for a new exit. An ask that still stands keeps its number, and so the answer
    /// that range 1 gave it.
    pub(super) fn ask(&self, ask: Ask) {
        let exit = match self.standing() {
            Some(standing) => standing.exit,
            None => (self.asked.load(Ordering::Relaxed) >> 2) + 1,
        };
        self.asked.store(exit << 2 | ask.code(), Ordering::Release);
    }

    /// Range 0 resumed: its ask stands no more, and a range 1 that is out may start.
    pub(super) fn take_back(&self) {
        if let Some(Asked { exit, ask }) = self.standing()
            && ask != Ask::Leaves
        {
            self.asked.store(exit << 2, Ordering::Release);
        }
    }

    /// What range 1 said about the exit that stands. With no exit asked, or no answer to it, it reads
    /// [`Follower::Draining`].
    pub(super) fn heard(&self) -> Follower {
        let answer = self.standing().and_then(|asked| self.answer(asked.exit));
        match answer {
            Some(OUT) => Follower::Out,
            Some(FAILED) => Follower::Failed,
            Some(_) | None => Follower::Draining,
        }
    }

    /// The ask that range 1 still owes an answer, or an ask to leave that finds it not out.
    pub(super) fn asked(&self) -> Option<Asked> {
        self.standing().filter(|asked| {
            let answer = self.answer(asked.exit);
            answer.is_none() || answer == Some(FAILED) && asked.ask == Ask::Leaves
        })
    }

    /// Whether the exit of `asked` still asks.
    pub(super) fn stands(&self, asked: Asked) -> bool {
        self.standing().is_some_and(|now| now.exit == asked.exit)
    }

    /// Range 1 answers `asked`. `out` says that its tenure withdrew and closed and that what `asked` names holds.
    pub(super) fn say(&self, asked: Asked, out: bool) {
        let said = match out {
            true => OUT,
            false => FAILED,
        };
        self.said.store(asked.exit << 2 | said, Ordering::Release);
    }

    /// Whether `range` is range 1 and stood down for the exit that still asks, so that nothing starts it
    /// (OUT-STAYS-OUT).
    pub(super) fn holds(&self, range: usize) -> bool {
        range == 1 && self.heard() == Follower::Out
    }
}

#[cfg(test)]
#[path = "siblings_tests.rs"]
mod tests;
