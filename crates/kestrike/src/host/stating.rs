//! The wait of a named standby in a program that runs no takeover. The wait lasts until one of its turns owes the
//! standby's pair nothing more, so that the pair in the volume record states the limits of the process that
//! waits, and then it ends. [`stand_by`](super::stand_by) does every read and every write of it. This module holds
//! what its caller decides: how many turns run, which call of the vetting step is refused, and what the caller
//! says of the pair at the end.
//!
//! Invariants:
//!
//! - TURNS-BOUNDED: the wait makes at least one role read, unless a stop request stands ahead of it, and at most
//!   [`TURNS`]. A turn follows one that called the vetting step, since the wait calls that step ahead of each
//!   enrollment and each renewal and in no turn that owes neither. No turn waits.
//! - MARK-REFUSED: the one takeover that starts with no nomination is the one at the takeover fence's mark of the
//!   shard record's owner (`VolumeRecord::deposed`). The wait calls the vetting step ahead of that takeover's
//!   first request and of its attempt's count, and [`Stating::vets`] refuses the step there. A caller also hands
//!   its wait no nomination: nothing here refuses a takeover that a nomination starts.
//! - PAIR-READ-LAST: what [`Stating::pair`] returns comes from a read behind the wait, and never from the turns. A
//!   turn whose role read failed calls no vetting step, as a turn that owes nothing calls none.

use std::cell::Cell;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

use super::inputs::Inputs;
use super::recover::Role;
use crate::failover::records::{ShardRecord, StatedLimits, VolumeRecord};
use crate::storage::store::{Client, Key, Store, WatermarkLog};

/// The most role reads of one wait. The first turn writes, the second reads what it wrote, and the third is for a
/// write that lost its version to another writer of the record. A pair that is not written by then is the next
/// start's.
pub const TURNS: u32 = 3;

/// What a caller says of the standby's pair at the end of its wait, as it prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pair {
    /// The pair states the limits of this process with a set admission byte.
    Stated,
    /// The record holds no pair of this host, or one that states other limits or none.
    Unstated,
    /// The inputs of this process state no limits.
    Planless,
    /// The volume record was not read behind the wait.
    Unread,
    /// The wait ended at the mark of a removed owner (MARK-REFUSED).
    Marked,
}

impl fmt::Display for Pair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Stated => "its pair in the volume record states the limits of this process",
            Self::Unstated => {
                "its pair in the volume record does not state the limits of this process"
            }
            Self::Planless => "this process states no limits for its pair",
            Self::Unread => "the volume record was not read behind the wait, so its pair is not known",
            Self::Marked => {
                "the volume record marks the shard's owner as removed, and this build runs no takeover"
            }
        })
    }
}

/// One wait, from its first view period to its end.
#[derive(Debug, Default)]
pub struct Stating {
    turns: Cell<u32>,
    /// Whether the running turn called the vetting step.
    owed: Cell<bool>,
    marked: Cell<bool>,
}

impl Stating {
    /// One call of the wait's view period, which passes at once. It sets `stop` where no further turn runs
    /// (TURNS-BOUNDED), and the wait then ends ahead of its next role read.
    pub fn period(&self, stop: &AtomicBool) {
        let (turns, owed) = (self.turns.get(), self.owed.take());
        match turns == 0 || (owed && turns < TURNS) {
            true => self.turns.set(turns + 1),
            false => stop.store(true, Ordering::Release),
        }
    }

    /// The wait's part of the vetting step, ahead of the caller's own.
    ///
    /// # Errors
    ///
    /// The refusal of a standby's turn over a volume record that marks the shard record's owner (MARK-REFUSED).
    pub fn vets(
        &self,
        role: Role,
        volume: &VolumeRecord,
        shard: &ShardRecord,
    ) -> Result<(), String> {
        self.owed.set(true);
        if matches!(role, Role::Standby { .. }) && volume.deposed(shard.owner).is_some() {
            self.marked.set(true);
            return Err(Pair::Marked.to_string());
        }
        Ok(())
    }

    /// Whether the wait ended at the mark of a removed owner.
    pub fn marked(&self) -> bool {
        self.marked.get()
    }

    /// What the pair of `inputs`' host states behind the wait, by one read of the volume record through `client`,
    /// the client that the wait used.
    pub fn pair<S: Store, L: WatermarkLog>(
        &self,
        client: Option<&mut Client<S, L>>,
        inputs: &Inputs,
    ) -> Pair {
        if self.marked() {
            return Pair::Marked;
        }
        let Some(limits) = inputs.stated() else {
            return Pair::Planless;
        };
        let holder = inputs.holder();
        let read = client.map(|client| client.read::<VolumeRecord>(Key::Volume(holder.volume)));
        let Some(Ok(read)) = read else {
            return Pair::Unread;
        };
        let own = StatedLimits {
            admitted: true,
            ..limits
        };
        match read.value().stated(holder.host) == Some(own) {
            true => Pair::Stated,
            false => Pair::Unstated,
        }
    }
}
