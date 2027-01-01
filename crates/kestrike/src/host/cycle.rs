//! The end of a store cycle: the reading of a store client's tally that ends the cycle of an owner whose store
//! ties a value to no cycle.
//!
//! A store whose records name no cycle, as the table a lab owner's configuration names, keeps no record of
//! which request of a cycle wrote a value. A write whose outcome is unknown may stand in the store or not,
//! and a read that failed as unavailable returned nothing the client could check against its watermark, so
//! behind either the owner can no longer say which values of the store this cycle's own acknowledged writes
//! made. Such an owner ends
//! its cycle there: its run ends, and the next cycle starts as the lab door states it (`host::lab`). For the
//! owner of the table that is the wipe of the volume, the emptying of the table's records of the volume,
//! which no reset does, and the seed behind the `reset`; for the owners that keep the file store it is the
//! wipe and the `reset`, which empties that store. A record made behind such a start starts again at its
//! first version.
//!
//! This module names the end and starts no cycle. The start is the act of whoever starts the owner's next
//! cycle, and nothing of this module holds a start to it: the exit an end gives ([`CycleEnd::exit`]) carries
//! the end as a fault's text alone, under the label that every fault has, and a client opened behind a
//! restart counts from zero. The caller keeps the [`CycleEnd`] it read for that act. What holds a start
//! to the reset stands with the owner's starters, outside this module: the lab owner ends such a run with
//! the status of a cycle's end, its supervisor writes that exit into the record of the state directory,
//! and a supervisor that finds it as its record's newest end starts no child until a reset has emptied
//! the record (RESET-AHEAD of `bind::supervise`'s shell). A lab owner that no supervisor started reads
//! the same record for itself, ahead of its start, under the supervisor's lock of the state directory,
//! which it keeps to its owner lock.
//!
//! Invariant owned by this module:
//!
//! - CYCLE-ENDS-ONCE-TALLIED: [`CycleEnd::of`] names an end for every tally that counts a request of unknown
//!   outcome or an unavailable read, under any record class, and for no other tally. The client counts each
//!   such request as it returns it (`Client::outcomes`), so the client's own tally, read behind a store call,
//!   misses none the client returned since it opened. A gain of that tally (`Tally::since`) holds the
//!   requests between its two readings alone. The gain the serving duties report each turn starts at the
//!   baseline they take as the tenure's open starts and stands as of the last completion of the lane that a
//!   turn adopted: it holds no request ahead of that baseline, the role read's, the sequence's and the
//!   bring-up's among them, and none of a job whose completion no turn adopted. A caller that reads that
//!   gain each turn therefore reads the client's own tally as well: ahead of the lane's start, for the
//!   requests ahead of the baseline, and on the client its incarnation returns, for a job no turn adopted.
//!   Where the incarnation returns no client, no tally stands to read, and the caller holds no proof that
//!   the cycle named no end.
//!
//! What the reading leaves to its caller:
//!
//! - [`CycleEnd::of`] reads the tally alone and names no end for a count of refusals or of `Log` results. A
//!   refusal is an outcome the client knows. A `Log` result follows a request whose own outcome the client
//!   knows: the client replaced the result because the log write that would have made the mark it raised
//!   durable failed. Every such result leaves the client withdrawn, and the duties end the tenure by their
//!   own exit (`Rerun::Withdrawn`). This reading does not decide whether the cycle of such an owner must
//!   also end there: the caller that ends the tenure holds the client's alarm for that.
//! - The reading names an end for counted requests alone. A commit that fails its watermark check, a batch
//!   that unwinds and a single write that unwinds inside the store call count nothing, so this reading does
//!   not see them. A caller reads them from the client's alarm and from an exit of `Rerun::Unwound`, and
//!   what they mean for the cycle is the tenure's caller's to decide.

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
    /// The end a count of `outcome` names, `None` for an outcome whose count ends no cycle. The match names
    /// every outcome a client tallies, so a further one does not compile until this rule decides it. A
    /// refusal and a `Log` result each follow a request whose own outcome the client knows, and the module
    /// text says what a `Log` result leaves to the caller.
    const fn counted(outcome: Tallied) -> Option<Self> {
        match outcome {
            Tallied::Unknown => Some(Self::Unknown),
            Tallied::Unavailable => Some(Self::Unavailable),
            Tallied::Refused | Tallied::Log => None,
        }
    }

    /// The end `outcomes` names, a client's tally or a gain of one: [`CycleEnd::Unknown`] where it counts a
    /// request of unknown outcome, else [`CycleEnd::Unavailable`] where it counts an unavailable read, and
    /// `None` for a tally that counts neither (CYCLE-ENDS-ONCE-TALLIED). A gain names the end of the requests
    /// between its two readings and of no other. The end is that of the first outcome the tally counts whose
    /// count names one, in the order [`Tallied::ALL`] lists the outcomes, which lists unknown ahead of
    /// unavailable.
    pub fn of(outcomes: &Tally) -> Option<Self> {
        Tallied::ALL
            .into_iter()
            .filter(|&outcome| outcomes.total(outcome) > 0)
            .find_map(Self::counted)
    }

    /// The exit a serving turn's hook returns for this end: a fault that holds the end's words, a kind that
    /// asks for no park ([`Exit::parks`]). It is the turn's exit only where neither the owner's state nor the
    /// duties name one: each of those outranks the hook's exit, an exit that parks among them. A turn that
    /// ends with it ends the tenure through its teardown and the caller's stop. A caller that must know of
    /// the end whatever exit the turn returned keeps the end it read beside that exit.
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
