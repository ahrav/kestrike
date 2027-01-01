//! The wait of a named standby in a program that runs no takeover. The wait lasts until one of its turns owes the
//! standby's pair nothing more, so that the pair in the volume record states the limits of the process that
//! waits, and then it ends. [`stand_by`](super::stand_by) does every read and every write of it. This module holds
//! what its caller decides: how many turns run, which calls of the vetting step and of the persist step are
//! refused, and what the caller says of the host and its pair at the end.
//!
//! Invariants:
//!
//! - TURNS-BOUNDED: the wait makes at least one role read, unless a stop request stands ahead of it, and at most
//!   [`TURNS`]. A turn follows one that called the vetting step, since the wait calls that step ahead of each
//!   enrollment and each renewal and in no turn that owes neither. No turn waits.
//! - MARK-REFUSED: the one takeover that starts with no nomination is the one at the takeover fence's mark of the
//!   shard record's owner (`VolumeRecord::deposed`). The wait calls the vetting step ahead of that takeover's
//!   first request and of its attempt's count, and [`Stating::vets`] refuses the step there. Where the wait starts
//!   no takeover at the mark, as while a relay holds the status cell, its renewal calls the step and answers a
//!   refusal by stating the limits as not admitted. [`Stating::persists`] refuses there, ahead of both writes of
//!   that renewal, so the pair stays as it was. The refusal holds for a mark that the turn's own records show: one
//!   that lands behind them is met by the next turn or the next start, and the pair can then state the limits of
//!   this process. A wait that starts no takeover at the mark and whose pair states the limits already calls no
//!   step, and writes the shard record back with its own bytes as ahead of a mark. A caller also hands its wait no
//!   nomination: nothing here refuses a takeover that a nomination starts.
//! - READ-LAST: what [`Stating::found`] returns comes from one role read behind the wait, and never from the
//!   turns. A turn whose role read failed calls no vetting step, as a turn that owes nothing calls none, so the
//!   calls show neither what the pair states nor which role the last turn read.

use std::cell::Cell;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

use super::inputs::Inputs;
use super::recover::{Role, recorded, survey};
use crate::failover::admission::AdmissionError;
use crate::failover::identity::Key;
use crate::failover::record::LocalRecord;
use crate::failover::records::{ShardRecord, StatedLimits, VolumeRecord};
use crate::storage::store::{Client, Store, WatermarkLog};

/// The most role reads of one wait. The first turn writes, the second reads what it wrote, and the third is for a
/// write that lost its version to another writer of the record. A pair that is not written by then is the next
/// start's.
pub const TURNS: u32 = 3;

/// What a caller says of the standby's pair at the end of its wait, as it prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pair {
    /// The pair states the limits of this process with a set admission byte.
    Stated,
    /// The records hold no pair of this host for a live attach of its instance, or one that states other limits or
    /// none.
    Unstated,
    /// The inputs of this process state no limits.
    Planless,
    /// The two records of a role read were not read behind the wait.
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
            Self::Unread => "the records were not read behind the wait, so its pair is not known",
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

    /// The wait's persist step for `key`, which stands ahead of each write of an enrollment and of a renewal:
    /// `persist`, the caller's own.
    ///
    /// # Errors
    ///
    /// `Record` behind a refusal at the mark (MARK-REFUSED), with `persist` not called; then `persist`'s own.
    pub fn persists(
        &self,
        key: Key,
        persist: impl FnOnce(Key) -> Result<LocalRecord, AdmissionError>,
    ) -> Result<LocalRecord, AdmissionError> {
        match self.marked() {
            true => Err(AdmissionError::Record),
            false => persist(key),
        }
    }

    /// Whether the wait ended at the mark of a removed owner.
    pub fn marked(&self) -> bool {
        self.marked.get()
    }

    /// What the records say of `inputs`' host behind the wait, by one role read through `client`, the client that
    /// the wait used: the host's role, and what its pair states. The pair counts where the wait's own status
    /// would read it recorded, so one whose live attach binds another instance states nothing for this process.
    /// The role is `None` where that read failed, and behind the mark, where none is made.
    pub fn found<S: Store, L: WatermarkLog>(
        &self,
        client: Option<&mut Client<S, L>>,
        inputs: &Inputs,
    ) -> (Option<Role>, Pair) {
        if self.marked() {
            return (None, Pair::Marked);
        }
        let holder = inputs.holder();
        let own = inputs.stated().map(|limits| StatedLimits {
            admitted: true,
            ..limits
        });
        let read = client.map(|client| survey(client, inputs.shard(), holder));
        let Some(Ok((role, volume, shard))) = read else {
            return (None, own.map_or(Pair::Planless, |_| Pair::Unread));
        };
        let states = recorded(holder, &volume, &shard) && volume.stated(holder.host) == own;
        let pair = match (own, states) {
            (None, _) => Pair::Planless,
            (Some(_), true) => Pair::Stated,
            (Some(_), false) => Pair::Unstated,
        };
        (Some(role), pair)
    }
}
