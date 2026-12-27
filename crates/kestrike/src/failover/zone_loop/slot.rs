//! The loop tracks census-slot progress and failures by shard and host.

use std::collections::{BTreeMap, BTreeSet};

use crate::failover::attachments::InstanceId;
use crate::failover::records::{Host, Reach, VolumeId, VolumeRecord};
use crate::failover::report::Health;
use crate::failover::retire::Target;
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::actuate::{Reason, Verdict};
use crate::failover::zone_loop::evidence::{HostEvidence, waits_on};
use crate::failover::zone_loop::observe::Observation;
use crate::failover::zone_loop::silent::owner_serves;
use crate::net::ownership::Shard;
use crate::storage::store::{Store, WatermarkLog};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Reached {
    Reserved,
    Recorded,
    Attached,
    Enrolled,
    Waits,
}

#[derive(Debug, Clone, Copy)]
struct Clock {
    host: Host,
    volume: VolumeId,
    attempt: (Option<Target>, Option<u32>),
    reached: Reached,
    since_us: u64,
    unready: bool,
    waited: bool,
}

type Failure = (u64, Reached, VolumeId, Option<InstanceId>);

#[derive(Debug, Clone, Default)]
pub struct Slots {
    clocks: BTreeMap<Shard, Clock>,
    failed: BTreeMap<(Shard, Host), Failure>,
}

impl Slots {
    pub(super) fn stepped(&mut self, shard: Shard, host: Host, verdict: Verdict) {
        use Reason::{Budget, Overrun, OwnerNotReady, Settling};
        if let Some(clock) = (self.clocks.get_mut(&shard)).filter(|clock| clock.host == host) {
            let enrolling = clock.reached < Reached::Enrolled;
            let settles = enrolling && verdict == Verdict::Wait(Settling);
            clock.waited |= settles || matches!(verdict, Verdict::Wait(Budget | Overrun));
            clock.unready &= verdict == Verdict::Wait(OwnerNotReady);
        }
    }

    pub(super) fn overran(&mut self) {
        for clock in self.clocks.values_mut() {
            clock.waited = true;
        }
    }

    pub(super) fn unit_waits(&mut self, shard: Shard) {
        if let Some(clock) = self.clocks.get_mut(&shard) {
            clock.waited = true;
        }
    }

    pub(super) fn owner_waits(&mut self, shard: Shard, host: Host) {
        if let Some(clock) = (self.clocks.get_mut(&shard)).filter(|clock| clock.host == host) {
            (clock.unready, clock.waited) = (true, true);
        }
    }

    pub(super) fn unready(&self, shard: Shard, host: Host) -> bool {
        let clock = self.clocks.get(&shard);
        clock.is_some_and(|clock| clock.host == host && clock.unready && !clock.waited)
    }

    pub(super) fn failed(&self, shard: Shard, host: Host) -> bool {
        self.failed.contains_key(&(shard, host))
    }

    #[cfg(test)]
    pub(crate) fn failing(volume: VolumeId, failed: &[(Shard, Host)]) -> Self {
        let failed = failed
            .iter()
            .map(|&slot| (slot, (0, Reached::Reserved, volume, None)));
        Self {
            clocks: BTreeMap::new(),
            failed: failed.collect(),
        }
    }
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    pub(super) fn slots(
        &mut self,
        observation: &Observation,
        now_us: u64,
    ) -> BTreeSet<(Shard, Host)> {
        let stuck_us = self.bounds.config().attach_stuck_us;
        let wait_us = self.bounds.standby_silent_us();
        let paused = match &observation.zone {
            Ok(view) => view.directory.zone_hold(),
            Err(_) => (self.directory.as_ref()).is_some_and(|directory| directory.zone_hold()),
        };
        let gap_us = match self.survey.times() {
            Some((_, _, last_us)) => now_us.saturating_sub(last_us),
            None => 0,
        };
        let requests = &self.requests;
        let reports = &self.reports;
        let Slots { clocks, failed } = &mut self.survey.slots;
        let stand = |clock: &mut Clock| {
            clock.since_us = clock.since_us.saturating_add(gap_us).min(now_us);
        };
        let mut stood = BTreeSet::new();
        for (&shard, clock) in clocks.iter_mut() {
            if std::mem::take(&mut clock.waited) || paused {
                stand(clock);
                stood.insert(shard);
            }
        }
        let out_us = stuck_us.saturating_mul(2);
        failed.retain(|_, (at_us, ..)| now_us.saturating_sub(*at_us) < out_us);
        let Ok(view) = &observation.zone else {
            return failed.keys().copied().collect();
        };
        let at = |shard: Shard| view.shards.binary_search_by_key(&shard, |held| held.shard);
        clocks.retain(|&shard, _| at(shard).is_ok());
        let report = |host: Host| {
            let at = (view.hosts).binary_search_by_key(&host, |seen| seen.entry.host);
            at.ok().and_then(|at| view.hosts[at].report.as_ref())
        };
        let unjudged = |host: Host| {
            let at = (view.hosts).binary_search_by_key(&host, |seen| seen.entry.host);
            let verdict = at.ok().map(|at| view.hosts[at].verdict);
            !matches!(verdict, Some(HostEvidence::Live | HostEvidence::Lost))
        };
        let read = |shard: Shard| at(shard).ok().map(|at| &view.shards[at].records);
        let instance = |host: Host| {
            let at = (view.hosts).binary_search_by_key(&host, |seen| seen.entry.host);
            at.ok().map(|at| view.hosts[at].entry.instance)
        };
        let shown = |volume: &VolumeRecord, host: Host| {
            let event = volume.live(host).and_then(|seq| volume.event(seq))?;
            let instance = event.instance.or_else(|| instance(host))?;
            let listing = view.listing(volume.volume)?;
            Some(listing.iter().any(|id| id == instance.as_str()))
        };
        failed.retain(|&(shard, host), (.., volume, of)| match read(shard) {
            Some(Ok(Some(held))) => {
                let waits = waits_on(report(host), shard, *volume);
                *volume == held.record.active
                    && *of == instance(host)
                    && (!waits || shown(&held.active, host) == Some(false))
            }
            Some(Ok(None) | Err(_)) => true,
            None => false,
        });
        let Ok(census) = &view.census else {
            return failed.keys().copied().collect();
        };
        for held in &view.shards {
            let Ok(records) = &held.records else {
                continue;
            };
            let slot = records.as_ref().and_then(|records| {
                let (record, volume) = (&records.record, &records.active);
                let host = census.slot(record.shard)?.host;
                let named = record.standby == Some(host) && volume.enrolled(host).is_some();
                // LISTED-STANDBY: an enrolled named standby takes a clock on a survey whose whole listing of the
                // active volume omits its instance, and keeps it through a survey that holds no listing.
                let unlisted = match shown(volume, host) {
                    Some(shown) => !shown,
                    None => clocks.contains_key(&record.shard),
                };
                let open = record.reach == Reach::Shared && volume.volume == record.active;
                let stands = !failed.contains_key(&(record.shard, host));
                let slot = open && host != record.owner && (!named || unlisted) && stands;
                slot.then_some((records, host))
            });
            let Some((records, host)) = slot else {
                clocks.remove(&held.shard);
                continue;
            };
            let (record, volume) = (&records.record, &records.active);
            let target = census.slot(record.shard).map(|entry| entry.target);
            let attempt = (target, volume.live(host));
            let shown = shown(volume, host);
            let reached = match volume.live(host) {
                None => Reached::Reserved,
                Some(_) if volume.enrolled(host).is_none() => match shown {
                    Some(true) => Reached::Attached,
                    _ => Reached::Recorded,
                },
                Some(_) if waits_on(report(host), record.shard, record.active) => Reached::Waits,
                Some(_) => Reached::Enrolled,
            };
            let kept = (clocks.get(&held.shard).copied())
                .filter(|clock| {
                    (clock.host, clock.volume, clock.attempt) == (host, record.active, attempt)
                })
                .filter(|clock| reached <= clock.reached);
            let sighted = kept.is_some_and(|clock| clock.reached == Reached::Attached);
            let enrolled = record.standby == Some(host) && volume.enrolled(host).is_some();
            if record.standby == Some(host) && reached != Reached::Attached && !sighted && !enrolled
            {
                clocks.remove(&held.shard);
                continue;
            }
            let mut clock = kept.unwrap_or(Clock {
                host,
                volume: record.active,
                attempt,
                reached,
                since_us: now_us,
                unready: false,
                waited: false,
            });
            let requested = (volume
                .live(host)
                .filter(|_| clock.reached < Reached::Attached))
            .and_then(|seq| requests.get(&(volume.volume, seq)));
            if let Some(requested) = requested {
                clock.since_us = clock.since_us.max(requested.last_us);
            }
            let owner = record.owner;
            if reached == Reached::Waits && shown != Some(false) && !enrolled {
                clock.since_us = now_us;
            }
            let short = clock.reached == Reached::Enrolled && record.standby.is_some() && !enrolled;
            let sick = report(owner).and_then(|report| report.host.health)
                == Some(Health::Unhealthy)
                && !owner_serves(records);
            let named = record.standby.and_then(report);
            let stands = match short {
                true => sick && !waits_on(named, record.shard, record.active),
                false => {
                    clock.reached != Reached::Enrolled
                        && volume.live(owner).is_some()
                        && unjudged(owner)
                }
            };
            if (stands || (enrolled && shown.is_none())) && !stood.contains(&held.shard) {
                stand(&mut clock);
            }
            let spoke_us = reports.taken_us(host).unwrap_or(0);
            let silent = short && spoke_us.saturating_sub(clock.since_us) > wait_us;
            if silent || now_us.saturating_sub(clock.since_us) > stuck_us {
                clocks.remove(&held.shard);
                failed.insert(
                    (held.shard, host),
                    (now_us, clock.reached, record.active, instance(host)),
                );
            } else {
                clocks.insert(held.shard, clock);
            }
        }
        failed.keys().copied().collect()
    }
}
