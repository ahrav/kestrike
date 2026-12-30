//! The opening of a range that follows the volume's leading shard: the one path by which an owner thread of a split
//! volume reaches the fencing boundary of a range above the first. The holder of the controller ran a restart, a
//! takeover or a first acquisition on the leading shard before it lent the range, so this sequence registers,
//! acquires and preempts nothing.
//!
//! RANGE-GATE: the thread takes a Report on its own queue pair, then follows, and the medium opens behind both.
//!
//! - No follow stands ahead of the thread's own Report. The sequence takes that Report through its own `device`, and
//!   [`Client::follow_from_read`] takes the value that Report minted. A displaced host's Report is refused by the
//!   device or shows the successor, so that host writes nothing over the successor's follow.
//! - No read of the range stands ahead of the acknowledged follow. The value leaves the sequence inside the
//!   [`Restarted`] that the acknowledged follow's session builds, and every refusal drops it with the driver's
//!   medium gate shut. A follow of unknown outcome opens nothing, and nothing is adopted from what the record shows.
//!
//! A follower requests nothing: each refusal is the bare [`Check`], with no flip and no recovery target. The leading
//! shard's owner judges the same volume record and the same reservation.

use super::*;
use crate::failover::flip::FollowRefusal;
use crate::storage::store::Leading;

impl Restart<'_> {
    /// Opens `range`, whose record follows this restart's shard, under the leading tenure `leader`. `own` is the pair
    /// the controller's holder registered, and `device` is the calling thread's own driver of the range.
    ///
    /// The volume record names the leading shard, so the sequence judges it, and the Report, under the leading
    /// shard's record of the same view (HOLD-UNDER-NAMED-SHARD in [`flip`](crate::failover::flip)), by the rules of
    /// the restart's Report #2.
    ///
    /// # Errors
    ///
    /// The first failed [`Check`]: [`Check::Deposed`] where the leading shard's record left `leader`'s tenure or the
    /// range was followed under a later one, and [`Check::Bump`] for a follow with no acknowledged success.
    pub fn follow<S: Store, L: WatermarkLog, D: Device>(
        &self,
        client: &mut Client<S, L>,
        (range, leader): (Shard, &Leading),
        own: Pair,
        device: &mut D,
    ) -> Result<Restarted, Check> {
        let volume = client.read::<VolumeRecord>(Key::Volume(self.holder.volume));
        let mut volume = volume.map_err(Check::Records)?.into_value();
        let led = client.read::<ShardRecord>(Key::Shard(self.shard));
        let led = led.map_err(Check::Records)?.into_value();
        if !leader.tenure().names(&led) {
            return Err(Check::Deposed);
        }
        self.judge(&led, &volume, None)?;
        enrolled(&self.holder, &volume, own).map_err(Check::Local)?;
        let pin = (own, volume.pinned_attach(self.holder.host, own));
        #[cfg(test)]
        if tests::planted(tests::Plant::FollowBeforeReport) {
            let _ = client.follow_from_read(&Fenced::assumed_for(own), range, leader);
        }
        device.start().map_err(Check::Driver)?;
        device.ready().map_err(Check::Ready)?;
        device.set_host_id(own.exhid).map_err(Check::HostId)?;
        let blank = Registrant {
            cntlid: 0,
            holder: false,
            pair: own,
        };
        let mut entries = vec![blank; self.limits.registrants() as usize];
        let bytes = device.report().map_err(Check::SecondReport)?;
        let report = parse(self.limits, &bytes, &mut entries).map_err(Check::NotSole)?;
        let tenure = (&led, Target::of(&led));
        let holder = self.admit(client, &report, pin, &mut volume, tenure, Check::NotSole)?;
        if holder.is_some() {
            return Err(Check::RecordedHolder);
        }
        let recorded: Vec<Pair> = volume.admitted(report.entries).copied().collect();
        let fenced = Fenced::restarted(&report, own, &recorded, &self.bounds)
            .expect("admit accepted the Report under these admitted pairs");
        #[cfg(test)]
        if tests::planted(tests::Plant::ReadBeforeFollow) {
            device.reads_under(&fenced);
        }
        let followed = client
            .again(THROTTLE_HOLDS, |client| {
                client.follow_from_read(&fenced, range, leader)
            })
            .map_err(|error| match error {
                StoreError::Follow(FollowRefusal::Later(_) | FollowRefusal::Held) => Check::Deposed,
                error => Check::Bump(error),
            })?;
        let committed = followed.committed().clone();
        let session = Session::activate(followed).map_err(Check::Exhausted)?;
        let record = committed.value();
        if record.checkpoint.is_none() && !record.ancestry.as_slice().is_empty() {
            return Err(Check::SuffixOnly);
        }
        completable(record, &volume.layout)?;
        let opened = (session, fenced, recorded, pin.1);
        let opened = Restarted::complete(client, (&committed, &volume), opened, self.intervals)
            .map_err(Check::Coverage)?;
        if record.checkpoint.is_some() {
            return Ok(opened);
        }
        let read = client
            .again(THROTTLE_HOLDS, |client| close(client, &committed))
            .map_err(Check::Confirm)?;
        Ok(Restarted { read, ..opened })
    }
}

#[cfg(test)]
#[path = "restart_follow_tests.rs"]
pub(crate) mod tests;
