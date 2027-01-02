//! [`Fresh::resume`] completes a first acquisition whose process ended between its acknowledged bump and its
//! Acquire. The shard record then names this host owner of this volume at `E > 0` while the reservation is unheld,
//! and the restart sequence refuses `Unheld` (NO-HOLDER-HOLD in `failover::restart`).
//!
//! Invariants:
//!
//! - RESUME-UNFENCED: [`Fresh::resume`] issues its bump only after every term of `Fresh::admitted` passes. The
//!   shard record has shared reach, names this host owner of this active volume at `E > 0`, and has an empty
//!   checkpoint and an empty ancestry. `foreign` returns `false` for the volume record, and [`poll::resumed`]
//!   returns [`Verdict::Continue`] for the two records and the control plane's listing. The host-local record
//!   passes `bound_record`, which refuses a retained refusal. Page 0 of the shard's coverage holds a fence whose
//!   generation is below the shard record's, or a fence for which `seals` returns `true`. The resume's own Report
//!   shows an unheld reservation and either an empty registrant list or a single entry for the own pair. A term
//!   that refuses returns its [`Hold`] before every store write, Register and Acquire.
//! - NoEpochReuse: the session comes from the acknowledged success of the resume's own bump, an exact-version
//!   write against the shard record the admission read. A bump error ends the resume before Register and
//!   Acquire with `flip` `None`.
//! - NoWriteBeforeFB: the activation record's write and read-back carry the FB value that `Fenced::fresh` builds
//!   from the resume's own fresh Report.
//! - ENDED-GRANTS-NOTHING, INSTANCE-BOUND: the resume rereads the volume record after the fresh Report and before
//!   the activation write, the Confirm and every page fence. A record that names another shard, ends this host's
//!   entry, binds another instance or enrolls another pair refuses with `flip` `None`.
//! - LAYOUT-ADMITTED (`failover::restart`): that reread is held, ahead of each of those judgments and of the
//!   resume's look at the volume, to the layout of the volume record the admission read, by the restart's one
//!   comparison (`restart::keeps_layout`). The tenure binds the reread's layout, and a volume record keeps its
//!   layout under every write of the product, so a reread of another layout refuses `Check::Confirm` of
//!   `StoreError::Successor`, as the Confirm refuses a record that is no successor of the bumped one
//!   (CONFIRM-JUDGED in [`super`]): it requests the flip of the bumped tenure and retains the refusal, with no
//!   medium command and no page fenced. The
//!   turn-down leaves the resume the admitted layout and the record its bump committed. The marker holds each
//!   later start of this attachment at or before its local-record step while the local record stands. It does
//!   not hold a start of another attachment or host, which has the replaced record as its first read of the
//!   volume record and admits its layout by the floor.

use super::{Activated, Check, Device, Fresh, LocalRecords, Refusals, Refused, retained};
use crate::failover::attachments::ControlPlane;
use crate::failover::evidence::{Holding, NotSole, Registrant};
use crate::failover::poll::{self, Contradiction, Reads, Verdict, contradiction};
use crate::failover::reconcile::{foreign, seals};
use crate::failover::record::LocalRecord;
use crate::failover::records::{
    CoveragePage, CreationSource, Layout, Lineage, Reach, ShardRecord, VolumeRecord,
};
use crate::failover::restart::{
    Failed, Kept, Local, LocalSource, bound_record, enrolled, exhausted, keeps_layout, parse,
};
use crate::failover::retire::{Role, Trigger};
use crate::storage::page_coverage::{Fencing, Limits, well_formed};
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
    /// Page 0 holds a fence that is neither a session's nor a seal, or fails the form check of a coverage page. A page
    /// of the older page format that holds an entry or reads saturated, in a shard of more than one page, fails it:
    /// the keys it blocks lie where that format placed them, and the check places keys by the format this build
    /// writes.
    Malformed,
    /// Page 0 holds this fence, whose generation is the shard record's or a later one.
    Fenced(u64),
    Report(Failed),
    Unparsed(NotSole),
    Registrants,
    /// The Report shows one holder.
    Held,
}

impl Hold {
    pub(crate) fn rerun(self) -> Option<Check> {
        match self {
            Self::Page(StoreError::Absent | StoreError::Codec(_)) => None,
            Self::Records(error) | Self::Page(error) => Some(Check::Records(error)),
            Self::Poll(Verdict::Unobserved) => Some(Check::Unobserved),
            Self::Local(Local::Unreadable) => Some(Check::Local(Local::Unreadable)),
            Self::Report(failed) => Some(Check::Report(failed)),
            Self::Unparsed(refusal) if !refusal.observed() => Some(Check::NotSole(refusal)),
            Self::Held => Some(Check::Restart),
            _ => None,
        }
    }
}

struct Admitted {
    shard: Read<ShardRecord>,
    record: LocalRecord,
    registered: bool,
    /// The layout of the volume record the admission read, which the reread behind the bump is held to.
    layout: Layout,
}

impl Fresh {
    /// Precondition: `device` is started and ready and carries the host ID of this host's local record. When the
    /// restart sequence refuses `Unheld`, `device` satisfies the precondition.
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
        let mut kept = None;
        let result = self.acquire_resumed(client, local, device, admitted, &mut kept);
        if let Err(refused) = &result {
            refusals.record(refused, kept);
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
        let page_bytes = Fencing::page_bytes(record).map_err(|_| Hold::PageCap)?;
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
        self.unfenced(client, record, page_bytes)?;
        let registered = self.unheld(device, &stored)?;
        Ok(Admitted {
            shard,
            record: stored,
            registered,
            layout: held.layout,
        })
    }

    fn unfenced<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        record: &ShardRecord,
        page_bytes: usize,
    ) -> Result<(), Hold> {
        #[cfg(test)]
        if super::tests::resume::planted(super::tests::resume::Plant::NoPageCheck) {
            return Ok(());
        }
        let page = client
            .read::<CoveragePage>(Key::Page(self.shard, 0))
            .map_err(Hold::Page)?;
        let fence = page.value().fence;
        let seal = seals(fence, record.generation.get());
        if !seal && fence >> 32 >= record.generation.get() {
            return Err(Hold::Fenced(fence));
        }
        if !seal && !Session::is_activated(fence) {
            return Err(Hold::Malformed);
        }
        let limits = Limits {
            intervals: self.intervals,
            page_bytes,
        };
        if !well_formed(page.value(), 0, record.pages, limits) {
            return Err(Hold::Malformed);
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
        if matches!(report.holding(&self.bounds), Holding::One(_)) {
            return Err(Hold::Held);
        }
        let flagged = report.entries.iter().any(|entry| entry.holder);
        if flagged || !unheld_among_recorded(&report, &census, own, &self.bounds) {
            return Err(Hold::Registrants);
        }
        Ok(report.entries.iter().any(|entry| entry.pair == own))
    }

    /// The resume behind its admission. It leaves in `kept` the record the bump committed with the layout the
    /// admission read, once the bump is acknowledged.
    fn acquire_resumed<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        local: &mut impl LocalRecords,
        device: &mut impl Device,
        admitted: Admitted,
        kept: &mut Option<Kept>,
    ) -> Result<Activated, Refused> {
        let Admitted {
            shard,
            record,
            registered,
            layout,
        } = admitted;
        let own = record.pair();
        let bumped = client.bump(&shard).map_err(|error| Refused {
            check: Check::Bump(error),
            flip: None,
        })?;
        let committed = bumped.committed().clone();
        *kept = Some(Kept {
            record: *committed.value(),
            layout,
        });
        let session =
            Session::activate(bumped).expect("the admission refused an exhausted generation");
        let own_target = session.target();
        if !registered {
            device.register(own).map_err(|failed| Refused {
                check: Check::Register(failed),
                flip: Some(own_target),
            })?;
        }
        let fenced =
            self.boundary(device, own, own_target)
                .map_err(|refused| match &refused.check {
                    Check::Report(_) => Refused {
                        flip: None,
                        ..refused
                    },
                    Check::NotSole(refusal) if !refusal.observed() => Refused {
                        flip: None,
                        ..refused
                    },
                    _ => refused,
                })?;
        let volume = self
            .rebound(client, &record, committed.value(), &layout)
            .map_err(|refused| match refused.check {
                // LAYOUT-ADMITTED: the turn-down of the reread's layout asks for the flip of the bumped tenure
                // and is retained, as the Confirm's turn-down of a record that is no successor is.
                Check::Confirm(StoreError::Successor(_)) => {
                    let asked = Refused {
                        flip: Some(own_target),
                        ..refused
                    };
                    retained(local, &record, asked)
                }
                _ => refused,
            })?;
        self.look(device, &fenced, (volume.layout.units, &session))?;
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
        shard: &ShardRecord,
        admitted: &Layout,
    ) -> Result<VolumeRecord, Refused> {
        let quiet = |check| Refused { check, flip: None };
        let volume = client
            .read::<VolumeRecord>(Key::Volume(self.holder.volume))
            .map_err(|error| quiet(Check::Records(error)))?
            .into_value();
        keeps_layout(&volume, admitted)
            .map_err(|rule| quiet(Check::Confirm(StoreError::Successor(rule))))?;
        if foreign(&volume, self.shard) {
            return Err(quiet(Check::Volume(Trigger::VolumeState)));
        }
        if volume.ended(self.holder.host) {
            return Err(quiet(Check::Local(Local::Ended)));
        }
        match contradiction(Role::Active, None, None, &self.holder, shard, &volume) {
            None => {}
            Some(Contradiction::Retire(trigger)) => return Err(quiet(Check::Volume(trigger))),
            Some(Contradiction::Unnamed) => {
                return Err(quiet(Check::Volume(Trigger::VolumeState)));
            }
            Some(Contradiction::Ended) => return Err(quiet(Check::Local(Local::Ended))),
        }
        enrolled(&self.holder, &volume, record.pair())
            .map_err(|local| quiet(Check::Local(local)))?;
        Ok(volume)
    }
}
