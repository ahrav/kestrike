//! The end of a store cycle: the reading of a store client's tally that ends the cycle of an owner whose store
//! ties a value to no cycle.
//!
//! A store of one host's files, as a lab owner's state directory holds, keeps no record of which request of a
//! cycle wrote a value. A write whose outcome is unknown may stand in the store or not, and a read that failed
//! as unavailable returned nothing the client could check against its watermark, so behind either the owner
//! can no longer say which values of the store this cycle's own acknowledged writes made. Such an owner ends
//! its cycle there: its run ends, and the next cycle starts with a reset of the store, behind which every
//! record starts again at its first version.
//!
//! Invariant owned by this module:
//!
//! - CYCLE-ENDS-ONCE-TALLIED: [`CycleEnd::of`] names an end for every tally that counts a request of unknown
//!   outcome or an unavailable read, under any record class, and for no other tally. The client counts each
//!   such request as it returns it (`Client::outcomes`), so a caller that reads the tally behind each of its
//!   store calls, or the gain the serving duties report each turn, misses none.

use std::fmt;

use super::exit::Exit;
use crate::storage::store::{Tallied, Tally};

/// Why a store cycle ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CycleEnd {
    /// A write's outcome is unknown: the store may hold the value, and the client adopted nothing.
    Unknown,
    /// A read returned no value: the store was unreachable, the read timed out or the store returned an error.
    Unavailable,
}

impl CycleEnd {
    /// The end `outcomes` names, a client's tally or a gain of one: [`CycleEnd::Unknown`] where it counts a
    /// request of unknown outcome, else [`CycleEnd::Unavailable`] where it counts an unavailable read, and
    /// `None` for a tally that counts neither (CYCLE-ENDS-ONCE-TALLIED).
    pub fn of(outcomes: &Tally) -> Option<Self> {
        if outcomes.total(Tallied::Unknown) > 0 {
            Some(Self::Unknown)
        } else if outcomes.total(Tallied::Unavailable) > 0 {
            Some(Self::Unavailable)
        } else {
            None
        }
    }

    /// The exit a serving turn's hook returns for this end: a fault that holds the end's words, so the
    /// tenure ends through its teardown and the caller's stop, and the process does not park.
    pub fn exit(self) -> Exit {
        Exit::Fault(self.to_string())
    }
}

impl fmt::Display for CycleEnd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unknown => "cycle: a store request ended unknown",
            Self::Unavailable => "cycle: a store request failed as unavailable",
        })
    }
}

#[cfg(test)]
#[path = "cycle_tests.rs"]
mod tests;
