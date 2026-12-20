use crate::failover::records::{EventKind, Host, ShardRecord, VolumeRecord};
use crate::failover::report::tests::bare;
use crate::failover::report::{
    Phase as OwnerPhase, RecordedRole, Recovery, RecoveryKind, RecoveryOutcome, VolumeEntry,
    held_tenure,
};
use crate::failover::retire::Target;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Reclaim, Verdict};
use crate::failover::zone_loop::config::FENCE_PERIODS;
use crate::failover::zone_loop::evidence::{HostEvidence, InstanceState};
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::net::ownership::Shard;
use crate::storage::store::Key;

use super::actuate::{Cell, plant_volume, take_over};
use super::directory::instance;
use super::survey::state_of;
use super::world::{DetachFault, Event};

pub(super) const TICKS: usize = 400;

fn enrolled(cell: &Cell) -> bool {
    let named = cell.shard(1).standby;
    named.is_some_and(|named| cell.volume(1).enrolled(named).is_some())
}

pub(super) fn fenced_cell() -> (Cell, Host) {
    let mut cell = Cell::new(6, 1);
    cell.run_until(80, enrolled);
    let owner = cell.shard(1).owner;
    (cell, owner)
}

pub(super) fn marked(held: &VolumeRecord, owner: Host) -> bool {
    held.deposed(owner).is_some()
}

pub(super) fn detach_calls(cell: &Cell, host: Host) -> usize {
    let events = cell.fixture.world.events();
    let of = |event: &&Event| matches!(**event, Event::Detach(_, at) if at == instance(host.get()));
    events.iter().filter(of).count()
}

fn listed(cell: &Cell, host: Host) -> bool {
    let instance = instance(host.get());
    cell.listed(1).iter().any(|id| id == instance.as_str())
}

/// The fixture models shard 1's standby nomination as a report of one refused takeover attempt.
pub(super) fn nomination(cell: &Cell, age_us: Option<u64>) -> VolumeEntry {
    nominating(&cell.shard(1), age_us)
}

pub(super) fn nominating(record: &ShardRecord, age_us: Option<u64>) -> VolumeEntry {
    nominating_at(record.shard, Target::of(record), record, age_us)
}

fn nominating_at(
    shard: Shard,
    target: Target,
    record: &ShardRecord,
    age_us: Option<u64>,
) -> VolumeEntry {
    let volume = record.active;
    VolumeEntry {
        shard,
        volume,
        tenure: held_tenure(target),
        phase: Some(OwnerPhase::Standby),
        recovery: Recovery {
            kind: Some(RecoveryKind::Takeover),
            outcome: Some(RecoveryOutcome::Refused),
            attempts: Some(1),
            age_us,
            ..Recovery::UNAVAILABLE
        },
        ..bare(volume.as_str(), RecordedRole::Standby)
    }
}

pub(super) const FRESH_US: Option<u64> = Some(1_000_000);

pub(super) fn nominated_tick(
    cell: &mut Cell,
    standby: Host,
    age_us: Option<u64>,
) -> (Survey, Vec<Outcome>) {
    let entry = nomination(cell, age_us);
    let survey = cell.survey_of(|number| match number == standby.get() {
        true => vec![entry],
        false => Vec::new(),
    });
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    (survey, outcomes)
}

pub(super) fn run(
    cell: &mut Cell,
    standby: Option<Host>,
    ticks: usize,
    done: impl Fn(&Cell) -> bool,
) -> Vec<(u64, Vec<Outcome>)> {
    let mut seen = Vec::new();
    for _ in 0..ticks {
        let at = cell.now_us;
        let (_, outcomes) = match standby {
            Some(standby) => nominated_tick(cell, standby, FRESH_US),
            None => cell.tick(),
        };
        seen.push((at, outcomes));
        if done(cell) {
            break;
        }
    }
    seen
}

fn first_at(seen: &[(u64, Vec<Outcome>)], wanted: impl Fn(&Outcome) -> bool) -> Option<u64> {
    let mut found = seen
        .iter()
        .filter(|(_, outcomes)| outcomes.iter().any(&wanted));
    found.next().map(|(at, _)| *at)
}

fn owner_step(owner: Host) -> impl Fn(&Outcome) -> bool {
    move |outcome: &Outcome| match outcome.step {
        Step::End { host, .. } | Step::Detach { host, .. } | Step::ReleaseAttach { host, .. } => {
            host == owner
        }
        _ => false,
    }
}

fn advanced_end(owner: Host) -> impl Fn(&Outcome) -> bool {
    move |outcome: &Outcome| {
        let end = matches!(outcome.step, Step::End { host, .. } if host == owner);
        end && outcome.verdict == Verdict::Advance
    }
}

fn requested(owner: Host) -> impl Fn(&Outcome) -> bool {
    move |outcome: &Outcome| {
        let detach = matches!(outcome.step, Step::Detach { host, .. } if host == owner);
        detach && outcome.reclaim == Some(Reclaim::DetachRequested)
    }
}

fn verdict_of(survey: &Survey, host: Host) -> HostEvidence {
    let zone = survey.observation().zone.as_ref().ok().unwrap();
    let view = zone.hosts.iter().find(|view| view.entry.host == host);
    view.unwrap().verdict
}

fn end_instance(cell: &mut Cell, host: Host) {
    let mut found = cell.fixture.world.instances.iter_mut();
    let listed = found.find(|listed| listed.instance == instance(host.get()));
    listed.unwrap().state = InstanceState::Terminated;
}

fn reach_verdict(cell: &mut Cell, owner: Host, wanted: HostEvidence) {
    for _ in 0..TICKS {
        let (survey, outcomes) = cell.tick();
        assert!(!outcomes.iter().any(owner_step(owner)), "{outcomes:?}");
        if verdict_of(&survey, owner) == wanted {
            return;
        }
    }
    panic!("the loop never read the owner {wanted:?}");
}

#[test]
fn a_lost_owners_fence_ends_then_detaches_then_marks_behind_two_settled_listings() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby;
    let settle = cell.bounds.config().detach_settle_us;
    cell.lose(owner.get());
    let seen = run(&mut cell, standby, TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    let held = cell.volume(1);
    assert!(marked(&held, owner), "no mark within {TICKS} ticks");
    let end = first_at(&seen, advanced_end(owner)).unwrap();
    let detach = first_at(&seen, requested(owner)).unwrap();
    let mark = seen.last().unwrap().0;
    assert!(
        end < detach,
        "the end at {end} follows the detach at {detach}"
    );
    assert!(
        mark >= detach + 2 * settle,
        "the mark at {mark}, the detach at {detach}"
    );
    assert!(!listed(&cell, owner));
    let (seq, bound) = held.deposed(owner).unwrap();
    assert_eq!(bound, instance(owner.get()));
    assert!(
        held.pinned(owner, seq).is_some(),
        "the owner's pair stays recorded"
    );
    assert_eq!(cell.shard(1).owner, owner);
    assert_eq!(detach_calls(&cell, owner), 1);
    cell.clean();
}

#[test]
fn a_detach_that_sticks_alarms_fence_at_the_bound_and_a_force_detach_marks_behind_two_listings() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let config = cell.bounds.config();
    let (settle, tick) = (config.detach_settle_us, config.tick_us);
    let lingers = vec![DetachFault::Lingers; 64];
    cell.fixture.world.faults.detach.extend(lingers);
    cell.lose(owner.get());
    let alarmed = |outcome: &Outcome| {
        owner_step(owner)(outcome) && outcome.verdict == Verdict::Alarm(Reason::Fence)
    };
    let mut seen = Vec::new();
    for _ in 0..TICKS {
        let at = cell.now_us;
        let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        let stop = outcomes.iter().any(alarmed);
        seen.push((at, outcomes));
        if stop {
            break;
        }
    }
    let first = first_at(&seen, requested(owner)).unwrap();
    let alarm = first_at(&seen, alarmed).unwrap();
    let bound = settle * FENCE_PERIODS;
    assert!(
        alarm >= first + bound,
        "the alarm at {alarm}, the first detach at {first}"
    );
    assert!(
        alarm <= first + bound + 2 * tick,
        "the alarm at {alarm}, the first detach at {first}"
    );
    assert!(detach_calls(&cell, owner) >= FENCE_PERIODS as usize);
    assert!(
        !marked(&cell.volume(1), owner),
        "no mark while the owner is listed"
    );

    cell.fixture.world.faults.detach.clear();
    let forced = cell.now_us;
    let (volume, bound_instance) = (cell.shard(1).active, instance(owner.get()));
    cell.fixture.world.detach(volume, bound_instance);
    run(&mut cell, Some(standby), TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    assert!(
        marked(&cell.volume(1), owner),
        "no mark after the force-detach"
    );
    assert!(
        cell.now_us >= forced + 2 * settle,
        "the mark came before two settled listings"
    );
    cell.clean();
}

#[test]
fn an_owners_ended_entry_takes_the_detach_and_the_mark_with_no_end() {
    let (mut cell, owner) = fenced_cell();
    let seq = cell.volume(1).live(owner).unwrap();
    plant_volume(&cell, 1, |held| {
        let entry = held
            .events
            .iter_mut()
            .find(|entry| entry.seq == seq)
            .unwrap();
        (entry.kind, entry.instance) = (EventKind::Ended, Some(instance(owner.get())));
    });
    let seen = run(&mut cell, None, TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    assert!(
        marked(&cell.volume(1), owner),
        "no mark within {TICKS} ticks"
    );
    assert_eq!(first_at(&seen, advanced_end(owner)), None);
    assert!(first_at(&seen, requested(owner)).is_some());
    cell.clean();
}

#[test]
fn a_lost_standby_starts_no_fence_of_its_owner() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    cell.lose(owner.get());
    cell.lose(standby.get());
    for _ in 0..40 {
        let named = cell.shard(1).standby == Some(standby);
        let entry = nomination(&cell, FRESH_US);
        cell.fixture.publish(standby.get(), &[entry]);
        let (survey, outcomes) = cell.tick();
        assert_ne!(verdict_of(&survey, standby), HostEvidence::Live);
        let ended = outcomes.iter().any(advanced_end(owner));
        assert!(!(named && ended), "{outcomes:?}");
    }
    cell.clean();
}

#[test]
fn an_owner_entry_that_binds_the_standby_s_instance_takes_no_fence() {
    for shares in [true, false] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let seq = cell.volume(1).live(owner).unwrap();
        let bound = match shares {
            true => instance(standby.get()),
            false => instance(owner.get()),
        };
        plant_volume(&cell, 1, |held| {
            let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
            entry.unwrap().instance = Some(bound);
        });
        let mut outcomes = Vec::new();
        for _ in 0..40 {
            outcomes.extend(nominated_tick(&mut cell, standby, FRESH_US).1);
        }
        let ended = outcomes.iter().any(advanced_end(owner));
        assert_eq!(ended, !shares, "shares {shares}: {outcomes:?}");
        if shares {
            let alarmed = |outcome: &Outcome| {
                matches!(outcome.step, Step::End { host, .. } if host == owner)
                    && outcome.verdict == Verdict::Alarm(Reason::Binding)
            };
            assert!(outcomes.iter().any(alarmed), "{outcomes:?}");
            assert!(!outcomes.iter().any(requested(owner)), "{outcomes:?}");
            assert_eq!(detach_calls(&cell, standby), 0);
            assert_eq!(cell.volume(1).live(owner), Some(seq));
        }
        cell.clean();
    }
}

#[test]
fn reclaim_marks_the_fenced_entry_gone_after_the_pairs_drop() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby;
    cell.lose(owner.get());
    run(&mut cell, standby, TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    let (seq, _) = cell.volume(1).deposed(owner).unwrap();
    take_over(&cell, 1);
    let gone = |cell: &Cell| {
        let held = cell.volume(1);
        held.event(seq)
            .is_some_and(|entry| entry.kind == EventKind::Gone)
    };
    run(&mut cell, None, TICKS, gone);
    let held = cell.volume(1);
    assert!(gone(&cell), "{held:?}");
    assert!(held.pinned(owner, seq).is_none());
    let latest = held.latest(owner).map(|(_, event)| event.kind);
    assert_eq!(
        latest,
        Some(EventKind::Detach),
        "the mark stays the host's latest event"
    );
    let closed = crate::failover::standbys::own_entry_closed(&held, owner);
    assert!(
        !closed,
        "the host may attach again once its fenced entry is gone"
    );
    cell.clean();
}

fn plans_end(survey: &Survey, owner: Host) -> bool {
    let steps = survey.plan().steps.iter();
    steps
        .clone()
        .any(|step| matches!(*step, Step::End { host, .. } if host == owner))
}

#[test]
fn a_takeover_attempt_entry_outside_a_waiting_standby_s_shape_starts_no_fence() {
    for phase in [Some(OwnerPhase::Serving), Some(OwnerPhase::Standby)] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let mut outcomes = Vec::new();
        for _ in 0..40 {
            let entry = VolumeEntry {
                phase,
                ..nomination(&cell, FRESH_US)
            };
            let survey = cell.survey_of(|number| match number == standby.get() {
                true => vec![entry],
                false => Vec::new(),
            });
            outcomes.extend(cell.actuate(&survey));
            cell.after_actuate();
        }
        let fences = phase == Some(OwnerPhase::Standby);
        let ended = outcomes.iter().any(advanced_end(owner));
        assert_eq!(ended, fences, "{phase:?}: {outcomes:?}");
        if !fences {
            assert!(!outcomes.iter().any(owner_step(owner)), "{outcomes:?}");
        }
        cell.clean();
    }
}

#[test]
fn a_nomination_the_loop_holds_past_the_silent_window_plans_no_end() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let silent_us = super::config::bounds().silent_us();
    let tick_us = cell.bounds.config().tick_us;
    cell.ends = false;
    let entry = nomination(&cell, Some(silent_us - tick_us / 2));
    cell.fixture.publish(standby.get(), &[entry]);
    cell.silent.push(standby.get());
    let (fresh, _) = cell.tick();
    assert_eq!(verdict_of(&fresh, standby), HostEvidence::Live);
    assert!(plans_end(&fresh, owner), "the nomination at its acceptance");
    let (held, _) = cell.tick();
    assert_eq!(verdict_of(&held, standby), HostEvidence::Live);
    assert!(!plans_end(&held, owner), "the nomination held a tick");
    cell.clean();
}

#[test]
fn a_nominated_standby_fences_its_owner_at_every_verdict() {
    use HostEvidence::{Conflict, Live, Lost, Unknown};
    for wanted in [Live, Conflict, Unknown, Lost] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let settle = cell.bounds.config().detach_settle_us;
        match wanted {
            Live => {}
            Conflict => end_instance(&mut cell, owner),
            Unknown => cell.silent.push(owner.get()),
            Lost => cell.lose(owner.get()),
        }
        reach_verdict(&mut cell, owner, wanted);
        let (mut seen, mut at_end) = (Vec::new(), None);
        for _ in 0..TICKS {
            let at = cell.now_us;
            let (survey, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
            if outcomes.iter().any(advanced_end(owner)) {
                at_end.get_or_insert(verdict_of(&survey, owner));
            }
            seen.push((at, outcomes));
            if marked(&cell.volume(1), owner) {
                break;
            }
        }
        assert!(
            marked(&cell.volume(1), owner),
            "{wanted:?}: no mark within {TICKS} ticks"
        );
        assert_eq!(at_end, Some(wanted), "the owner's verdict at its end");
        let end = first_at(&seen, advanced_end(owner)).unwrap();
        let detach = first_at(&seen, requested(owner)).unwrap();
        let mark = seen.last().unwrap().0;
        assert!(
            end < detach,
            "{wanted:?}: the end at {end}, the detach at {detach}"
        );
        assert!(
            mark >= detach + 2 * settle,
            "{wanted:?}: the mark at {mark}"
        );
        assert!(
            end <= seen[0].0 + 2 * cell.bounds.config().tick_us,
            "{wanted:?}: the end at {end}"
        );
        cell.clean();
    }
}

#[test]
fn a_routine_designation_with_no_nomination_asks_no_detach_of_a_live_or_lost_owner() {
    for lost in [false, true] {
        let mut cell = Cell::new(6, 1);
        let owner = cell.shard(1).owner;
        let mut outcomes = cell.run_until(80, enrolled);
        assert!(
            cell.shard(1).standby.is_some(),
            "the loop designated a standby"
        );
        if lost {
            cell.lose(owner.get());
        }
        for _ in 0..TICKS {
            outcomes.extend(cell.tick().1);
        }
        assert!(
            !outcomes.iter().any(owner_step(owner)),
            "lost {lost}: {outcomes:?}"
        );
        assert!(
            cell.volume(1).live(owner).is_some(),
            "lost {lost}: the owner's attach stays live"
        );
        assert_eq!(detach_calls(&cell, owner), 0, "lost {lost}");
        cell.clean();
    }
}

#[test]
fn a_lost_owners_fence_waits_for_the_standby_s_nomination() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    cell.lose(owner.get());
    reach_verdict(&mut cell, owner, HostEvidence::Lost);
    for _ in 0..40 {
        let (_, outcomes) = cell.tick();
        assert!(!outcomes.iter().any(owner_step(owner)), "{outcomes:?}");
    }
    let nominated_from = cell.now_us;
    let seen = run(&mut cell, Some(standby), TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    let end = first_at(&seen, advanced_end(owner)).expect("the end behind the nomination");
    assert!(
        end >= nominated_from,
        "the end at {end}, the nomination from {nominated_from}"
    );
    assert!(marked(&cell.volume(1), owner));
    cell.clean();
}

#[test]
fn an_attempt_past_the_silent_window_or_of_unknown_age_starts_no_fence() {
    let silent_us = super::config::bounds().silent_us();
    for (age_us, fences) in [
        (Some(silent_us + 1), false),
        (None, false),
        (Some(silent_us), true),
    ] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let mut outcomes = Vec::new();
        for _ in 0..40 {
            outcomes.extend(nominated_tick(&mut cell, standby, age_us).1);
        }
        let ended = outcomes.iter().any(advanced_end(owner));
        assert_eq!(ended, fences, "age {age_us:?}: {outcomes:?}");
        if !fences {
            assert!(!outcomes.iter().any(owner_step(owner)), "age {age_us:?}");
            assert!(cell.volume(1).live(owner).is_some(), "age {age_us:?}");
        }
        cell.clean();
    }
}

#[test]
fn a_refused_attempt_at_the_owners_earlier_attempt_count_starts_no_fence_of_its_bumped_record() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let earlier = Target::of(&cell.shard(1));
    let mut client = super::actuate::owner(cell.store());
    let read = client
        .read::<ShardRecord>(Key::Shard(cell.shard(1).shard))
        .unwrap();
    client.bump(&read).unwrap();
    let bumped = cell.shard(1);
    assert_eq!(
        (bumped.owner, bumped.attempts, bumped.standby),
        (owner, earlier.attempts + 1, Some(standby))
    );
    for (target, fences) in [(earlier, false), (Target::of(&bumped), true)] {
        let entry = nominating_at(bumped.shard, target, &bumped, FRESH_US);
        let mut outcomes = Vec::new();
        for _ in 0..40 {
            let survey = cell.survey_of(|number| match number == standby.get() {
                true => vec![entry],
                false => Vec::new(),
            });
            outcomes.extend(cell.actuate(&survey));
            cell.after_actuate();
        }
        assert_eq!(
            outcomes.iter().any(advanced_end(owner)),
            fences,
            "{target:?}: {outcomes:?}"
        );
        if !fences {
            assert!(!outcomes.iter().any(owner_step(owner)), "{outcomes:?}");
            assert!(cell.volume(1).live(owner).is_some());
        }
    }
    cell.clean();
}

#[test]
fn the_deposed_host_takes_no_standby_designation_while_its_entry_stays_ended() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    run(&mut cell, Some(standby), TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    let others = (1..=6).filter(|&number| ![owner.get(), standby.get()].contains(&number));
    others.for_each(|number| cell.lose(number));
    take_over(&cell, 1);
    let (mut closed, mut gone_at) = (0, None);
    for tick in 0..80 {
        let (survey, _) = cell.tick();
        let held = cell.volume(1);
        let latest = held.latest_entry(owner).map(|(_, entry)| entry.kind);
        let named = cell.shard(1).standby == Some(owner);
        match latest {
            Some(EventKind::Ended) => {
                assert!(
                    !named,
                    "tick {tick}: the deposed host named while its entry is ended"
                );
                assert_eq!(
                    state_of(survey.plan(), 1),
                    (ShardState::Closed, Some(Blocker::AttachClosed)),
                    "tick {tick}"
                );
                closed += 1;
            }
            _ => {
                gone_at.get_or_insert(tick);
            }
        }
    }
    assert!(
        closed > 0,
        "the shard read Closed while the deposed entry was ended"
    );
    let gone_at = gone_at.expect("the deposed entry went gone");
    assert_eq!(
        cell.volume(1)
            .latest_entry(owner)
            .map(|(_, entry)| entry.kind),
        Some(EventKind::Gone)
    );
    assert!(
        gone_at > 0,
        "the entry went gone behind its settled listings"
    );
    cell.clean();
}

#[test]
fn a_nomination_whose_takeover_fails_leaves_the_shard_at_a_named_blocker_then_a_new_standby() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let config = cell.bounds.config();
    let bound = config.detach_settle_us * FENCE_PERIODS;
    let mut ended_at = None;
    for _ in 0..TICKS {
        let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        if outcomes.iter().any(advanced_end(owner)) {
            ended_at = Some(cell.now_us);
            break;
        }
    }
    let ended_at = ended_at.expect("the fence started at the nomination");
    cell.lose(standby.get());
    let (survey, _) = cell.tick();
    assert_eq!(
        state_of(survey.plan(), 1),
        (ShardState::StandbyUnknown, Some(Blocker::LossUnconfirmed)),
        "the shard names its blocker on the survey after the standby's loss"
    );
    while !(state_of(cell.survey().plan(), 1).0 == ShardState::Protected
        && cell.shard(1).standby.is_some_and(|named| named != standby))
    {
        assert!(
            cell.now_us <= ended_at + bound,
            "no standby within the bound"
        );
        cell.tick();
    }
    assert_eq!(cell.shard(1).owner, owner);
    assert!(
        cell.volume(1).live(owner).is_none(),
        "the fenced owner takes no attach back"
    );
    cell.clean();
}

fn ticks_to(
    cell: &mut Cell,
    standby: Host,
    entry: impl Fn(&Cell) -> VolumeEntry,
    ticks: usize,
) -> Vec<Outcome> {
    let mut all = Vec::new();
    for _ in 0..ticks {
        let entry = entry(cell);
        let survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        all.extend(cell.actuate(&survey));
        cell.after_actuate();
    }
    all
}

#[test]
fn a_listing_row_that_is_no_instance_id_holds_the_owners_mark_back() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    cell.lose(owner.get());
    run(&mut cell, Some(standby), TICKS, |cell| {
        detach_calls(cell, owner) > 0
    });
    assert!(
        detach_calls(&cell, owner) > 0,
        "no detach within {TICKS} ticks"
    );
    assert!(!listed(&cell, owner));
    let volume = cell.shard(1).active;
    let row = |cell: &mut Cell, edit: &dyn Fn(&mut Vec<String>)| {
        let rows = cell.fixture.world.volumes.iter_mut();
        rows.filter(|row| row.volume == volume)
            .for_each(|row| edit(&mut row.attachments));
    };
    row(&mut cell, &|attachments| attachments.push(String::new()));
    run(&mut cell, Some(standby), 120, |cell| {
        marked(&cell.volume(1), owner)
    });
    assert!(
        !marked(&cell.volume(1), owner),
        "a mark under a listing that holds a row with no instance ID"
    );
    row(&mut cell, &|attachments| {
        attachments.retain(|id| !id.is_empty())
    });
    run(&mut cell, Some(standby), TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    assert!(
        marked(&cell.volume(1), owner),
        "no mark once the row is gone"
    );
}

#[test]
fn an_end_planned_over_a_record_that_moved_since_the_survey_ends_nothing() {
    use crate::failover::records::Record;
    use crate::storage::store::{Store, Write};
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    cell.lose(owner.get());
    let ends = |survey: &Survey| {
        let steps = survey.plan().steps.iter();
        steps
            .clone()
            .any(|step| matches!(step, Step::End { host, .. } if *host == owner))
    };
    let mut planned = None;
    for _ in 0..TICKS {
        let entry = nomination(&cell, FRESH_US);
        let survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        if ends(&survey) {
            planned = Some(survey);
            break;
        }
        cell.actuate(&survey);
        cell.after_actuate();
    }
    let survey = planned.expect("an end of the owner within the ticks");
    let key = Key::Shard(cell.shard(1).shard);
    let item = cell.store().0.borrow().current(&key).cloned().unwrap();
    let mut record = ShardRecord::decode(&item.value).unwrap();
    record.attempts += 1;
    let write = Write::Exact {
        expect: item.version,
        value: record.encode(),
    };
    let mut raw = cell.store().clone();
    let wrote = Store::write(&mut raw, &key, &write);
    assert!(matches!(
        wrote,
        crate::storage::store::Outcome::Committed(_)
    ));
    let outcomes = cell.actuate(&survey);
    assert!(
        cell.volume(1).live(owner).is_some(),
        "the owner's attach ended under a record that moved: {outcomes:?}"
    );
}

#[test]
fn a_named_standby_with_no_enrolled_pair_starts_no_fence_of_its_owner() {
    use crate::failover::records::Record;
    use crate::storage::store::{Store, Write};
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    cell.unenrolled = (1..=6).collect();
    let key = Key::Volume(cell.shard(1).active);
    let item = cell.store().0.borrow().current(&key).cloned().unwrap();
    let mut held = VolumeRecord::decode(&item.value).unwrap();
    held.pairs.retain(|pair| pair.host != standby);
    let write = Write::Exact {
        expect: item.version,
        value: held.encode(),
    };
    let mut raw = cell.store().clone();
    let wrote = Store::write(&mut raw, &key, &write);
    assert!(matches!(
        wrote,
        crate::storage::store::Outcome::Committed(_)
    ));
    assert!(!enrolled(&cell));
    cell.lose(owner.get());
    let outcomes = ticks_to(&mut cell, standby, |cell| nomination(cell, FRESH_US), 60);
    assert!(!outcomes.iter().any(owner_step(owner)), "{outcomes:?}");
    assert!(cell.volume(1).live(owner).is_some());
}

fn no_fence_on(change: impl Fn(&mut VolumeEntry)) {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    cell.lose(owner.get());
    let entry = |cell: &Cell| {
        let mut entry = nomination(cell, FRESH_US);
        change(&mut entry);
        entry
    };
    let outcomes = ticks_to(&mut cell, standby, entry, 60);
    assert!(!outcomes.iter().any(owner_step(owner)), "{outcomes:?}");
    assert!(cell.volume(1).live(owner).is_some());
}

#[test]
fn a_refused_restart_in_the_standbys_report_starts_no_fence() {
    no_fence_on(|entry| entry.recovery.kind = Some(RecoveryKind::Restart));
}

#[test]
fn a_completed_takeover_in_the_standbys_report_starts_no_fence() {
    no_fence_on(|entry| entry.recovery.outcome = Some(RecoveryOutcome::Completed));
}

#[test]
fn an_attempt_of_unknown_outcome_in_the_standbys_report_starts_no_fence() {
    no_fence_on(|entry| entry.recovery.outcome = None);
}

#[test]
fn an_unrecorded_entry_in_the_standbys_report_starts_no_fence() {
    no_fence_on(|entry| entry.role = Some(RecordedRole::Unrecorded));
}

fn bystander(cell: &Cell) -> Host {
    let record = cell.shard(1);
    let named = |host: Host| host == record.owner || Some(host) == record.standby;
    let mut hosts = (1..=6).filter_map(Host::new);
    hosts.find(|&host| !named(host)).unwrap()
}

fn fill(cell: &Cell, host: Host) {
    use crate::failover::records::{ERA, MAX_EVENTS};
    plant_volume(cell, 1, |held| {
        while held.events.len() < MAX_EVENTS {
            held.push(EventKind::Detach, host, ERA).unwrap();
        }
    });
}

fn attachments(cell: &mut Cell) -> &mut Vec<String> {
    let active = cell.shard(1).active;
    let mut rows = cell.fixture.world.volumes.iter_mut();
    let row = rows.find(|row| row.volume == active).unwrap();
    &mut row.attachments
}

fn alarmed(owner: Host, reason: Reason) -> impl Fn(&Outcome) -> bool {
    move |outcome: &Outcome| owner_step(owner)(outcome) && outcome.verdict == Verdict::Alarm(reason)
}

#[test]
fn a_full_record_with_no_gone_entry_to_shed_refuses_the_fence_s_end_by_name() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    fill(&cell, bystander(&cell));
    let mut outcomes = Vec::new();
    for _ in 0..40 {
        outcomes.extend(nominated_tick(&mut cell, standby, FRESH_US).1);
    }
    assert!(!outcomes.iter().any(advanced_end(owner)), "{outcomes:?}");
    assert!(
        outcomes.iter().any(alarmed(owner, Reason::EntryCap)),
        "{outcomes:?}"
    );
    assert!(cell.volume(1).live(owner).is_some());
    assert_eq!(detach_calls(&cell, owner), 0);
    cell.clean();
}

#[test]
fn a_mark_the_full_record_refuses_behind_the_end_and_the_detach_alarms_fence_at_the_bound() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby;
    let fence_us = super::config::bounds().fence_us();
    cell.lose(owner.get());
    run(&mut cell, standby, TICKS, |cell| {
        detach_calls(cell, owner) > 0
    });
    assert_eq!(detach_calls(&cell, owner), 1);
    fill(&cell, bystander(&cell));
    let from = cell.now_us;
    let seen = run(&mut cell, standby, TICKS, |cell| {
        cell.now_us > from + 2 * fence_us
    });
    assert!(!marked(&cell.volume(1), owner));
    let alarm = first_at(&seen, alarmed(owner, Reason::Fence)).expect("the fence's alarm");
    assert!(
        alarm <= from + 2 * fence_us,
        "the alarm at {alarm}, the fill at {from}"
    );
    cell.clean();
}

#[test]
fn a_kept_listing_the_record_stops_admitting_is_taken_again_and_the_mark_follows() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby;
    let third = bystander(&cell);
    let bound = instance(third.get());
    plant_volume(&cell, 1, |held| {
        let seq = held.push(EventKind::Attach, third, crate::failover::records::ERA);
        let entry = held.events.iter_mut().find(|entry| Some(entry.seq) == seq);
        entry.unwrap().instance = Some(bound);
    });
    attachments(&mut cell).push(bound.as_str().to_owned());
    cell.enroll_listed();
    plant_volume(&cell, 1, |held| {
        let entry = held.events.iter_mut().rfind(|entry| entry.host == third);
        entry.unwrap().kind = EventKind::Ended;
    });
    assert!(cell.volume(1).records_pair_of(third));
    cell.drops = false;
    cell.lose(owner.get());
    let kept =
        |cell: &Cell| detach_calls(cell, owner) > 0 && !listed(cell, owner) && listed(cell, third);
    run(&mut cell, standby, TICKS, kept);
    let config = cell.bounds.config();
    let first = cell.now_us + config.detach_settle_us + 3 * config.tick_us;
    while cell.now_us < first {
        nominated_tick(&mut cell, standby.unwrap(), FRESH_US);
    }
    assert!(!marked(&cell.volume(1), owner));
    plant_volume(&cell, 1, |held| {
        let entry = held.events.iter_mut().rfind(|entry| entry.host == third);
        entry.unwrap().kind = EventKind::Gone;
        held.pairs.retain(|pair| pair.host != third);
    });
    attachments(&mut cell).retain(|id| id != bound.as_str());
    run(&mut cell, standby, TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    assert!(
        marked(&cell.volume(1), owner),
        "no mark within {TICKS} ticks"
    );
    cell.clean();
}

#[test]
fn an_instance_that_lists_behind_a_standing_mark_is_detached_again_under_the_fence_s_alarm() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby;
    cell.lose(owner.get());
    run(&mut cell, standby, TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    assert!(marked(&cell.volume(1), owner));
    assert_eq!(detach_calls(&cell, owner), 1);
    let active = cell.shard(1).active;
    let mut rows = cell.fixture.world.volumes.iter_mut();
    let row = rows.find(|row| row.volume == active).unwrap();
    row.attachments
        .push(instance(owner.get()).as_str().to_owned());
    let (_, outcomes) = cell.tick();
    let detached = |outcome: &Outcome| {
        requested(owner)(outcome) && outcome.verdict == Verdict::Alarm(Reason::Fence)
    };
    assert!(outcomes.iter().any(detached), "{outcomes:?}");
    assert_eq!(detach_calls(&cell, owner), 2);
    assert!(marked(&cell.volume(1), owner), "the mark stands");
    cell.clean();
}

#[test]
fn fenced_takeover_cycles_on_one_volume_end_at_a_named_refusal_and_no_silent_block() {
    use crate::failover::records::MAX_EVENTS;
    let (mut cell, _) = fenced_cell();
    let (mut cycles, mut refused) = (0, None);
    while cycles <= MAX_EVENTS && refused.is_none() {
        let owner = cell.shard(1).owner;
        let Some(standby) = cell.shard(1).standby else {
            cell.run_until(TICKS, enrolled);
            assert!(enrolled(&cell), "cycle {cycles}: no standby enrolled");
            continue;
        };
        if !enrolled(&cell) {
            cell.run_until(TICKS, enrolled);
            continue;
        }
        let seen = run(&mut cell, Some(standby), TICKS, |cell| {
            marked(&cell.volume(1), owner)
        });
        let named = |outcome: &Outcome| {
            owner_step(owner)(outcome)
                && matches!(
                    outcome.verdict,
                    Verdict::Alarm(Reason::EntryCap | Reason::Fence)
                )
        };
        let alarm = seen
            .iter()
            .flat_map(|(_, outcomes)| outcomes)
            .find(|o| named(o));
        match marked(&cell.volume(1), owner) {
            true => {
                take_over(&cell, 1);
                cycles += 1;
            }
            false => refused = alarm.map(|outcome| outcome.verdict),
        }
        assert!(
            marked(&cell.volume(1), owner) || refused.is_some(),
            "cycle {cycles}: the fence of {owner:?} stopped with no mark and no named refusal"
        );
    }
    let named = matches!(
        refused,
        Some(Verdict::Alarm(Reason::EntryCap | Reason::Fence))
    );
    assert!(named, "{cycles} cycles: {refused:?}");
    assert!(cycles > 1, "{cycles}");
    cell.clean();
}

fn fence_steps(survey: &Survey, owner: Host) -> (bool, bool) {
    let of = |step: &&Step| step.shard().get() == 1;
    let mut steps = survey.plan().steps.iter().filter(of);
    let end = steps
        .clone()
        .any(|step| matches!(*step, Step::End { host, .. } if host == owner));
    let release =
        steps.any(|step| matches!(*step, Step::ReleaseAttach { host, .. } if host == owner));
    (end, release)
}

/// `awaits_flip` samples shard 1 before the tick so the test can pair the next survey's plan with the records it
/// read.
fn awaits_flip(cell: &Cell) -> bool {
    use super::replace::receipt;
    use crate::failover::loss::Phase;
    let record = cell.shard(1);
    let Some(held) = receipt(cell, 1).filter(|held| held.request.generation > record.generation)
    else {
        return false;
    };
    let named = (record.spare).is_some_and(|(spare, _)| held.phase == Phase::Created(spare));
    named && (!held.held || held.fence.is_some())
}

fn nominated_step(cell: &mut Cell, owner: Host) -> ((bool, bool), bool, Vec<Outcome>) {
    let awaits = awaits_flip(cell);
    let (survey, outcomes) = match cell.shard(1).standby {
        Some(standby) => nominated_tick(cell, standby, FRESH_US),
        None => cell.tick(),
    };
    (fence_steps(&survey, owner), awaits, outcomes)
}

/// ONE-FENCE (`flip_awaits` in `zone_loop::plan`): abandoning shard 1's spare reopens the takeover fence for the
/// owner's `End` on the next survey.
#[test]
fn an_abandoned_spare_gives_the_owner_s_end_back_to_the_takeover_fence() {
    use super::replace::{flipped, lost_zone, named};
    use super::turns::replace_of;
    use crate::failover::zone_loop::replace::Replaced;
    let (mut cell, lost) = lost_zone();
    let owner = cell.shard(1).owner;
    named(&mut cell);
    let host = cell.shard(1).spare.map(|(_, host)| host).unwrap();
    let mut rows = Vec::new();
    while !flipped(&cell, &lost) && rows.len() < TICKS {
        let (steps, awaits, outcomes) = nominated_step(&mut cell, owner);
        let replaced = replace_of(&outcomes, 1).and_then(|outcome| outcome.replaced);
        let ended = outcomes.iter().any(advanced_end(owner));
        rows.push((steps, awaits, replaced, ended));
        if matches!(replaced, Some(Replaced::Fenced(_))) && !cell.silent.contains(&host.get()) {
            cell.lose(host.get());
        }
    }
    assert!(flipped(&cell, &lost), "no flip within {TICKS} ticks");
    let abandon = (rows.iter())
        .position(|row| row.2 == Some(Replaced::Abandoned))
        .expect("the abandon");
    let awaited: Vec<bool> = rows.iter().map(|row| row.1).collect();
    assert!(
        awaited[..=abandon].iter().all(|&awaits| awaits),
        "{awaited:?}"
    );
    assert!(
        !awaited[abandon + 1],
        "the next attempt names no spare at once"
    );
    for (at, row) in rows.iter().enumerate() {
        if row.1 {
            assert_eq!(row.0, (false, false), "survey {at}: {rows:?}");
        }
    }
    assert_eq!(
        (rows[abandon + 1].0, rows[abandon + 1].3),
        ((true, false), true),
        "the survey behind the abandon ends the owner's attach: {rows:?}"
    );
    let renamed = (rows.iter().skip(abandon + 1)).position(|row| row.1);
    assert!(renamed.is_some(), "the next attempt's spare is named");
    cell.clean();
}

/// The helper writes the modified shard 1 record directly to the store.
fn plant_shard(cell: &Cell, change: impl FnOnce(&mut ShardRecord)) {
    use crate::storage::store::{Outcome as Written, Store, Tracked, Write};
    let key = Key::Shard(super::actuate::shard(1));
    let mut store = cell.store().clone();
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let mut planted = cell.shard(1);
    change(&mut planted);
    let write = Write::Exact {
        expect: item.version,
        value: planted.encoded(&key).unwrap(),
    };
    let written = store.write(&key, &write);
    assert!(matches!(written, Written::Committed(_)), "{written:?}");
}

#[test]
fn a_landed_flip_gives_the_owner_s_end_back_to_the_takeover_fence() {
    use super::actuate::plant_record;
    use super::replace::{flipped, lost_zone, named};
    use crate::failover::records::RecordedPair;
    let (mut cell, lost) = lost_zone();
    let (owner, standby) = (lost.owner, lost.standby.unwrap());
    let displaced = cell.volume(1);
    let seq = displaced.live(standby).unwrap();
    let era = displaced.event(seq).unwrap().era;
    let pair = displaced.enrolled(standby).unwrap();
    named(&mut cell);
    let mut rows = Vec::new();
    while !flipped(&cell, &lost) && rows.len() < TICKS {
        let (steps, awaits, _) = nominated_step(&mut cell, owner);
        rows.push((steps, awaits));
    }
    assert!(flipped(&cell, &lost), "no flip within {TICKS} ticks");
    assert!(
        rows.iter().all(|row| row == &((false, false), true)),
        "{rows:?}"
    );
    let flipped = cell.shard(1);
    plant_record(&cell, flipped.active, |held| {
        let attach = held.next;
        held.push(EventKind::Attach, standby, era).unwrap();
        let entry = held
            .events
            .iter_mut()
            .find(|event| event.seq == attach)
            .unwrap();
        entry.instance = Some(instance(standby.get()));
        let host = standby;
        held.pairs.push(RecordedPair { host, pair, attach });
    });
    plant_shard(&cell, |record| {
        record.attempts = 1;
        record.standby = Some(standby);
    });
    assert!(!awaits_flip(&cell));
    let (survey, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(fence_steps(&survey, flipped.owner), (true, false));
}
