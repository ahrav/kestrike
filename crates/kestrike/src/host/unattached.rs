//! What a process does whose own attachment, by the volume's record, grants it no device: the judgment of a
//! start's read of its records ahead of its device claim, and the wait of a start that holds no device.
//!
//! Invariants:
//!
//! - ENDED-HOLDS-NOTHING: a process whose own attachment entry on the volume's record reads ended or gone
//!   (`VolumeRecord::ended`) holds no device. Four places keep it. A start reads its role and its own entry
//!   ahead of its device claim ([`ahead`]) and, where [`Unattached::of`] names a cause, claims nothing and
//!   waits in [`wait`]. A restart and a single-reach sequence that read the entry ended at their own reads
//!   refuse `Local::Ended`, and the incarnation's driver runs no park behind that refusal ([`refused`]; the
//!   park's guard in `incarnation::incarnate`): the incarnation ends behind its caller's stop. Each role read
//!   of a park looks at the entry as well and ends the park (the `seen` of `incarnation::parked`, which
//!   `wait_seen` in `serve` calls at each read). A serving tenure withdraws at the poll that reads it (`own_ended` in `failover::poll`). Behind
//!   each of the last three the caller's stop and release follow in their order, as behind every end: the
//!   rule detaches nothing ahead of a proven stop.
//! - NO-TENURE-NO-ENTRY: a start also waits where the records give its host no tenure, a role other than
//!   `Restart` and `Fresh`, and no live attachment entry ([`Unattached::Unplaced`]): a former owner whose gone
//!   entry has left the record, and a host that no entry has named yet. A host with a live entry starts as it
//!   did, whatever its role, and so does a host that the shard record names owner with no ended entry.
//! - FIRST-READ-DECIDES-NOTHING-ELSE: [`ahead`] names a cause only from a read that returned both records of
//!   the holder's own volume through a client whose tally names no end of its store cycle. Every other read,
//!   one that failed, unwound or returned another volume's record among them, names none, and the start goes
//!   on as it did before the rule: its own role read judges the store.
//! - WAIT-READS-ALONE: [`wait`] issues role reads alone, one a view period, and touches no device. It ends on
//!   its stop request, on a read that names no cause any more, on a failed read over a withdrawn client, on
//!   a read that unwinds and on a client whose tally names an end of its store cycle.

use std::convert::Infallible;
use std::fmt;
use std::sync::atomic::AtomicBool;

use super::cycle::CycleEnd;
use super::recover::{Role, survey};
use super::serve::{Surveyed, wait_with};
use super::{Exit, HostGate, Refusal, Rerun};
use crate::failover::poll::Holder;
use crate::failover::records::{Host, VolumeRecord};
use crate::failover::restart::{Check, Local};
use crate::failover::single_reach::SingleReachCheck;
use crate::net::ownership::Shard;
use crate::storage::contain;
use crate::storage::store::{Client, Store, WatermarkLog};

/// Why a start holds no device (ENDED-HOLDS-NOTHING, NO-TENURE-NO-ENTRY).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unattached {
    /// The host's latest retained attachment entry reads ended or gone (`VolumeRecord::ended`), whatever role
    /// the records name the host in.
    Ended,
    /// The records name the host in no role that takes a tenure, and hold no live attachment entry of it.
    Unplaced,
}

impl Unattached {
    /// The cause for which a host in `role` holds no device under `volume`, its own volume's record, and
    /// `None` for a host that starts: one with a live entry, and one the shard record names owner whose
    /// entry is not ended.
    pub fn of(role: Role, volume: &VolumeRecord, host: Host) -> Option<Self> {
        let tenure = matches!(role, Role::Restart | Role::Fresh);
        if volume.ended(host) {
            Some(Self::Ended)
        } else if !tenure && volume.live(host).is_none() {
            Some(Self::Unplaced)
        } else {
            None
        }
    }
}

impl fmt::Display for Unattached {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Ended => "its own attachment entry on the volume's record reads ended or gone",
            Self::Unplaced => "the records give it no tenure and no live attachment entry",
        })
    }
}

/// Whether `exit` is a sequence's refusal of the process's own attachment entry that reads ended or gone: a
/// restart's or a single-reach sequence's `Local::Ended`, which carries no flip request and no hold. The exit
/// asks for a park by its kind ([`Exit::parks`]), and the incarnation's driver runs none behind it
/// (ENDED-HOLDS-NOTHING): the caller's stop stands as ahead of every park, and the incarnation ends.
pub fn refused(exit: &Exit) -> bool {
    matches!(
        exit,
        Exit::Refused(
            Refusal::Restart(Check::Local(Local::Ended))
                | Refusal::SingleReach(SingleReachCheck::Local(Local::Ended))
        )
    )
}

/// A start's one read of its role and its own entry ahead of its device claim: the cause for which the host
/// of `holder` holds no device, and `None` where it starts (FIRST-READ-DECIDES-NOTHING-ELSE). The read is
/// [`survey`]'s: one read of the volume record, then one of the shard record, inside an unwind boundary.
pub fn ahead<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    shard: Shard,
    holder: &Holder,
) -> Option<Unattached> {
    let read = contain(|| survey(client, shard, holder));
    if CycleEnd::of(&client.outcomes()).is_some() {
        return None;
    }
    match read {
        Ok(Ok((role, volume, _))) if volume.volume == holder.volume => {
            Unattached::of(role, &volume, holder.host)
        }
        _ => None,
    }
}

/// Holds a start that claimed no device while [`Unattached::of`] names a cause for its host
/// (WAIT-READS-ALONE). Once per view period it calls `period`, which returns once the period passed, reads
/// `stop` and reads its role and its own entry again. A read that names a cause keeps the wait, and so does
/// a read that fails on a usable client, which is made again a period later.
///
/// The wait ends with [`Exit::Stopped`] on a set `stop`, ahead of that period's read; with
/// [`Rerun::RoleChanged`] at the first read that names no cause, a live entry or a tenure over an entry that
/// is not ended, so the next incarnation's start claims its device; with [`Rerun::Records`] where a read
/// fails on a withdrawn client and at the first read behind which the client's tally names an end of its
/// store cycle, which the caller reads from that tally; and with [`Rerun::Unwound`] where a read unwinds.
pub fn wait<S: Store, L: WatermarkLog>(
    gate: &HostGate,
    (shard, holder): (Shard, &Holder),
    client: &mut Client<S, L>,
    stop: &AtomicBool,
    period: impl FnMut(),
) -> Exit {
    let judged = |read: Surveyed, client: &mut Client<S, L>| {
        if CycleEnd::of(&client.outcomes()).is_some() {
            return Some(Err(Exit::Rerun(Rerun::Records)));
        }
        match read {
            Ok((role, volume, _)) if Unattached::of(role, &volume, holder.host).is_none() => {
                Some(Err(Exit::Rerun(Rerun::RoleChanged)))
            }
            _ => None::<Result<Infallible, Exit>>,
        }
    };
    match wait_with(gate, (shard, holder), client, stop, period, judged) {
        Err(exit) => exit,
        Ok(never) => match never {},
    }
}

#[cfg(test)]
#[path = "unattached_tests.rs"]
mod tests;
