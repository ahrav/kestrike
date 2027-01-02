//! The loop classifies a named standby as silent when its wait-entry deadline expires for the shard and active volume.
//!
//! - SILENT-STANDBY: a host agent seals the entry of a waiting standby process, in phase `Standby`, into each
//!   report while that process's status is fresh (`standing` in `host::recover`, `Agent::seal` in
//!   `host::agent`). The loop reads a named standby *silent* where no report of its host that the loop accepted
//!   inside the bound holds that entry for the shard and the record's active volume (WAITS-SEEN in
//!   `zone_loop::evidence`). The rule reads presence: a report with no such entry counts the same whatever left
//!   the entry out.
//! - The evidence stands only on a survey that reads the record's owner and the standby's host live and the
//!   standby's pair enrolled for its live attach of the active volume. Behind an owner's loss the named standby
//!   takes the shard over and its wait entry leaves the reports, and a host that reads unknown, in conflict or
//!   lost is judged by that verdict.
//! - A shard's run ([`Run`]) holds the surveys on which the evidence stands for one standby and one active
//!   volume.
//!   A survey that reads either host unknown beside a whole listing, lost or in conflict, or the record with
//!   another standby, volume or enrollment, ends the run, and a survey more than the fresh window behind the
//!   run's latest starts a new one.
//! - The bound is [`ZoneBounds::standby_silent_us`](crate::failover::zone_loop::config::ZoneBounds::standby_silent_us)
//!   on the loop's clock. It starts at the later of two loop times: the run's first survey, and the last
//!   accepted report that holds the entry. The last report of the standby's host that the loop accepted crosses
//!   it, so a survey that accepts none keeps the shard's reading. A host reads live from its second accepted
//!   report, so a new loop's run starts one report behind its first accepted report of the host.
//! - REPORTS-WHOLE: `Reports::whole_beside(host)` holds on a survey whose every report read answered and on which
//!   every other host of the zone holds a report advance at most the fresh window old or reads `Lost`.
//! - QUIET-HOST: a run also stands on a survey that reads the owner `Live` and the standby's host `Unknown` while
//!   the tick's instance listing shows that host's instance `Running` with status checks `Ok`
//!   (`instance_healthy`). On such a survey the standby reads silent when REPORTS-WHOLE holds beside its host and
//!   the loop's clock stands more than the bound past the latest of three loop times: the run's first survey,
//!   the run's last survey on which REPORTS-WHOLE failed beside that host, and the end of the host's quiet
//!   interval (`ReportMemory::quiet_us`). The first survey that reads the standby's host `Live` starts a new run.

use std::collections::{BTreeMap, BTreeSet};

use crate::failover::evidence::Pair;
use crate::failover::records::{Host, Reach, VolumeId};
use crate::failover::report::{Health, Phase, held_tenure};
use crate::failover::retire::Target;
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::config::OWNER_REPORT_US;
use crate::failover::zone_loop::evidence::{HostEvidence, instance_healthy};
use crate::failover::zone_loop::observe::{HostView, Observation, Reports, ShardRecords};
use crate::failover::zone_loop::plan::{
    refuses, retiring, suspects_itself, takes_over, unlisted_standby,
};
use crate::net::ownership::Shard;
use crate::storage::store::{Store, WatermarkLog};

/// Per shard, the current run of surveys on which the evidence of SILENT-STANDBY stands.
pub(crate) type Named = BTreeMap<Shard, Run>;

/// RETURN-ONCE: what the loop keeps of each shard's owner that read lost beside a live standby.
#[derive(Debug, Clone, Default)]
pub(crate) struct Returns {
    /// The owner, standby, active volume and enrollment under which an owner's return last started the shard's
    /// run anew, with the loop time of that return.
    marks: BTreeMap<Shard, (Standing, u64)>,
    /// The standing under which a survey read the owner lost beside a live standby, until a survey on which the
    /// evidence stands reads that owner live.
    away: BTreeMap<Shard, Standing>,
    read: BTreeMap<Shard, Standing>,
}

impl Returns {
    fn forget(&mut self, shard: Shard) {
        self.marks.remove(&shard);
        self.away.remove(&shard);
        self.read.remove(&shard);
    }
}

/// The owner, the standby, the active volume and the standby's enrollment that a run stands under.
pub(crate) type Standing = (Host, Host, VolumeId, (u32, Pair));

pub(crate) const UNHEALTHY_REPORTS: u32 = 3;

/// NOMINATION-WAIT: each shard maps to the standby and the record's target whose takeover the unhealthy count
/// waits for, with the loop time of the first survey that waited. An unhealthy host upholds no nomination
/// (OWN-HEALTH in `failover::detect::host`), so for a standby at the count the wait stands on the owner's ended
/// attach, which the standby's nomination of an earlier, healthy time brought.
pub(crate) type Taking = BTreeMap<Shard, (Host, Target, u64)>;

pub(crate) type Owed = BTreeMap<Shard, Wait>;

/// One shard's wait for its standby's nomination. `standing` is the record's `(g, owner, E)`, the standby, the
/// active volume, the standby's enrollment and the boot of its last report. `counted_us` is the time counted toward
/// `StandbyStalled`; it is `None` on a survey whose report shows the standby's own suspicion. `since_us` is the
/// loop time of the first survey in the latest run of consecutive surveys that read the wait's state at most
/// `fresh_us` apart, and `stood_us` is the loop time of the latest.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Wait {
    standing: (Target, Host, VolumeId, (u32, Pair), Option<[u8; 16]>),
    counted_us: Option<u64>,
    since_us: u64,
    stood_us: u64,
}

impl Wait {
    pub(super) fn restart(&mut self, now_us: u64) {
        self.since_us = now_us;
    }
}

/// A shard starts a new run when its standby, active volume, standby's live attach sequence number, or enrolled
/// `Pair` changes. When a survey leaves the shard's records unread, `silent` judges `owner` and `standby` by that
/// survey's verdicts to decide whether to keep the run. `since_us` and `stood_us` are the loop times of the run's
/// first survey and of its latest.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Run {
    owner: Host,
    standby: Host,
    volume: VolumeId,
    enrolled: (u32, Pair),
    boot: Option<[u8; 16]>,
    /// Whether the run's latest survey read the owner lost beside a live standby.
    orphaned: bool,
    /// QUIET-HOST: the survey found a live owner and a healthy standby instance with unknown host evidence.
    quiet: bool,
    /// QUIET-HOST: the run's latest survey read the standby silent while `quiet` was set.
    proven: bool,
    /// The loop time of the first survey on which `Reports::whole_beside` held for the standby's host since the
    /// last survey on which it failed, `None` when it failed on the last survey.
    whole_us: Option<u64>,
    /// `slot` retains the census slot host from the latest survey that read the shard's record.
    slot: Option<Host>,
    since_us: u64,
    stood_us: u64,
}

impl Run {
    /// Records a survey on which the run's evidence does not stand and the run is kept.
    fn keep(&mut self, whole: bool, now_us: u64) {
        self.proven = false;
        self.whole_us = match whole {
            true => self.whole_us.or(Some(now_us)),
            false => None,
        };
    }
}

#[cfg(test)]
thread_local! {
    /// When `OWNER_UNREAD` is true, SILENT-STANDBY treats the owner as live for every verdict.
    pub(crate) static OWNER_UNREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// When `UNCOUNTED` is true, `refuses(stated, &records.record)` alone determines `yields` in SILENT-STANDBY.
    pub(crate) static UNCOUNTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// When `UNWAITED` is true, `counts` makes `yields` true even during a takeover.
    pub(crate) static UNWAITED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// When `UNQUIET` is true, `quiet_beside` returns false for every standby.
    pub(crate) static UNQUIET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// When `WAITS_US` holds a value, it takes the place of `STANDBY_WAIT_US` in the bound of a standby's silence.
    pub(crate) static WAITS_US: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    pub(super) fn silent(
        &mut self,
        observation: &Observation,
        now_us: u64,
    ) -> (
        BTreeSet<Shard>,
        BTreeSet<Shard>,
        BTreeSet<Shard>,
        BTreeSet<Shard>,
    ) {
        let (mut silent, mut stalled, mut due, mut awaited) = (
            BTreeSet::new(),
            BTreeSet::new(),
            BTreeSet::new(),
            BTreeSet::new(),
        );
        let bound_us = self.bounds.standby_silent_us();
        #[cfg(test)]
        let bound_us = WAITS_US.get().map_or(bound_us, |wait_us| {
            wait_us.saturating_add(self.bounds.fresh_us())
        });
        let reports = &self.reports;
        // A wait for the mark's standby, shard, and volume clears the return mark when `at_us >= since_us`.
        // A survey clears every mark when it occurs more than `self.bounds.fresh_us()` after the previous survey.
        let resumed = (self.survey.last_us)
            .is_some_and(|last_us| now_us.saturating_sub(last_us) > self.bounds.fresh_us());
        let unmet =
            |&shard: &Shard, &mut ((_, standby, volume, _), since_us): &mut (Standing, u64)| {
                let waited = reports.waited(standby, shard, volume);
                !resumed && !waited.is_some_and(|at_us| at_us >= since_us)
            };
        self.survey.returned.marks.retain(unmet);
        self.reports.expire_waits(bound_us);
        self.settle_slots(observation, now_us);
        let (mut doubted, mut paused) = (BTreeSet::new(), BTreeSet::new());
        let Ok(view) = &observation.zone else {
            for (&shard, run) in &mut self.survey.named {
                run.keep(false, now_us);
                if run.quiet && run.slot.is_some() {
                    paused.insert(shard);
                }
            }
            self.survey.slots.pause(doubted, paused);
            return (silent, stalled, due, awaited);
        };
        #[cfg(test)]
        let owner_unread = OWNER_UNREAD.get();
        #[cfg(not(test))]
        let owner_unread = false;
        #[cfg(test)]
        let counted = !UNCOUNTED.get();
        #[cfg(not(test))]
        let counted = true;
        #[cfg(test)]
        let waited_for = !UNWAITED.get();
        #[cfg(not(test))]
        let waited_for = true;
        let takeover_us = self.bounds.takeover_us();
        let fresh_us = self.bounds.fresh_us();
        let unlisted = !observation.complete.instances;
        let (due_us, last_us) = (self.bounds.nomination_due_us(), self.survey.last_us);
        let slots = &self.survey.slots;
        let moved = |shard: Shard| slots.bound(shard) || slots.short(shard);
        let owed = &mut self.survey.owed;
        let reports = Reports::of(observation, fresh_us);
        let census = view.census.as_ref().ok();
        let (instances, tick) = (&self.instances, self.ticks);
        let healthy = |host: Host| instance_healthy(instances.evidence(host, tick));
        let runs = &mut self.survey.named;
        let returns = &mut self.survey.returned;
        let listed = |shard: &Shard| {
            (view.shards)
                .binary_search_by_key(shard, |held| held.shard)
                .is_ok()
        };
        runs.retain(|shard, _| listed(shard));
        owed.retain(|shard, _| listed(shard));
        self.survey.taking.retain(|shard, _| listed(shard));
        returns.marks.retain(|shard, _| listed(shard));
        returns.away.retain(|shard, _| listed(shard));
        returns.read.retain(|shard, _| listed(shard));
        let seen = |host: Host| {
            let at = (view.hosts)
                .binary_search_by_key(&host, |seen| seen.entry.host)
                .ok()?;
            Some(&view.hosts[at])
        };
        let verdict = |host: Host| seen(host).map(|seen| seen.verdict);
        let owner_of = |host: Host, serves: bool| {
            if owner_unread {
                return Some(HostEvidence::Live);
            }
            let seen = seen(host)?;
            let health = seen.report.as_ref().and_then(|report| report.host.health);
            (serves || health != Some(Health::Unhealthy)).then_some(seen.verdict)
        };
        let stands = |verdict: Option<HostEvidence>| match verdict {
            Some(HostEvidence::Live) => true,
            Some(HostEvidence::Unknown) => unlisted,
            _ => false,
        };
        let lost = |host: Host| !owner_unread && verdict(host) == Some(HostEvidence::Lost);
        let live = |host: Host| verdict(host) == Some(HostEvidence::Live);
        let gone = |host: Host| verdict(host) == Some(HostEvidence::Lost) || retiring(view, host);
        // A survey with a complete instance listing retains only marks whose standby host has a `Live` verdict.
        (returns.marks).retain(|_, ((_, standby, ..), _)| unlisted || live(*standby));
        #[cfg(test)]
        let quiet_read = !UNQUIET.get();
        #[cfg(not(test))]
        let quiet_read = true;
        let quiet_beside = |owner: Option<HostEvidence>, standby: Host| {
            quiet_read
                && owner == Some(HostEvidence::Live)
                && verdict(standby) == Some(HostEvidence::Unknown)
                && healthy(standby)
        };
        let ended = |owner: Host, standby: Host| {
            live(owner) || lost(standby) || seen(standby).is_none_or(suspects_itself)
        };
        for held in &view.shards {
            let Ok(records) = &held.records else {
                let read = returns.read.get(&held.shard).copied();
                if let Some(of) = read.filter(|&(owner, standby, ..)| lost(owner) && live(standby))
                {
                    returns.away.insert(held.shard, of);
                }
                let kept = runs.get(&held.shard).is_some_and(|run| {
                    let owner = owner_of(run.owner, false);
                    let quiet = run.quiet && quiet_beside(owner, run.standby);
                    quiet || ((lost(run.owner) || stands(owner)) && stands(verdict(run.standby)))
                });
                match runs.get_mut(&held.shard) {
                    Some(run) if kept => {
                        run.keep(reports.whole_beside(run.standby), now_us);
                        if run.quiet && run.slot.is_some_and(|host| !gone(host)) {
                            paused.insert(held.shard);
                        }
                    }
                    _ => {
                        runs.remove(&held.shard);
                    }
                }
                let over = |wait: &Wait| ended(wait.standing.0.owner, wait.standing.1);
                if owed.get(&held.shard).is_some_and(over) {
                    owed.remove(&held.shard);
                }
                continue;
            };
            let named = records.as_ref().and_then(|records| {
                let (record, active) = (&records.record, &records.active);
                let standby = record.standby.filter(|_| record.reach == Reach::Shared)?;
                let attach = active.live(standby)?;
                let enrolled = (attach, active.pinned(standby, attach)?);
                let enrolled = (active.volume == record.active).then_some(enrolled)?;
                Some((records, standby, enrolled))
            });
            let run = runs.get(&held.shard).copied();
            let Some((records, standby, enrolled)) = named else {
                runs.remove(&held.shard);
                owed.remove(&held.shard);
                returns.forget(held.shard);
                self.survey.taking.remove(&held.shard);
                continue;
            };
            let (holder, volume) = (records.record.owner, records.record.active);
            let boot = (self.reports.latest(standby)).map(|report| report.writer.boot);
            let named = (holder, standby, volume, enrolled);
            let waited = self.reports.waited(standby, held.shard, volume);
            if returns
                .marks
                .get(&held.shard)
                .is_some_and(|(of, _)| *of != named)
            {
                returns.marks.remove(&held.shard);
            }
            if returns.away.get(&held.shard).is_some_and(|of| *of != named) {
                returns.away.remove(&held.shard);
            }
            returns.read.insert(held.shard, named);
            let rebooted =
                |run: &Run| run.boot != boot && waited.is_some_and(|at_us| at_us >= run.stood_us);
            let run = run.filter(|run| {
                (run.owner, run.standby, run.volume, run.enrolled) == named && !rebooted(run)
            });
            let standing = (Target::of(&records.record), standby, volume, enrolled, boot);
            let wait = owed.get(&held.shard).copied();
            let wait = wait.filter(|wait| wait.standing == standing);
            let nominated = |view: &HostView| takes_over(&self.bounds, view, records, true);
            let ends = live(holder) || lost(standby) || seen(standby).is_none_or(nominated);
            let suspects = seen(standby).is_some_and(suspects_itself);
            let read = seen(standby).is_some_and(|view| view.read);
            let down = seen(holder).is_some_and(|view| view.down);
            let mut waited_us = None;
            if !ends && read && live(standby) && lost(holder) && down {
                let since = |wait: Wait| now_us.saturating_sub(wait.stood_us);
                let adjacent =
                    |wait: &Wait| Some(wait.stood_us) == last_us && since(*wait) <= fresh_us;
                let kept = wait.filter(adjacent);
                let added_us = kept.map_or(0, since);
                let counted_us = wait.and_then(|wait| wait.counted_us);
                let counted_us =
                    counted_us.map_or(0, |counted_us| counted_us.saturating_add(added_us));
                let stood = Wait {
                    standing,
                    counted_us: (!suspects).then_some(counted_us),
                    since_us: kept.map_or(now_us, |wait| wait.since_us),
                    stood_us: now_us,
                };
                owed.insert(held.shard, stood);
                if !suspects && counted_us > due_us {
                    due.insert(held.shard);
                }
                waited_us = Some(stood.since_us);
            } else if ends || wait.is_none() {
                owed.remove(&held.shard);
            } else if let Some(wait) = owed.get_mut(&held.shard).filter(|_| suspects) {
                wait.counted_us = None;
            }
            let stated = seen(standby).and_then(|seen| seen.report.as_deref());
            let counts = counted && self.reports.unhealthy(standby) >= UNHEALTHY_REPORTS;
            let target = Target::of(&records.record);
            let taken_us = self.reports.taken_us(standby).unwrap_or(0);
            let young = waited.is_some_and(|at_us| taken_us.saturating_sub(at_us) <= bound_us);
            let taking = counts
                && waited_for
                && seen(standby).is_some_and(|seen| takes_over(&self.bounds, seen, records, young));
            let since_us = (self.survey.taking.get(&held.shard))
                .filter(|&&(host, of, _)| (host, of) == (standby, target))
                .map(|&(.., since_us)| since_us)
                .or(taking.then_some(now_us));
            match since_us.filter(|_| counts) {
                Some(since_us) => {
                    let waited = (standby, target, since_us);
                    self.survey.taking.insert(held.shard, waited);
                }
                None => {
                    self.survey.taking.remove(&held.shard);
                }
            }
            let waits =
                taking && since_us.is_some_and(|at_us| now_us.saturating_sub(at_us) <= takeover_us);
            if waits {
                awaited.insert(held.shard);
            }
            let yields = (counts && !waits) || refuses(stated, &records.record);
            if yields && live(holder) && live(standby) {
                silent.insert(held.shard);
            }
            let owner = owner_of(holder, owner_serves(records));
            let orphaned = lost(holder) && live(standby);
            let quiet = quiet_beside(owner, standby) && records.active.live(holder).is_some();
            let whole = reports.whole_beside(standby);
            let slot = census.and_then(|census| census.slot(held.shard));
            let slot = slot.filter(|slot| slot.host != standby && slot.host != holder);
            let failed_us = (self.survey.slots).failed_us(held.shard, standby);
            let since_us = now_us.saturating_sub(failed_us.unwrap_or(0));
            let older = self.survey.slots.failed(held.shard, standby)
                && unlisted_standby(&self.bounds, view, records, standby, (since_us, waits));
            let withheld = slot.is_some() && !older;
            let slot = slot.filter(|slot| records.active.enrolled(slot.host).is_none());
            let slot = slot.map(|slot| slot.host);
            let stepped = withheld && slot.is_some_and(|host| !gone(host));
            match (owner, verdict(standby)) {
                (Some(HostEvidence::Live), Some(HostEvidence::Live)) => {}
                _ if orphaned || quiet => {}
                (owner, named) if run.is_some() && stands(owner) && stands(named) => {
                    if let Some(run) = runs.get_mut(&held.shard) {
                        run.keep(whole, now_us);
                        run.slot = slot;
                        if run.quiet && withheld {
                            doubted.insert(held.shard);
                        }
                        if run.quiet && stepped {
                            paused.insert(held.shard);
                        }
                    }
                    continue;
                }
                _ => {
                    runs.remove(&held.shard);
                    continue;
                }
            }
            let run = run.filter(|run| now_us.saturating_sub(run.stood_us) <= fresh_us);
            if orphaned {
                returns.away.insert(held.shard, named);
            }
            let back = !orphaned && !quiet && returns.away.remove(&held.shard).is_some();
            let first = (returns.marks.get(&held.shard)).map(|&(_, since_us)| since_us);
            let run = run.filter(|run| !back && (orphaned || !run.orphaned));
            let run = run.filter(|run| quiet || !run.quiet);
            let since_us = match run {
                Some(run) => run.since_us,
                None if back => first.unwrap_or(now_us),
                None => now_us,
            };
            if back && !waited.is_some_and(|at_us| at_us >= since_us) {
                returns.marks.insert(held.shard, (named, since_us));
            }
            let whole_us = match (whole, run) {
                (false, _) => None,
                (true, Some(run)) => run.whole_us.or(Some(now_us)),
                (true, None) => Some(now_us),
            };
            let past = match quiet {
                false => taken_us.saturating_sub(since_us.max(waited.unwrap_or(0))) > bound_us,
                true => whole_us.is_some_and(|whole_us| {
                    let stood_us = now_us.saturating_sub(since_us.max(whole_us));
                    stood_us.min(self.reports.quiet_us(standby, now_us)) > bound_us
                }),
            };
            let stood = Run {
                owner: holder,
                standby,
                volume,
                enrolled,
                boot,
                orphaned,
                quiet,
                proven: quiet && past,
                whole_us,
                slot,
                since_us,
                stood_us: now_us,
            };
            runs.insert(held.shard, stood);
            // LOST-OWNER-SUCCESSOR: the shard joins the silent set once the wait's state and REPORTS-WHOLE beside
            // the standby's host have held on every survey for more than `due_us` and `moved(held.shard)` is false.
            let due = |since_us: u64| {
                let since_us = since_us.max(whole_us?);
                Some(now_us.saturating_sub(since_us) > due_us)
            };
            if waited_us.and_then(due) == Some(true) && !moved(held.shard) {
                silent.insert(held.shard);
            }
            if quiet && !past && withheld {
                doubted.insert(held.shard);
            }
            if quiet && !past && stepped {
                paused.insert(held.shard);
            }
            if past && orphaned {
                stalled.insert(held.shard);
            } else if past {
                silent.insert(held.shard);
            }
        }
        let named = |host: Host, shard: Shard, volume: VolumeId| {
            let at = (view.shards).binary_search_by_key(&shard, |held| held.shard);
            at.is_ok_and(|at| match &view.shards[at].records {
                Ok(Some(held)) => (held.record.standby, held.record.active) == (Some(host), volume),
                Ok(None) => false,
                Err(_) => true,
            })
        };
        self.reports.retain_waits(named);
        // Pausing a slot excludes the preceding survey interval from both the slot's elapsed time and the age of its
        // host's attach request.
        self.survey.slots.pause(doubted, paused);
        (silent, stalled, due, awaited)
    }

    /// QUIET-HOST: whether the latest survey read `shard`'s named standby silent on a host that reads `Unknown`.
    pub(super) fn quiet_proven(&self, shard: Shard) -> bool {
        (self.survey.named.get(&shard)).is_some_and(|run| run.proven)
    }

    pub(super) fn forget_runs(&mut self, host: Host) {
        let names = |run: &Run| run.owner == host || run.standby == host;
        self.survey.named.retain(|_, run| !names(run));
        let stands = |(owner, standby, ..): &Standing| *owner != host && *standby != host;
        let returned = &mut self.survey.returned;
        returned.marks.retain(|_, (of, _)| stands(of));
        returned.away.retain(|_, of| stands(of));
        returned.read.retain(|_, of| stands(of));
        let waits = |wait: &Wait| wait.standing.0.owner == host || wait.standing.1 == host;
        self.survey.owed.retain(|_, wait| !waits(wait));
    }
}

pub(super) fn owner_serves(records: &ShardRecords) -> bool {
    let (holder, volume) = (records.record.owner, records.record.active);
    let tenure = held_tenure(Target::of(&records.record));
    records.entries.iter().any(|(host, entry)| {
        *host == holder
            && entry.volume == volume
            && entry.phase == Some(Phase::Serving)
            && tenure.is_some()
            && entry.tenure == tenure
            && (entry.report_age_us).is_some_and(|age| age <= OWNER_REPORT_US)
    })
}
