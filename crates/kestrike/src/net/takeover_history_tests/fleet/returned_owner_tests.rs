use std::cell::RefCell;
use std::rc::Rc;

use super::alarms::Source;
use super::faults::{Action, Episode, Faults, Trigger};
use super::host_tests::{hosted_unstarted, taken};
use super::hosts;
use super::reconcile::Effected;
use super::*;
use crate::failover::records::VolumeRecord;
use crate::failover::report::{Phase, Reader, RecoveryCheck, ReportKey, VolumeEntry, held_tenure};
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
    changed: Option<u64>,
    start: u64,
}

fn ran(script: Vec<Episode>, arm: impl FnOnce(&Fleet<'_>, Key)) -> Ran {
    ran_under((None, false), script, arm)
}

fn ran_under(
    (grace_us, hands_last_read): (Option<u64>, bool),
    script: Vec<Episode>,
    arm: impl FnOnce(&Fleet<'_>, Key),
) -> Ran {
    let config = Config::impaired_reread(1);
    let (mut fleet, draws) = hosted_unstarted(&config);
    (fleet.grace_us, fleet.hands_last_read) = (grace_us, hands_last_read);
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _guards = super::guards(&config);
    let mut seen = None;
    let report = fleet.play_script_with(draws, |fleet, live, slots| {
        let before = fleet.record_now(AT);
        arm(fleet, Key::Volume(before.active));
        let ended = fleet.run_hosts(live, slots);
        let changed = fleet.faults.last_change();
        seen = Some((before, fleet.volume_now(AT), changed, fleet.host_start));
        ended
    });
    let (before, held, changed, start) = seen.expect("the run");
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
        changed,
        start,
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

    /// Each report of H0 that carries its takeover of the shard refused `Unfenced`: its round, the `E` it names and
    /// its age.
    fn refusals(&self) -> Vec<(u64, u32, Option<u64>)> {
        let mut reader = Reader::default();
        let key = |host: Host| Some(ReportKey::derive(&hosts::host_key(host)));
        let sealed = self.report.alarm_log.sealed.iter();
        let mut rows = Vec::new();
        for sealed in sealed.filter(|sealed| sealed.source == Source::Report) {
            let report = reader.accept(&sealed.bytes, key).expect("a sealed report");
            let refused = |entry: &&VolumeEntry| {
                let unfenced = entry.recovery.check == Some(RecoveryCheck::Unfenced);
                entry.shard == self.before.shard && unfenced && entry.waiting_takeover()
            };
            let round = sealed.at_us / ROUND_US - self.start;
            let entries = report.entries.iter().filter(refused);
            rows.extend(entries.map(|entry| {
                let (_, epoch) = entry.tenure.expect("a waiting takeover's tenure");
                (round, epoch.get() / 2, entry.recovery.age_us)
            }));
        }
        rows
    }

    fn serves_from(&self) -> u64 {
        let mut reader = Reader::default();
        let key = |host: Host| Some(ReportKey::derive(&hosts::host_key(host)));
        let held = held_tenure(Target {
            attempts: RAISED,
            ..Target::of(&self.before)
        });
        let sealed = self.report.alarm_log.sealed.iter();
        for sealed in sealed.filter(|sealed| sealed.source == Source::Report) {
            let report = reader.accept(&sealed.bytes, key).expect("a sealed report");
            let serves = |entry: &VolumeEntry| {
                let own = entry.shard == self.before.shard && entry.tenure == held;
                own && entry.phase == Some(Phase::Serving)
            };
            if report.entries.iter().any(serves) {
                return sealed.at_us / ROUND_US - self.start;
            }
        }
        panic!("no report serves the raised tenure");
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

/// The round of the seal whose report the End's tick reads.
const SEAL: u64 = 20;
/// The round in which the standby addresses its first witness against the silent owner.
const FIRST_WITNESS: u64 = 6;
const RETURN_READ_ROUNDS: u64 = 1;
/// A cut of this length heals in round `SEAL`, and that round's seal carries the refused attempt's age.
const CUT_TO_THE_SEAL: u64 = SEAL - RETURN_READ_ROUNDS;

#[test]
fn an_owner_heard_again_ahead_of_the_standby_s_seal_keeps_its_shard_and_one_heard_behind_it_is_ended()
 {
    for rounds in (4..=20).chain([40]) {
        let ran = ran(vec![silent(rounds)], |_, _| {});
        let healed = ran.changed.expect("the cut's end");
        let row = format!("silent for {rounds} rounds, heard from {healed} on");
        let refusals = ran.refusals();
        if healed < FIRST_WITNESS {
            let witnesses = &ran.report.hosts.addressed_witnesses;
            assert_eq!(witnesses.len(), 0, "{row}: {witnesses:?}");
            assert_eq!(refusals, [], "{row}");
            ran.keeps_its_owner(&[BOOT], &row);
            continue;
        }
        let at = |round: u64| refusals.iter().find(|of| of.0 == round);
        let (_, attempt, age_us) = *at(SEAL).expect("the standby's refusal at the seal");
        assert_eq!(attempt, BOOT, "{row}");
        assert_eq!(
            age_us.is_some(),
            healed + RETURN_READ_ROUNDS > SEAL,
            "{row}"
        );
        let later = refusals
            .iter()
            .filter(|of| of.0 >= healed + RETURN_READ_ROUNDS);
        assert!(later.clone().count() > 0, "{row}: a seal behind the return");
        assert!(
            later.clone().all(|of| of.2.is_none()),
            "{row}: {refusals:?}"
        );
        if healed + RETURN_READ_ROUNDS <= SEAL {
            ran.keeps_its_owner(&[BOOT], &row);
            continue;
        }
        assert_eq!(ran.ends(), [(SEAL, StepVerdict::Advance)], "{row}");
        assert_eq!(ran.mark(), Some(70), "{row}");
        assert_eq!(ran.tenures(), [(H3, BOOT), (H0, BOOT + 1)], "{row}");
    }
}

#[test]
fn an_owner_cut_off_from_round_33_keeps_its_attach_unless_it_is_silent_at_the_seal_of_round_40() {
    const CUT: u64 = 33;
    const NEXT_SEAL: u64 = 2 * SEAL;
    let cut = |heal| episode(Trigger::AtTime(CUT), vec![AT], Action::Partition, heal);
    // `CUT` counts as round 1 when locating `FIRST_WITNESS`.
    let first_witness = CUT + FIRST_WITNESS - 1;
    for rounds in [4, 5, 6] {
        let ran = ran(vec![cut(Some(rounds))], |_, _| {});
        let healed = CUT + rounds;
        assert_eq!(ran.changed, Some(healed));
        let row = format!("silent for {rounds} rounds");
        let witnesses = &ran.report.hosts.addressed_witnesses;
        let nominated = first_witness < healed + RETURN_READ_ROUNDS;
        assert_eq!(!witnesses.is_empty(), nominated, "{row}: {witnesses:?}");
        let refusals = ran.refusals();
        let sealed = refusals.iter().find(|of| of.0 == NEXT_SEAL).copied();
        let expected = nominated.then_some((NEXT_SEAL, BOOT, None));
        assert_eq!(sealed, expected, "{row}: a refusal with no age");
        ran.keeps_its_owner(&[BOOT], &row);
    }
    for heal in [Some(7), None] {
        let ran = ran(vec![cut(heal)], |_, _| {});
        let row = format!("silent for {heal:?} rounds");
        assert_eq!(ran.ends(), [(NEXT_SEAL, StepVerdict::Advance)], "{row}");
        assert_eq!(ran.mark(), Some(NEXT_SEAL + 50), "{row}");
        assert_eq!(ran.tenures(), [(H3, BOOT), (H0, BOOT + 1)], "{row}");
        let taken = taken(&ran.report);
        assert_eq!(taken, [(ran.before.shard.get(), H0)], "{row}");
    }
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
    let script = vec![
        silent(CUT_TO_THE_SEAL),
        kill(Trigger::When(parked)),
        release,
    ];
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
    let script = vec![silent(CUT_TO_THE_SEAL), kill(raised)];
    let ran = ran(script, |fleet, volume| {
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
    let ran = ran(vec![silent(CUT_TO_THE_SEAL), kill(nominated)], |_, _| {});
    ran.keeps_its_owner(&[BOOT, RAISED], "a restart ahead of the End");
    let refusals = ran.refusals();
    let sealed = refusals.iter().find(|of| of.0 == SEAL);
    let sealed = sealed.expect("the standby's refusal at the seal");
    assert_eq!(sealed.1, BOOT, "a refusal of the tenure ahead of the raise");
    let recovered = ran.report.shards[AT].recoveries.last();
    let recovered = recovered.expect("the restart's recovery");
    assert_eq!(recovered.host.get(), H3);
}

#[test]
fn an_owner_back_from_a_store_outage_keeps_its_shard_beside_a_nomination_older_than_its_service() {
    const LOST: u64 = 31;
    let at = Trigger::AtTime;
    for rounds in [72, 112, 152, 192] {
        let healed = LOST + rounds;
        let script = vec![
            episode(at(LOST), vec![AT], Action::Crash, Some(2)),
            episode(at(LOST), Vec::new(), Action::Outage, Some(rounds)),
            episode(at(healed - 4), Vec::new(), Action::ReconcilerCrash(0), None),
        ];
        let ran = ran_under((Some(60 * ROUND_US), true), script, |_, _| {});
        let row = format!("an outage of {rounds} rounds");
        let aged = |of: &&(u64, u32, Option<u64>)| of.1 == RAISED && of.2.is_some();
        let refusals = ran.refusals();
        let nominated: Vec<u64> = refusals.iter().filter(aged).map(|of| of.0).collect();
        assert_eq!(nominated, [healed + 7, healed + 17], "{row}");
        assert_eq!(ran.serves_from(), healed + 20, "{row}");
        ran.keeps_its_owner(&[BOOT, RAISED], &row);
    }
}
