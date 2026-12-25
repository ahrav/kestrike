//! [`Fresh::resume`] completes a first acquisition whose process ended between its acknowledged bump and its
//! Acquire. The shard record then names this host owner of this volume at `E > 0` while the reservation is unheld,
//! and the restart sequence refuses `Unheld` (NO-HOLDER-HOLD in `failover::restart`).
//!
//! Invariants:
//!
//! - RESUME-UNFENCED: [`Fresh::resume`] issues its bump only after every term of `Fresh::admitted` passes, in
//!   this order. The shard record has shared reach, names this host owner of this active volume at `E > 0`, and
//!   has an empty checkpoint and an empty ancestry. The volume record names this shard or leaves its shard unset,
//!   and [`poll::resumed`] returns [`Verdict::Continue`] for the two records and the control plane's listing. The
//!   host-local record passes `bound_record`, which refuses a retained refusal. Page 0 of the shard's coverage
//!   holds a fence whose generation is below the shard record's. The resume's own Report shows an unheld
//!   reservation and either an empty registrant list or a single entry for the own pair. A term that refuses
//!   returns its [`Hold`] before every store write, Register and Acquire, and the caller's restart refusal
//!   stands.
//! - NoEpochReuse: the session comes from the acknowledged success of the resume's own bump, an exact-version
//!   write against the shard record the admission read. A bump error ends the resume before Register and
//!   Acquire with `flip` `None`.
//! - NoWriteBeforeFB: the activation record's write and read-back carry the FB value that `Fenced::fresh` builds
//!   from the resume's own fresh Report.
//! - ENDED-GRANTS-NOTHING, INSTANCE-BOUND: the resume rereads the volume record after the fresh Report and before
//!   the activation write, the Confirm and every page fence. A record that names another shard, ends this host's
//!   entry, binds another instance or enrolls another pair refuses with `flip` `None`.
//! - RetainedRefusal: after its bump the resume refuses as [`Fresh::run`] does, and a refusal from the activation
//!   write onward that requests a flip calls [`LocalRecords::retain_refusal`].

use super::{Activated, Check, Device, Fresh, LocalRecords, Refusals, Refused};
use crate::failover::attachments::ControlPlane;
use crate::failover::evidence::{NotSole, Registrant};
use crate::failover::poll::{self, Reads, Verdict};
use crate::failover::reconcile::foreign;
use crate::failover::record::LocalRecord;
use crate::failover::records::{
    CoveragePage, CreationSource, Lineage, Reach, ShardRecord, VolumeRecord,
};
use crate::failover::restart::{
    Failed, Local, LocalSource, bound_record, enrolled, exhausted, parse,
};
use crate::failover::retire::{Target, Trigger};
use crate::storage::page_coverage::Fencing;
use crate::storage::store::{Client, Key, Read, Store, StoreError, WatermarkLog};
use crate::storage::{Session, SessionRefusal, unheld_among_recorded};

/// The admission term that refused a resume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Hold {
    Records(StoreError),
    Reach(Reach),
    /// The shard record names another owner, another active volume or `E = 0`.
    Tenure,
    /// The shard record names a checkpoint or a suffix.
    Served,
    Exhausted(SessionRefusal),
    PageCap,
    /// The volume record names another shard.
    Foreign,
    Poll(Verdict),
    /// The volume record's creation source differs from `Provisioned`, or its lineage from `None`.
    Origin,
    Local(Local),
    Page(StoreError),
    /// Page 0 holds this fence, whose generation is the shard record's or a later one.
    Fenced(u64),
    Report(Failed),
    Unparsed(NotSole),
    /// The Report shows a holder, a second record of the own host ID or a registrant other than the own pair.
    Registrants,
}

struct Admitted {
    shard: Read<ShardRecord>,
    record: LocalRecord,
    registered: bool,
}

impl Fresh {
    /// Precondition: `device` is started and ready and carries the host ID of this host's local record, as a
    /// restart leaves it when it refuses `Unheld` at its Report #1.
    pub(crate) fn resume<S, L, R>(
        &self,
        client: &mut Client<S, L>,
        plane: &mut impl ControlPlane,
        local: &mut R,
        device: &mut impl Device,
        refusals: &mut Refusals,
    ) -> Result<Result<Activated, Refused>, Hold>
    where
        S: Store,
        L: WatermarkLog,
        R: LocalRecords + LocalSource,
    {
        let admitted = self.admitted(client, plane, &*local, device)?;
        let result = self.acquire_resumed(client, local, device, admitted);
        if let Err(refused) = &result {
            refusals.record(refused);
        }
        Ok(result)
    }

    fn admitted<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        plane: &mut impl ControlPlane,
        local: &impl LocalSource,
        device: &mut impl Device,
    ) -> Result<Admitted, Hold> {
        let volume = client
            .read::<VolumeRecord>(Key::Volume(self.holder.volume))
            .map_err(Hold::Records)?;
        let shard = client
            .read::<ShardRecord>(Key::Shard(self.shard))
            .map_err(Hold::Records)?;
        let record = shard.value();
        if record.reach != Reach::Shared {
            return Err(Hold::Reach(record.reach));
        }
        let named = record.active == self.holder.volume && record.owner == self.holder.host;
        if !named || record.attempts == 0 {
            return Err(Hold::Tenure);
        }
        if record.checkpoint.is_some() || !record.ancestry.as_slice().is_empty() {
            return Err(Hold::Served);
        }
        exhausted(record).map_err(Hold::Exhausted)?;
        if Fencing::page_bytes(record).is_err() {
            return Err(Hold::PageCap);
        }
        let held = volume.value();
        if foreign(held, self.shard) {
            return Err(Hold::Foreign);
        }
        let listed = plane.attachments(&self.holder.volume).ok();
        let reads = Reads {
            shard: Some(record),
            volume: Some(held),
            listed: listed.as_deref(),
            peers: &[],
        };
        match poll::resumed(&self.holder, &reads) {
            Verdict::Continue => {}
            verdict => return Err(Hold::Poll(verdict)),
        }
        if held.source != CreationSource::Provisioned || held.lineage != Lineage::None {
            return Err(Hold::Origin);
        }
        let stored = bound_record(&self.holder, local, held).map_err(Hold::Local)?;
        self.unfenced(client, record)?;
        let registered = self.unheld(device, &stored)?;
        Ok(Admitted {
            shard,
            record: stored,
            registered,
        })
    }

    fn unfenced<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        record: &ShardRecord,
    ) -> Result<(), Hold> {
        #[cfg(test)]
        if super::tests::resume::planted(super::tests::resume::Plant::NoPageCheck) {
            return Ok(());
        }
        let page = client
            .read::<CoveragePage>(Key::Page(self.shard, 0))
            .map_err(Hold::Page)?;
        let fence = page.value().fence;
        if fence >> 32 >= record.generation.get() {
            return Err(Hold::Fenced(fence));
        }
        Ok(())
    }

    fn unheld(&self, device: &mut impl Device, stored: &LocalRecord) -> Result<bool, Hold> {
        let own = stored.pair();
        let bytes = device.report().map_err(Hold::Report)?;
        let mut entries = vec![
            Registrant {
                cntlid: 0,
                holder: false,
                pair: own,
            };
            self.limits.registrants() as usize
        ];
        let report = parse(self.limits, &bytes, &mut entries).map_err(Hold::Unparsed)?;
        let census = report.census(own, |_| false);
        if !unheld_among_recorded(&report, &census, own, &self.bounds) {
            return Err(Hold::Registrants);
        }
        Ok(report.entries.iter().any(|entry| entry.pair == own))
    }

    fn acquire_resumed<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        local: &mut impl LocalRecords,
        device: &mut impl Device,
        admitted: Admitted,
    ) -> Result<Activated, Refused> {
        let Admitted {
            shard,
            record,
            registered,
        } = admitted;
        let read = Target::of(shard.value());
        let own = record.pair();
        let bumped = client.bump(&shard).map_err(|error| Refused {
            check: Check::Bump(error),
            flip: None,
        })?;
        let own_target = Target {
            attempts: read.attempts + 1,
            ..read
        };
        let committed = bumped.committed().clone();
        let session =
            Session::activate(bumped).expect("the admission refused an exhausted generation");
        if !registered {
            device.register(own).map_err(|failed| Refused {
                check: Check::Register(failed),
                flip: Some(own_target),
            })?;
        }
        let fenced = self.boundary(device, own, own_target)?;
        let volume = self.rebound(client, &record)?;
        let tenure = (&session, own_target, &committed);
        let fencing = self.served(client, local, device, &fenced, tenure, &record)?;
        Ok(Activated::of(
            session,
            fenced,
            fencing,
            &volume,
            self.holder.host,
        ))
    }

    fn rebound<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        record: &LocalRecord,
    ) -> Result<VolumeRecord, Refused> {
        let quiet = |check| Refused { check, flip: None };
        let volume = client
            .read::<VolumeRecord>(Key::Volume(self.holder.volume))
            .map_err(|error| quiet(Check::Records(error)))?
            .into_value();
        if foreign(&volume, self.shard) {
            return Err(quiet(Check::Volume(Trigger::VolumeState)));
        }
        if volume.ended(self.holder.host) {
            return Err(quiet(Check::Local(Local::Ended)));
        }
        enrolled(&self.holder, &volume, record.pair())
            .map_err(|local| quiet(Check::Local(local)))?;
        Ok(volume)
    }
}
