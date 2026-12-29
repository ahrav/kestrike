//! The loop tracks census-slot progress and failures by shard and host.
//!
//! - MOVE-BOUND: [`ZoneLoop::slots`] counts a move when the observed owner differs from the shard's last observed
//!   owner, and marks both owners in `Slots::passed`.
//!   Move counting starts at zero on a shard's first observation and resets to zero when its active volume changes.
//!   Either a served tenure ([`served`]) or a survey at least [`MOVE_WINDOW_US`] after the last move resets the
//!   count.
//!   `settle` clears the marks of a shard whose count is zero.
//!   `settle` retains a `Slots::passed` entry while either its timed failure or its mark persists.
//!   A shard whose count reaches [`MOVES_MAX`] is unserved until a served tenure, a new active volume or an admitted
//!   directory that omits the shard.
//!   `Slots::retain_walks` drops the move count of a shard that an admitted directory omits.
//! - SLOT-HOLD: `Clock::withheld` is true while the plan withholds every step of the slot. `Plan::withholds` maps a
//!   shard to `true` when its row reads `Blocker::MoveBound` or the plan discards its slot's attach step for a
//!   waiting unit. It maps each other shard whose records the plan read to `false` when the shard's count is below
//!   [`MOVES_MAX`] or its row serves a fresh need. `ZoneLoop::survey` writes each mapped value into the shard's
//!   clock. A shard outside `Plan::withholds` retains its `Clock::withheld` value. While the flag is true, the
//!   clock excludes each survey gap, and `ZoneLoop::stuck` excludes the same gap from the request, sighting and
//!   listing clocks of the slot host's live attach.

use std::collections::{BTreeMap, BTreeSet};

use crate::failover::attachments::InstanceId;
use crate::failover::records::{Host, Reach, VolumeId, VolumeRecord};
use crate::failover::report::{Health, Phase};
use crate::failover::retire::Target;
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::actuate::{Reason, Verdict};
use crate::failover::zone_loop::evidence::{HostEvidence, waits_on};
use crate::failover::zone_loop::observe::{HostView, Observation, ShardRecords, ZoneView};
use crate::failover::zone_loop::plan::{Short, reaches, refuses, short_of_service};
use crate::failover::zone_loop::silent::{UNHEALTHY_REPORTS, owner_serves};
use crate::failover::zone_loop::status::Moved;
use crate::net::ownership::Shard;
use crate::storage::store::{Store, WatermarkLog};

pub(crate) const MOVES_MAX: u32 = 2;
pub(crate) const MOVE_WINDOW_US: u64 = 3_600_000_000;

#[cfg(test)]
thread_local! {
    /// When `UNCOUNTED` is true, a changed owner adds zero to the shard's count.
    pub(crate) static UNCOUNTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// When `STALE_SERVES` is true, `served` reads the owner's report as fresh.
    pub(crate) static STALE_SERVES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// When `UNSHOWN` is true, `short` returns `None` for every owner.
    pub(crate) static UNSHOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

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
    attempt: (Target, Option<u32>),
    reached: Reached,
    since_us: u64,
    unready: bool,
    waited: bool,
    withheld: bool,
    /// An `Attach` step's volume read has restarted this entry's clock.
    read: bool,
}

type Failure = (u64, VolumeId, Option<InstanceId>);

#[derive(Debug, Clone, Copy, Default)]
struct Passed {
    timed: Option<Failure>,
    out: bool,
    owned: bool,
}

#[derive(Debug, Clone, Copy)]
struct Walk {
    owner: Host,
    volume: VolumeId,
    count: u32,
    last_us: u64,
    unserved: bool,
    taken: bool,
    short: Option<Short>,
}

#[derive(Debug, Clone, Default)]
pub struct Slots {
    clocks: BTreeMap<Shard, Clock>,
    passed: BTreeMap<(Shard, Host), Passed>,
    walks: BTreeMap<Shard, Walk>,
    doubted: BTreeSet<Shard>,
    paused: BTreeSet<Shard>,
}

impl Slots {
    pub(super) fn stepped(&mut self, shard: Shard, host: Host, verdict: Verdict) {
        use Reason::{Budget, Overrun, Settling};
        if let Some(clock) = (self.clocks.get_mut(&shard)).filter(|clock| clock.host == host) {
            let enrolling = clock.reached < Reached::Enrolled;
            let settles = enrolling && verdict == Verdict::Wait(Settling);
            clock.waited |= settles || matches!(verdict, Verdict::Wait(Budget | Overrun));
        }
    }

    pub(super) fn owner_ready(&mut self, shard: Shard, host: Host) {
        if let Some(clock) = (self.clocks.get_mut(&shard)).filter(|clock| clock.host == host) {
            clock.unready = false;
        }
    }

    /// LISTED-STANDBY: an `Attach` step's own read of the volume showed `host`'s instance attached at `now_us`,
    /// so the clock of `host`'s slot counts from that read.
    pub(super) fn attached(&mut self, shard: Shard, host: Host, named: bool, now_us: u64) {
        if let Some(clock) = (self.clocks.get_mut(&shard)).filter(|clock| clock.host == host) {
            if (named && clock.reached >= Reached::Enrolled) || !clock.read {
                clock.since_us = clock.since_us.max(now_us);
            }
            clock.read = true;
        }
        if let Some(passed) = self.passed.get_mut(&(shard, host)) {
            (passed.timed, passed.out) = (None, false);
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

    pub(super) fn pause(&mut self, doubted: BTreeSet<Shard>, paused: BTreeSet<Shard>) {
        (self.doubted, self.paused) = (doubted, paused);
    }

    pub(super) fn doubted(&self, shard: Shard) -> bool {
        self.doubted.contains(&shard)
    }

    /// A slot's failure stands while its age is below `out_us`.
    pub(super) fn expire(&mut self, now_us: u64, out_us: u64) {
        for passed in self.passed.values_mut() {
            let age_us = |&(at_us, ..): &Failure| now_us.saturating_sub(at_us);
            passed.out &= (passed.timed.as_ref()).is_some_and(|failure| age_us(failure) < out_us);
            // When `MOVE_WINDOW_US` exceeds `out_us`, `passed.timed` retains the failure after `passed.out` clears,
            // until its age reaches `MOVE_WINDOW_US`.
            let ranks = |failure: &Failure| age_us(failure) < out_us.max(MOVE_WINDOW_US);
            passed.timed = passed.timed.filter(ranks);
        }
    }

    pub(super) fn owner_waits(&mut self, shard: Shard, host: Host) {
        if let Some(clock) = (self.clocks.get_mut(&shard)).filter(|clock| clock.host == host) {
            (clock.unready, clock.waited) = (true, true);
        }
    }

    pub(super) fn withhold(&mut self, shard: Shard, withheld: bool) {
        if let Some(clock) = self.clocks.get_mut(&shard) {
            clock.withheld = withheld;
        }
    }

    pub(super) fn withheld_attaches(&self) -> impl Iterator<Item = (VolumeId, u32)> + '_ {
        let held =
            |(shard, clock): &(&Shard, &Clock)| clock.withheld || self.paused.contains(shard);
        let withheld = self.clocks.iter().filter(held);
        withheld.filter_map(|(_, clock)| Some((clock.volume, clock.attempt.1?)))
    }

    pub(super) fn paused_attaches(&self) -> impl Iterator<Item = (VolumeId, u32)> + '_ {
        let paused = (self.clocks.iter()).filter(|(shard, _)| self.paused.contains(shard));
        paused.filter_map(|(_, clock)| Some((clock.volume, clock.attempt.1?)))
    }

    pub(super) fn unready(&self, shard: Shard, host: Host) -> bool {
        let clock = self.clocks.get(&shard);
        clock.is_some_and(|clock| clock.host == host && clock.unready)
    }

    pub(super) fn failed(&self, shard: Shard, host: Host) -> bool {
        let passed = self.passed.get(&(shard, host));
        passed.is_some_and(|passed| passed.out)
    }

    pub(super) fn failed_us(&self, shard: Shard, host: Host) -> Option<u64> {
        let passed = self.passed.get(&(shard, host))?;
        passed.timed.map(|(at_us, ..)| at_us)
    }

    pub(super) fn owned(&self, shard: Shard, host: Host) -> bool {
        let passed = self.passed.get(&(shard, host));
        passed.is_some_and(|passed| passed.owned)
    }

    pub(super) fn short(&self, shard: Shard) -> bool {
        let walk = self.walks.get(&shard);
        walk.is_some_and(|walk| walk.count > 0 && walk.short.is_some())
    }

    pub(super) fn bound(&self, shard: Shard) -> bool {
        let walk = self.walks.get(&shard);
        walk.is_some_and(|walk| walk.count >= MOVES_MAX)
    }

    pub(super) fn moved(&self, shard: Shard) -> Option<Moved> {
        let walk = self.walks.get(&shard).filter(|walk| walk.unserved)?;
        Some(Moved {
            count: walk.count,
            last_us: walk.last_us,
        })
    }

    pub(super) fn retain_walks(&mut self, listed: impl Fn(Shard) -> bool) {
        self.walks.retain(|&shard, _| listed(shard));
    }

    #[cfg(test)]
    pub(crate) fn failing(volume: VolumeId, failed: &[(Shard, Host)]) -> Self {
        let timed = Some((0, volume, None));
        let passed = failed.iter().map(|&slot| {
            let (out, owned) = (true, false);
            (slot, Passed { timed, out, owned })
        });
        Self {
            clocks: BTreeMap::new(),
            passed: passed.collect(),
            walks: BTreeMap::new(),
            doubted: BTreeSet::new(),
            paused: BTreeSet::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn failed_at(
        mut self,
        slot: (Shard, Host),
        volume: VolumeId,
        at_us: u64,
        out: bool,
    ) -> Self {
        let passed = self.passed.entry(slot).or_default();
        (passed.timed, passed.out) = (Some((at_us, volume, None)), out);
        self
    }

    #[cfg(test)]
    pub(crate) fn moved_to(
        (shard, volume): (Shard, VolumeId),
        count: u32,
        owners: &[Host],
    ) -> Self {
        let (timed, out, owned) = (None, false, true);
        let marked = owners
            .iter()
            .map(|&host| ((shard, host), Passed { timed, out, owned }));
        let walk = owners.last().map(|&owner| Walk {
            owner,
            volume,
            count,
            last_us: 0,
            unserved: count >= MOVES_MAX,
            taken: false,
            short: None,
        });
        Self {
            clocks: BTreeMap::new(),
            passed: marked.collect(),
            walks: walk.map(|walk| (shard, walk)).into_iter().collect(),
            doubted: BTreeSet::new(),
            paused: BTreeSet::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn shown_short(mut self, shard: Shard) -> Self {
        if let Some(walk) = self.walks.get_mut(&shard) {
            (walk.taken, walk.short, walk.unserved) = (true, Some(Short::Held), true);
        }
        self
    }
}

fn seen(view: &ZoneView, host: Host) -> Option<&HostView> {
    let at = (view.hosts).binary_search_by_key(&host, |seen| seen.entry.host);
    at.ok().map(|at| &view.hosts[at])
}

fn fresh(view: &ZoneView, host: Host, fresh_us: u64) -> Option<&HostView> {
    let seen = seen(view, host)?;
    (seen.advanced_us.is_some() && seen.held_us <= fresh_us).then_some(seen)
}

fn unjudged(view: &ZoneView, host: Host) -> bool {
    let verdict = seen(view, host).map(|seen| seen.verdict);
    !matches!(verdict, Some(HostEvidence::Live | HostEvidence::Lost))
}

fn shown(view: &ZoneView, volume: &VolumeRecord, host: Host) -> Option<bool> {
    let event = volume.live(host).and_then(|seq| volume.event(seq))?;
    let listed = || seen(view, host).map(|seen| seen.entry.instance);
    let instance = event.instance.or_else(listed)?;
    let listing = view.listing(volume.volume)?;
    Some(listing.iter().any(|id| id == instance.as_str()))
}

fn served(view: &ZoneView, records: &ShardRecords, fresh_us: u64) -> bool {
    let owner = records.record.owner;
    let fresh = fresh(view, owner, fresh_us).is_some();
    #[cfg(test)]
    let fresh = fresh || STALE_SERVES.get();
    let mut entries = records.entries.iter();
    fresh && entries.any(|(host, entry)| *host == owner && entry.phase == Some(Phase::Serving))
}

fn short(view: &ZoneView, records: &ShardRecords, fresh_us: u64) -> Option<Short> {
    #[cfg(test)]
    if UNSHOWN.get() {
        return None;
    }
    let record = &records.record;
    let live =
        fresh(view, record.owner, fresh_us).filter(|seen| seen.verdict == HostEvidence::Live);
    let report = live.and_then(|seen| seen.report.as_ref());
    let entries = report.into_iter().flat_map(|report| report.entries.iter());
    let mut own =
        entries.filter(|entry| (entry.shard, entry.volume) == (record.shard, record.active));
    own.find_map(short_of_service)
}

fn settle(
    passed: &mut BTreeMap<(Shard, Host), Passed>,
    walks: &BTreeMap<Shard, Walk>,
    stands: impl Fn((Shard, Host), &Failure) -> bool,
) {
    passed.retain(|&slot, passed| {
        passed.timed = passed.timed.filter(|failure| stands(slot, failure));
        passed.out &= passed.timed.is_some();
        passed.owned &= walks.get(&slot.0).is_some_and(|walk| walk.count > 0);
        passed.timed.is_some() || passed.owned
    });
}

fn timed(passed: &BTreeMap<(Shard, Host), Passed>) -> BTreeSet<(Shard, Host)> {
    let timed = passed.iter().filter(|(_, passed)| passed.out);
    timed.map(|(&slot, _)| slot).collect()
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    pub(super) fn settle_slots(&mut self, observation: &Observation, now_us: u64) {
        let config = self.bounds.config();
        let fresh_us = self.bounds.fresh_us();
        // LISTED-STANDBY: `unlisted_standby` measures the takeover's bound from a slot's failure, so the failure
        // stands two ticks past that bound and a survey past the bound reads it.
        let past_us = (self.bounds.takeover_us()).saturating_add(config.tick_us.saturating_mul(2));
        let out_us = config.attach_stuck_us.saturating_mul(2).max(past_us);
        self.survey.slots.expire(now_us, out_us);
        let Slots { passed, walks, .. } = &mut self.survey.slots;
        for walk in walks.values_mut() {
            if now_us.saturating_sub(walk.last_us) >= MOVE_WINDOW_US {
                walk.count = 0;
            }
        }
        settle(passed, walks, |_, _| true);
        let Ok(view) = &observation.zone else {
            return;
        };
        for held in &view.shards {
            let Ok(Some(records)) = &held.records else {
                continue;
            };
            let (owner, volume) = (records.record.owner, records.record.active);
            let first = Walk {
                owner,
                volume,
                count: 0,
                last_us: now_us,
                unserved: false,
                taken: false,
                short: None,
            };
            let seen = walks.entry(held.shard).or_insert(first);
            if seen.volume != volume {
                *seen = first;
            }
            if seen.owner != owner {
                for host in [seen.owner, owner] {
                    passed.entry((held.shard, host)).or_default().owned = true;
                }
                seen.taken = records.active.marked(seen.owner).is_some();
                (seen.owner, seen.last_us, seen.short) = (owner, now_us, None);
                #[cfg(test)]
                let counted = u32::from(!UNCOUNTED.get());
                #[cfg(not(test))]
                let counted = 1;
                seen.count = seen.count.saturating_add(counted);
            }
            if served(view, records, fresh_us) {
                (seen.count, seen.unserved, seen.short) = (0, false, None);
            }
            let behind = seen.taken && seen.count > 0;
            let shows = (behind.then(|| short(view, records, fresh_us))).flatten();
            seen.short = match (seen.short, shows) {
                (Some(Short::Held), _) | (_, None) => seen.short,
                (_, Some(Short::Refused)) => None,
                (_, shows) => shows,
            };
            seen.unserved |= seen.count >= MOVES_MAX || shows.is_some();
        }
        settle(passed, walks, |(shard, host), (.., volume, of)| {
            let at = view.shards.binary_search_by_key(&shard, |held| held.shard);
            match at.ok().map(|at| &view.shards[at].records) {
                Some(Ok(Some(held))) => {
                    let host_view = seen(view, host);
                    let report = host_view.and_then(|seen| seen.report.as_ref());
                    let waits = waits_on(report, shard, *volume) && !unjudged(view, host);
                    *volume == held.record.active
                        && *of == host_view.map(|seen| seen.entry.instance)
                        && (!waits || shown(view, &held.active, host) == Some(false))
                }
                Some(Ok(None) | Err(_)) => true,
                None => false,
            }
        });
    }

    pub(super) fn slots(
        &mut self,
        observation: &Observation,
        now_us: u64,
    ) -> BTreeSet<(Shard, Host)> {
        self.settle_slots(observation, now_us);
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
        let Slots {
            clocks,
            passed,
            paused: silenced,
            ..
        } = &mut self.survey.slots;
        let stand = |clock: &mut Clock| {
            clock.since_us = clock.since_us.saturating_add(gap_us).min(now_us);
        };
        let unread = |shard: Shard| match &observation.zone {
            Ok(view) => {
                let at = view.shards.binary_search_by_key(&shard, |held| held.shard);
                view.census.is_err() || at.is_ok_and(|at| view.shards[at].records.is_err())
            }
            Err(_) => true,
        };
        let mut stood = BTreeSet::new();
        for (&shard, clock) in clocks.iter_mut() {
            let waited = std::mem::take(&mut clock.waited) | silenced.contains(&shard);
            if waited || clock.withheld || paused || unread(shard) {
                stand(clock);
                stood.insert(shard);
            }
        }
        let Ok(view) = &observation.zone else {
            return timed(passed);
        };
        let at = |shard: Shard| view.shards.binary_search_by_key(&shard, |held| held.shard);
        clocks.retain(|&shard, _| at(shard).is_ok());
        let report = |host: Host| seen(view, host).and_then(|seen| seen.report.as_ref());
        let verdict = |host: Host| seen(view, host).map(|seen| seen.verdict);
        let unjudged = |host: Host| unjudged(view, host);
        let instance = |host: Host| seen(view, host).map(|seen| seen.entry.instance);
        let shown = |volume: &VolumeRecord, host: Host| shown(view, volume, host);
        let Ok(census) = &view.census else {
            return timed(passed);
        };
        for held in &view.shards {
            let Ok(records) = &held.records else {
                continue;
            };
            let slot = records.as_ref().and_then(|records| {
                let (record, volume) = (&records.record, &records.active);
                let entry = census.slot(record.shard)?;
                let host = entry.host;
                let named = record.standby == Some(host) && volume.enrolled(host).is_some();
                // LISTED-STANDBY: an enrolled named standby takes a clock on a survey whose whole listing of the
                // active volume omits its instance, and keeps it through a survey that holds no listing.
                let unlisted = match shown(volume, host) {
                    Some(shown) => !shown,
                    None => (clocks.get(&record.shard))
                        .is_some_and(|clock| clock.reached >= Reached::Enrolled),
                };
                let open = record.reach == Reach::Shared && volume.volume == record.active;
                let stands = !(passed.get(&(record.shard, host))).is_some_and(|passed| passed.out);
                let slot = open && host != record.owner && (!named || unlisted) && stands;
                slot.then_some((records, host, entry.target))
            });
            let Some((records, host, target)) = slot else {
                clocks.remove(&held.shard);
                continue;
            };
            let (record, volume) = (&records.record, &records.active);
            let attempt = (target, volume.live(host));
            let shown = shown(volume, host);
            let reached = match volume.live(host) {
                None => Reached::Reserved,
                Some(_) if volume.enrolled(host).is_none() => match shown {
                    Some(true) => Reached::Attached,
                    _ => Reached::Recorded,
                },
                Some(_)
                    if waits_on(report(host), record.shard, record.active) && !unjudged(host) =>
                {
                    Reached::Waits
                }
                Some(_) => Reached::Enrolled,
            };
            let kept = (clocks.get(&held.shard).copied()).filter(|clock| {
                let (reserved, live) = clock.attempt;
                (clock.host, clock.volume, live) == (host, record.active, attempt.1)
                    && reaches(reserved, target)
            });
            let read = kept.is_some_and(|clock| clock.read);
            let kept = kept.filter(|clock| reached <= clock.reached);
            let sighted = kept.is_some_and(|clock| clock.reached == Reached::Attached);
            let enrolled = record.standby == Some(host) && volume.enrolled(host).is_some();
            let bare = record.standby == Some(host)
                && reached != Reached::Attached
                && !sighted
                && !enrolled;
            let mut clock = kept.unwrap_or(Clock {
                host,
                volume: record.active,
                attempt,
                reached,
                since_us: now_us,
                unready: false,
                waited: false,
                withheld: false,
                read,
            });
            clock.attempt = attempt;
            if bare {
                clock.since_us = now_us;
                clocks.insert(held.shard, clock);
                continue;
            }
            let requested = (volume
                .live(host)
                .filter(|_| clock.reached < Reached::Attached))
            .and_then(|seq| requests.get(&(volume.volume, seq)));
            if let Some(requested) = requested {
                clock.since_us = clock.since_us.max(requested.last_us);
            }
            let owner = record.owner;
            if reached == Reached::Waits && shown != Some(false) && !enrolled && !unjudged(host) {
                clock.since_us = now_us;
            }
            let short = clock.reached == Reached::Enrolled && record.standby.is_some() && !enrolled;
            let sick = report(owner).and_then(|report| report.host.health)
                == Some(Health::Unhealthy)
                && !owner_serves(records);
            let named = record.standby.and_then(report);
            let judged = record.standby.is_some_and(|standby| {
                refuses(named.map(|report| report.as_ref()), record)
                    || reports.unhealthy(standby) >= UNHEALTHY_REPORTS
                    || verdict(standby) == Some(HostEvidence::Lost)
                    || volume.live(standby).is_none()
            });
            let stands = match short {
                true => sick && !judged && !waits_on(named, record.shard, record.active),
                false => {
                    clock.reached < Reached::Enrolled
                        && volume.live(owner).is_some()
                        && unjudged(owner)
                }
            };
            if (stands || (enrolled && shown.is_none())) && !stood.contains(&held.shard) {
                stand(&mut clock);
            }
            let spoke_us = reports.taken_us(host).unwrap_or(0);
            let silent = short && spoke_us.saturating_sub(clock.since_us) > wait_us;
            let bound_us = if short {
                stuck_us.max(wait_us)
            } else {
                stuck_us
            };
            if silent || now_us.saturating_sub(clock.since_us) > bound_us {
                clocks.remove(&held.shard);
                let failed = passed.entry((held.shard, host)).or_default();
                failed.timed = Some((now_us, record.active, instance(host)));
                failed.out = true;
            } else {
                clocks.insert(held.shard, clock);
            }
        }
        timed(passed)
    }
}
