//! The zone's four acts that make the second host the named standby of a serving owner. The owner's process plays them
//! through the product's reconciler on the store that it holds open, since no other process can open that store meanwhile.
//!
//! Invariants:
//!
//! - ONE-A-TURN: a call of [`Acts::turned`] plays at most one act, so one serving turn waits for the store writes of one.
//! - FRESH-READS: each try of an act reads its records again. An act whose write lost its version to a write of the
//!   owner's lane is tried again at a later turn, and an act that had committed before is played again with no other
//!   effect than the write-back of the shard record.
//! - NO-LISTING: no act reads a listing of the provider. The second host is attached ahead of its attach record.

use super::super::authority;
use super::super::successor;
use crate::bind::OwnerLock;
use crate::failover::admission::AdmissionError;
use crate::failover::attachments::InstanceId;
use crate::failover::bounds::Bounds;
use crate::failover::poll::Holder;
use crate::failover::reconcile::{Binding, Reconciler, StandbyGate, enroll_standby};
use crate::failover::record::Binding as Bound;
use crate::failover::records::{ERA, Host, ShardRecord, StatedLimits, VolumeId};
use crate::failover::retire::Target;
use crate::failover::standbys::{Population, Slot, Zone};
use crate::storage::store::Key;

/// The four acts in their order.
pub(super) const ACTS: [&str; 4] = ["attach", "enroll", "reserve", "designate"];

/// How often one act is tried. A try fails only where another write of the store came between its read and its write, or
/// where the records refuse the act, and the owner's lane writes the store at most once in a few turns.
const TRIES: u32 = 16;

const ZONE: Zone = Zone(1);

/// The standby that the acts name: the second host over the volume that the owner's local record binds.
pub(super) fn standby(volume: &str, instance: &str) -> Option<Holder> {
    Some(Holder {
        volume: VolumeId::new(volume)?,
        host: successor::host(),
        instance: InstanceId::new(instance)?,
    })
}

/// How far the acts have come: `played` counts those that committed, and `tries` the tries of each.
pub(super) struct Acts {
    standby: Holder,
    limits: StatedLimits,
    bounds: Bounds,
    slot: Option<Slot>,
    played: usize,
    tries: [u32; ACTS.len()],
}

impl Acts {
    pub(super) fn of(standby: Holder, limits: StatedLimits, bounds: Bounds) -> Self {
        Self {
            standby,
            limits,
            bounds,
            slot: None,
            played: 0,
            tries: [0; ACTS.len()],
        }
    }

    pub(super) fn tries(&self) -> [u32; ACTS.len()] {
        self.tries
    }

    /// `turned` plays the next act over the store of `lock` and returns whether all four have committed.
    ///
    /// # Errors
    ///
    /// The act's name with its last refusal, once it was refused [`TRIES`] times.
    pub(super) fn turned(&mut self, lock: &OwnerLock) -> Result<bool, String> {
        let Some(act) = ACTS.get(self.played) else {
            return Ok(true);
        };
        self.tries[self.played] += 1;
        match self.play(act, lock) {
            Ok(()) => self.played += 1,
            Err(why) if self.tries[self.played] == TRIES => return Err(format!("{act}: {why}")),
            Err(_) => {}
        }
        Ok(self.played == ACTS.len())
    }

    fn play(&mut self, act: &str, lock: &OwnerLock) -> Result<(), String> {
        let (mut client, shard) = crate::soak::store::reconciler_client(lock)?;
        let (gate, holder) = (StandbyGate::qualified(), &self.standby);
        let (volume, host): (VolumeId, Host) = (holder.volume, holder.host);
        if act == "enroll" {
            // The second host persisted its record ahead of this act, in a step of its own. This process holds no copy
            // of it, and the enrollment reads the pair, the instance and the volume of what it is handed here.
            let persisted = |key| {
                let bound = Bound {
                    instance: holder.instance.as_str().to_owned(),
                    volume: volume.as_str().to_owned(),
                    attachment: String::new(),
                };
                let pair = successor::pair();
                let record = (pair.key == key).then(|| authority::record(bound, pair));
                record.ok_or(AdmissionError::Key)
            };
            let (stating, bounds) = ((holder, self.limits), &self.bounds);
            let enrolled = enroll_standby(&gate, shard, stating, bounds, &mut client, persisted);
            return enrolled.map(drop).map_err(|why| format!("{why:?}"));
        }
        let mut steps = Reconciler::new(client);
        let refused = |why| format!("{why:?}");
        match act {
            "attach" => {
                let binding = Binding {
                    instance: holder.instance,
                    unbound: &[],
                    listing: None,
                    stated: &[],
                };
                let recorded =
                    steps.record_standby(&gate, shard, volume, host, ERA, &self.bounds, &binding);
                recorded.map(drop).map_err(refused)
            }
            "reserve" => {
                let record = steps.read::<ShardRecord>(Key::Shard(shard));
                let target = record.map(|record| Target::of(record.value()));
                let target = target.map_err(|why| format!("{why:?}"))?;
                let slot = steps.reserve(
                    &gate,
                    &Population { cap: 1 },
                    &self.bounds,
                    ZONE,
                    shard,
                    target,
                    &crate::failover::standbys::tests::roomy(host),
                    |_| None,
                    |_, _, _| false,
                );
                self.slot = Some(slot.map_err(refused)?);
                Ok(())
            }
            _ => {
                let slot = (self.slot.as_ref()).ok_or("no reserved slot")?;
                let designated = steps.designate(&gate, slot, volume);
                designated.map(drop).map_err(refused)
            }
        }
    }
}
