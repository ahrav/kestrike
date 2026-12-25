use std::cell::RefCell;
use std::rc::Rc;

use super::faults::{Action, Episode, Faults, Trigger};
use super::host_tests::{hosted_unstarted, taken};
use super::hosts;
use super::reconcile::Effected;
use super::*;
use crate::failover::records::VolumeRecord;
use crate::failover::retire::Target;
use crate::failover::zone_loop::actuate::{Reason, Verdict as StepVerdict};
use crate::failover::zone_loop::plan::Step;
use crate::net::ownership::Shard;
use crate::storage::store::sim::{Arm, Shared};
use crate::storage::store::{Key, Outcome};

const H0: u64 = 1001;
const H3: u64 = 1004;
const AT: usize = 3;
const BOOT: u32 = 5;
const RAISED: u32 = BOOT + 1;

type Hook = Box<dyn FnOnce()>;

fn park_each(effects: Rc<RefCell<Effected>>, store: Shared, volume: Key) -> Hook {
    Box::new(move || {
        store.schedule(Arm::Hold);
        let next = park_each(Rc::clone(&effects), store, volume);
        effects.borrow_mut().before = Some((volume, next));
    })
}

fn parked(fleet: &Fleet<'_>) -> bool {
    !fleet.store.0.borrow().parked().is_empty()
}

fn releases_behind_the_raise(fleet: &Fleet<'_>) -> bool {
    let due = parked(fleet) && fleet.record_now(AT).attempts == RAISED;
    if due {
        let released = fleet.store.release();
        assert!(matches!(released[0], Outcome::Committed(_)), "{released:?}");
        fleet.reconcilers[0].effects.borrow_mut().before = None;
    }
    due
}

fn episode(trigger: Trigger, scope: Vec<usize>, action: Action, heal: Option<u64>) -> Episode {
    Episode {
        trigger,
        scope,
        action,
        heal,
    }
}

fn silent(rounds: u64) -> Episode {
    let booted = Trigger::When(hosts::booted);
    episode(booted, vec![AT], Action::Partition, Some(rounds))
}

fn kill(trigger: Trigger) -> Episode {
    episode(trigger, Vec::new(), Action::Kill(AT), None)
}

struct Ran {
    before: ShardRecord,
    report: Report,
    held: VolumeRecord,
}

fn ran(script: Vec<Episode>, arm: impl FnOnce(&Fleet<'_>, Key)) -> Ran {
    let config = Config::impaired_reread(1);
    let (mut fleet, draws) = hosted_unstarted(&config);
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _guards = super::guards(&config);
    let mut seen = None;
    let report = fleet.play_script_with(draws, |fleet, live, slots| {
        let before = fleet.record_now(AT);
        arm(fleet, Key::Volume(before.active));
        let ended = fleet.run_hosts(live, slots);
        seen = Some((before, fleet.volume_now(AT)));
        ended
    });
    let (before, held) = seen.expect("the run");
    let report = report.expect("a run inside the limits");
    assert_eq!((before.owner.get(), before.attempts), (H3, BOOT));
    for (name, verdict) in report.verdicts.named() {
        let failed = matches!(verdict, Verdict::Fail(..) | Verdict::Inconclusive(_));
        assert!(!failed, "{name}: {}", report.summary());
    }
    Ran {
        before,
        report,
        held,
    }
}

impl Ran {
    fn tenures(&self) -> Vec<(u64, u32)> {
        let (_, versions) = &self.report.evidence.histories[AT];
        let named = versions.iter().map(|of| (of.owner.get(), of.attempts));
        let mut tenures: Vec<(u64, u32)> =
            named.filter(|&(_, attempts)| attempts >= BOOT).collect();
        tenures.dedup();
        tenures
    }

    fn steps(&self, wanted: impl Fn(&Step, Shard, Host) -> bool) -> Vec<(u64, StepVerdict)> {
        let (shard, owner) = (self.before.shard, self.before.owner);
        let rows = self.report.recon.outcomes.iter();
        let rows = rows.filter(|row| wanted(&row.step, shard, owner));
        rows.map(|row| (row.round, row.verdict)).collect()
    }

    fn ends(&self) -> Vec<(u64, StepVerdict)> {
        self.steps(|step, of, owner| {
            matches!(*step, Step::End { shard, host, .. } if (shard, host) == (of, owner))
        })
    }

    fn mark(&self) -> Option<u64> {
        let releases = self.steps(|step, of, owner| {
            matches!(*step, Step::ReleaseAttach { shard, host } if (shard, host) == (of, owner))
        });
        let mut landed = releases
            .into_iter()
            .filter(|row| row.1 == StepVerdict::Advance);
        landed.next().map(|(round, _)| round)
    }

    fn keeps_its_owner(&self, attempts: &[u32], row: &str) {
        assert_eq!(self.ends(), [], "{row}: an End");
        let own: Vec<(u64, u32)> = attempts.iter().map(|&at| (H3, at)).collect();
        assert_eq!(self.tenures(), own, "{row}");
        assert_eq!(taken(&self.report), [], "{row}");
        assert!(self.held.live(self.before.owner).is_some(), "{row}");
    }

    fn is_taken_over_at_the_mark(&self, end: StepVerdict) {
        let ends = self.ends();
        assert_eq!(ends.len(), 1, "one End: {ends:?}");
        assert_eq!(ends[0].1, end);
        let raised = [(H3, BOOT), (H3, RAISED), (H0, RAISED + 1)];
        assert_eq!(self.tenures(), raised);
        let shard = self.before.shard.get();
        assert_eq!(taken(&self.report), [(shard, H0)]);
        let hosts = &self.report.hosts;
        let took = |of: &&hosts::Attempt| of.shard == shard && of.refused.is_none();
        let took = hosts.takeovers.iter().find(took).expect("H0's takeover");
        let mark = self.mark().expect("the owner's mark");
        let view = DUTY_VIEW_US / ROUND_US;
        assert!(
            mark < took.round && took.round <= mark + view,
            "the takeover in round {}, the mark in {mark}",
            took.round
        );
        let read = took.consumed.and_then(|consumed| consumed.read);
        assert_eq!(read.map(|read| read.attempts), Some(RAISED));
        let raised = |of: &&(u64, u64, u32, Target)| (of.2, of.3.attempts) == (shard, RAISED);
        let addressed = hosts.addressed_witnesses.iter().filter(raised).count();
        assert_eq!(addressed, 0, "no nomination of the raised attempt");
    }
}

#[test]
fn an_owner_heard_again_behind_its_standby_s_witnesses_keeps_its_shard_and_a_silent_one_is_ended() {
    let mut last = Vec::new();
    for rounds in [4, 5, 8, 11] {
        let ran = ran(vec![silent(rounds)], |_, _| {});
        let row = format!("silent for {rounds} rounds");
        ran.keeps_its_owner(&[BOOT], &row);
        let attempts = ran.report.hosts.takeovers.iter();
        let attempts = attempts.filter(|of| of.shard == ran.before.shard.get());
        last.push(
            attempts
                .map(|of| of.round)
                .max()
                .expect("a refused attempt"),
        );
    }
    assert_eq!(last, [8, 9, 12, 14]);
    let silent = ran(vec![silent(40)], |_, _| {});
    assert_eq!(silent.ends(), [(20, StepVerdict::Advance)]);
    assert_eq!(silent.tenures(), [(H3, BOOT), (H0, BOOT + 1)]);
}

#[test]
fn a_raise_ahead_of_the_end_s_parked_volume_write_is_taken_over_at_the_mark_with_no_new_nomination()
{
    let release = episode(
        Trigger::When(releases_behind_the_raise),
        vec![AT],
        Action::StoreWrite(Arm::Pass),
        None,
    );
    let script = vec![silent(17), kill(Trigger::When(parked)), release];
    let ran = ran(script, |fleet, volume| {
        let effects = Rc::clone(&fleet.reconcilers[0].effects);
        let park = park_each(Rc::clone(&effects), fleet.store.clone(), volume);
        effects.borrow_mut().before = Some((volume, park));
    });
    ran.is_taken_over_at_the_mark(StepVerdict::Wait(Reason::Unknown));
}

#[test]
fn a_raise_inside_the_end_s_requests_is_taken_over_at_the_mark_with_no_new_nomination() {
    let raised = Trigger::When(|fleet| fleet.record_now(AT).attempts == RAISED);
    let ran = ran(vec![silent(17), kill(raised)], |fleet, volume| {
        let shard = Key::Shard(fleet.record_now(AT).shard);
        let store = fleet.store.clone();
        let raises: Hook = Box::new(move || {
            let log = crate::storage::store::sim::MemLog::default();
            let mut owner = crate::storage::store::Client::open(store, log).unwrap();
            let read = owner.read::<ShardRecord>(shard).unwrap();
            owner.bump(&read).unwrap();
        });
        fleet.reconcilers[0].effects.borrow_mut().before = Some((volume, raises));
    });
    ran.is_taken_over_at_the_mark(StepVerdict::Wait(Reason::Moved));
}

#[test]
fn an_owner_whose_restart_commits_ahead_of_the_end_s_requests_serves_and_no_fence_follows() {
    let nominated = Trigger::When(|fleet| fleet.log.addressed == 10);
    let ran = ran(vec![silent(17), kill(nominated)], |_, _| {});
    ran.keeps_its_owner(&[BOOT, RAISED], "a restart ahead of the End");
    let shard = ran.before.shard.get();
    let attempts = ran.report.hosts.takeovers.iter();
    let attempts = attempts.filter(|of| of.shard == shard && of.round < 20);
    assert!(
        attempts.map(|of| of.round).max() >= Some(17),
        "an attempt within four rounds of the End's tick"
    );
    let recovered = ran.report.shards[AT].recoveries.last();
    let recovered = recovered.expect("the restart's recovery");
    assert_eq!(recovered.host.get(), H3);
}

fn lost_under(loop_window_us: u64) -> Report {
    let config = Config::impaired_reread(1);
    let (mut fleet, draws) = hosted_unstarted(&config);
    let crash = episode(Trigger::When(hosts::booted), vec![AT], Action::Crash, None);
    fleet.faults = Faults::new(vec![crash], fleet.topology.members.len());
    fleet.alarms.scripted = true;
    fleet.loop_window_us = loop_window_us;
    let _guards = super::guards(&config);
    let ran = fleet.play_script_with(draws, |fleet, live, slots| fleet.run_hosts(live, slots));
    ran.expect("a run inside the limits")
}

#[test]
fn agents_of_a_longer_window_than_the_zone_s_leave_a_lost_owner_unfenced_under_a_fence_overdue_page()
 {
    use crate::failover::report::alarm_tests::catalog;
    let window = hosts::watch_bounds().detect.h;
    let bound = reconcile::zone_config(crate::failover::standbys::Zone(1), 6, 6);
    let bound = bound.detach_settle_us * crate::failover::zone_loop::config::FENCE_PERIODS;
    for (loop_window_us, fenced) in [(window, true), (window / 4, false)] {
        let row = format!("a loop window of {loop_window_us} under agents of {window}");
        let report = lost_under(loop_window_us);
        let shard = report.shards[AT].placement.shard;
        let ends = report.recon.outcomes.iter();
        let ends = ends.filter(|of| matches!(of.step, Step::End { shard: at, .. } if at == shard));
        let ends: Vec<(u64, StepVerdict)> = ends.map(|of| (of.round, of.verdict)).collect();
        let (inputs, refused) = alarms::inputs(&report.alarm_log);
        assert_eq!(refused, 0, "{row}");
        let fired = alarms::fired(&catalog(), &inputs);
        let pages = fired.iter().filter(|of| of.row == "fence-overdue").count();
        let rows = alarms::rows(&fired);
        assert!(rows.contains("shard-silent"), "{row}: {rows:?}");
        assert_eq!(rows.contains("owner-attach-ended"), fenced, "{row}");
        if fenced {
            assert_eq!(ends, [(20, StepVerdict::Advance)], "{row}");
            assert_eq!(
                (taken(&report), pages),
                (vec![(shard.get(), H0)], 0),
                "{row}"
            );
            continue;
        }
        let overdue = |of: &(u64, StepVerdict)| of.1 == StepVerdict::Alarm(Reason::Fence);
        assert!(
            !ends.is_empty() && ends.iter().all(overdue),
            "{row}: {ends:?}"
        );
        assert!(ends[0].0 >= bound / ROUND_US, "{row}: {ends:?}");
        assert_eq!((taken(&report), pages), (vec![], 1), "{row}");
        let named = report.recon.runs.iter().filter(|run| run.0 == shard.get());
        assert_eq!(named.count(), 0, "{row}: the shard's row names no blocker");
    }
}
