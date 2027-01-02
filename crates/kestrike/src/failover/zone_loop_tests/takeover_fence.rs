use crate::failover::reconcile::Readiness;
use crate::failover::records::{EventKind, Host, ShardRecord, VolumeRecord};
use crate::failover::report::tests::bare;
use crate::failover::report::{
    Phase as OwnerPhase, RecordedRole, Recovery, RecoveryKind, RecoveryOutcome, VolumeEntry,
    held_tenure,
};
use crate::failover::retire::Target;
use crate::failover::standbys::Need;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Reclaim, Verdict};
use crate::failover::zone_loop::config::{FENCE_PERIODS, ZoneBounds};
use crate::failover::zone_loop::evidence::{HostEvidence, InstanceState};
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::status::{Blocker, EnrollPhase, ShardState};
use crate::net::ownership::Shard;
use crate::storage::store::Key;

use super::actuate::{Cell, plant_volume, take_over};
use super::directory::instance;
use super::survey::state_of;
use super::world::{AttachFault, DetachFault, Event};

pub(super) const TICKS: usize = 400;

pub(super) fn enrolled(cell: &Cell) -> bool {
    let named = cell.shard(1).standby;
    named.is_some_and(|named| cell.volume(1).enrolled(named).is_some())
}

pub(super) fn fenced_cell() -> (Cell, Host) {
    fenced_under(super::config::bounds())
}

pub(super) fn fenced_under(bounds: ZoneBounds) -> (Cell, Host) {
    let mut cell = Cell::with(6, 1, true, bounds);
    cell.fixture.waiting = true;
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

pub(super) fn listed(cell: &Cell, host: Host) -> bool {
    let instance = instance(host.get());
    cell.listed(1).iter().any(|id| id == instance.as_str())
}

/// The fixture models shard 1's standby nomination as a report of a takeover attempt refused `Unfenced`.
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
        named: Some(true),
        recovery: Recovery {
            kind: Some(RecoveryKind::Takeover),
            outcome: Some(RecoveryOutcome::Refused),
            check: Some(crate::failover::report::RecoveryCheck::Unfenced),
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

pub(super) fn first_at(
    seen: &[(u64, Vec<Outcome>)],
    wanted: impl Fn(&Outcome) -> bool,
) -> Option<u64> {
    let mut found = seen
        .iter()
        .filter(|(_, outcomes)| outcomes.iter().any(&wanted));
    found.next().map(|(at, _)| *at)
}

pub(super) fn owner_step(owner: Host) -> impl Fn(&Outcome) -> bool {
    move |outcome: &Outcome| match outcome.step {
        Step::End { host, .. } | Step::Detach { host, .. } | Step::ReleaseAttach { host, .. } => {
            host == owner
        }
        _ => false,
    }
}

pub(super) fn advanced_end(owner: Host) -> impl Fn(&Outcome) -> bool {
    move |outcome: &Outcome| {
        let end = matches!(outcome.step, Step::End { host, .. } if host == owner);
        end && outcome.verdict == Verdict::Advance
    }
}

/// The owner's fenced end waits for the second of its two listings that omit the owner.
pub(super) fn waiting_end(owner: Host) -> impl Fn(&Outcome) -> bool {
    move |outcome: &Outcome| {
        let end = matches!(outcome.step, Step::End { host, .. } if host == owner);
        end && outcome.verdict == Verdict::Wait(Reason::Settling)
    }
}

pub(super) fn requested(owner: Host) -> impl Fn(&Outcome) -> bool {
    move |outcome: &Outcome| {
        let detach = matches!(outcome.step, Step::Detach { host, .. } if host == owner);
        detach && outcome.reclaim == Some(Reclaim::DetachRequested)
    }
}

pub(super) fn verdict_of(survey: &Survey, host: Host) -> HostEvidence {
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

/// A whole survey listing that omits the volume's row, supplies another zone's rows or was read late counts as an
/// unread answer for the volume: it drops the owner's kept listing, and the mark follows two new clean listings of
/// later surveys at least `detach_settle_us` apart.
#[test]
fn a_whole_listing_that_omits_the_volume_between_the_two_clean_listings_restarts_the_mark_s_pair() {
    for unread in ["omitted", "elsewhere", "late"] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby;
        let third = free_host(&cell, &[]);
        super::takeover_set::attach(&mut cell, third);
        cell.drops = false;
        let displaced = [owner, third];
        let config = cell.bounds.config();
        let (settle, tick) = (config.detach_settle_us, config.tick_us);
        cell.lose(owner.get());
        run(&mut cell, standby, TICKS, |cell| cell.zone.clean.len() == 2);
        assert_eq!(cell.zone.clean.len(), 2, "one kept listing a host");
        let active = cell.shard(1).active;
        let world = &mut cell.fixture.world;
        match unread {
            "omitted" => {
                let rows = world.omitting(active);
                world.faults.surveys.push_back(rows);
            }
            "elsewhere" => {
                let rows = world.elsewhere();
                world.faults.surveys.push_back(rows);
            }
            _ => world.faults.late.1 = true,
        }
        let answered = cell.now_us;
        run(&mut cell, standby, 1, |_| false);
        cell.fixture.world.faults.late = (false, false);
        assert!(cell.zone.clean.is_empty(), "{unread}: a kept listing");
        let marks = |cell: &Cell| displaced.map(|host| marked(&cell.volume(1), host));
        assert_eq!(marks(&cell), [false; 2], "{unread}");
        let seen = run(&mut cell, standby, TICKS, |cell| marks(cell) == [true; 2]);
        assert_eq!(marks(&cell), [true; 2], "{unread}: the marks");
        for of in displaced {
            let released = |outcome: &Outcome| {
                let step = matches!(outcome.step, Step::ReleaseAttach { host, .. } if host == of);
                step && outcome.verdict == Verdict::Advance
            };
            let mark = first_at(&seen, released).expect("the mark's step");
            assert!(
                mark >= answered + tick + settle,
                "{unread}: the mark of {of:?} at {mark}, the unread answer at {answered}"
            );
        }
        cell.clean();
    }
}

#[test]
fn a_fence_detach_ahead_of_the_owners_end_fails_the_order_check() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby;
    let (volume, bound) = (cell.shard(1).active, instance(owner.get()));
    assert!(cell.volume(1).live(owner).is_some());
    cell.fixture.world.check_deposed(volume, bound);
    let breaks = std::mem::take(&mut cell.fixture.world.breaks);
    assert_eq!(breaks.len(), 1, "a fence detach of a live entry");
    assert!(
        breaks[0].contains("outside a takeover's fence"),
        "{breaks:?}"
    );
    cell.lose(owner.get());
    run(&mut cell, standby, TICKS, |cell| {
        cell.volume(1).ended(owner)
    });
    let held = cell.volume(1);
    let (seq, ended) = held.latest(owner).unwrap();
    assert_eq!(
        (ended.kind, ended.instance),
        (EventKind::Ended, Some(bound))
    );
    assert!(held.pinned(owner, seq).is_some());
    cell.fixture.world.check_deposed(volume, bound);
    cell.clean();
}

/// Planning the owner's End requires the active volume's survey listing to include the nominated standby's
/// instance. Until then, the owner stays attached whether live or lost; the End and the mark follow once the listing
/// shows it.
#[test]
fn a_survey_listing_that_omits_the_standby_s_instance_plans_no_end_until_it_shows_it() {
    for lost in [false, true] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let row = format!("the owner lost {lost}");
        if lost {
            cell.lose(owner.get());
        }
        let seq = cell.volume(1).live(owner).unwrap();
        let own = instance(standby.get()).as_str().to_owned();
        attachments(&mut cell).retain(|id| *id != own);
        let mut outcomes = Vec::new();
        for _ in 0..40 {
            let (survey, seen) = nominated_tick(&mut cell, standby, FRESH_US);
            assert!(!plans_end(&survey, owner), "{row}");
            outcomes.extend(seen);
            attachments(&mut cell).retain(|id| *id != own);
        }
        assert!(
            !outcomes.iter().any(owner_step(owner)),
            "{row}: {outcomes:?}"
        );
        assert_eq!(cell.volume(1).live(owner), Some(seq), "{row}");
        assert_eq!(detach_calls(&cell, owner), 0, "{row}");
        attachments(&mut cell).push(own);
        let seen = run(&mut cell, Some(standby), TICKS, |cell| {
            marked(&cell.volume(1), owner)
        });
        let ended = seen.iter().flat_map(|(_, outcomes)| outcomes);
        assert!(ended.clone().any(advanced_end(owner)), "{row}: no End");
        assert!(marked(&cell.volume(1), owner), "{row}: no mark");
        cell.clean();
    }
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

pub(super) fn plans_end(survey: &Survey, owner: Host) -> bool {
    let steps = survey.plan().steps.iter();
    steps
        .clone()
        .any(|step| matches!(*step, Step::End { host, .. } if host == owner))
}

#[test]
fn a_takeover_attempt_entry_outside_a_waiting_standby_s_shape_starts_no_fence() {
    use crate::failover::serving::State as ServingState;
    let standing = Some(OwnerPhase::Standby);
    let shapes = [
        (Some(OwnerPhase::Serving), None, Some(true)),
        (None, None, Some(true)),
        (standing, Some(ServingState::Serving), Some(true)),
        (standing, None, Some(false)),
        (standing, None, None),
        (standing, None, Some(true)),
    ];
    for (phase, serving, named) in shapes {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let mut outcomes = Vec::new();
        for _ in 0..40 {
            let entry = VolumeEntry {
                phase,
                serving,
                named,
                ..nomination(&cell, FRESH_US)
            };
            let survey = cell.survey_of(|number| match number == standby.get() {
                true => vec![entry],
                false => Vec::new(),
            });
            outcomes.extend(cell.actuate(&survey));
            cell.after_actuate();
        }
        let fences = (phase, serving, named) == (standing, None, Some(true));
        let ended = outcomes.iter().any(advanced_end(owner));
        let shape = format!("{phase:?} {serving:?} {named:?}");
        assert_eq!(ended, fences, "{shape}: {outcomes:?}");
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

/// At actuation, the nomination check adds the time since the survey to the reported age. Within one tick, `End`
/// advances when `elapsed_us == budget_us`, and one microsecond later it waits `Moved` with the owner live.
#[test]
fn an_end_actuated_past_the_nomination_s_remaining_budget_keeps_the_owner_live() {
    let silent_us = super::config::bounds().silent_us();
    for late in [false, true] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let tick_us = cell.bounds.config().tick_us;
        let seq = cell.volume(1).live(owner).unwrap();
        let age_us = silent_us - tick_us / 2;
        let entry = nomination(&cell, Some(age_us));
        let survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        assert!(
            plans_end(&survey, owner),
            "late {late}: the survey plans the End"
        );
        let budget_us = silent_us - held_of(&survey, standby) - age_us;
        let elapsed_us = budget_us + u64::from(late);
        assert!(
            elapsed_us < tick_us,
            "late {late}: {elapsed_us} within one tick"
        );
        cell.now_us += elapsed_us;
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        let ended = outcomes.iter().any(advanced_end(owner));
        assert_eq!(ended, !late, "late {late}: {outcomes:?}");
        if late {
            let moved = |outcome: &Outcome| {
                matches!(outcome.step, Step::End { host, .. } if host == owner)
                    && outcome.verdict == Verdict::Wait(Reason::Moved)
            };
            assert!(outcomes.iter().any(moved), "{outcomes:?}");
            assert_eq!(cell.volume(1).live(owner), Some(seq), "an End");
            assert_eq!(detach_calls(&cell, owner), 0);
        }
        cell.clean();
    }
}

/// An `End` whose nomination's budget has passed waits `Moved` ahead of its reading of the listing. So a stray
/// attachment raises the foreign alarm at the budget's last microsecond and raises none one microsecond later.
#[test]
fn an_end_past_the_nomination_s_budget_waits_moved_ahead_of_the_foreign_alarm() {
    let silent_us = super::config::bounds().silent_us();
    for (late_us, expected) in [
        (0, Verdict::Alarm(Reason::Foreign)),
        (1, Verdict::Wait(Reason::Moved)),
    ] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let seq = cell.volume(1).live(owner).unwrap();
        attachments(&mut cell).push(instance(9).as_str().to_owned());
        let age_us = silent_us - cell.bounds.config().tick_us / 2;
        let entry = nomination(&cell, Some(age_us));
        let survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        assert!(plans_end(&survey, owner), "{late_us}: the planned End");
        let budget_us = silent_us - held_of(&survey, standby) - age_us;
        cell.now_us += budget_us + late_us;
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        let end =
            |outcome: &&Outcome| matches!(outcome.step, Step::End { host, .. } if host == owner);
        let verdicts: Vec<Verdict> = (outcomes.iter().filter(end))
            .map(|outcome| outcome.verdict)
            .collect();
        assert_eq!(verdicts, [expected], "{late_us}: {outcomes:?}");
        assert_eq!(cell.volume(1).live(owner), Some(seq), "{late_us}: an End");
        assert_eq!(detach_calls(&cell, owner), 0, "{late_us}");
    }
}

#[test]
fn an_end_whose_clock_passes_the_nomination_s_budget_behind_the_entry_reading_keeps_the_owner_live()
{
    let silent_us = super::config::bounds().silent_us();
    let tick_us = super::config::bounds().config().tick_us;
    for (past_us, wanted) in [
        (0, None),
        (1, Some(Reason::Moved)),
        (tick_us, Some(Reason::Overrun)),
    ] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let seq = cell.volume(1).live(owner).unwrap();
        let age_us = silent_us - tick_us / 2;
        let entry = nomination(&cell, Some(age_us));
        let survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        assert!(plans_end(&survey, owner), "{past_us}");
        let budget_us = silent_us - held_of(&survey, standby) - age_us;
        assert!(budget_us + 1 < tick_us, "{budget_us}");
        cell.stall_us = Some(match past_us {
            past_us if past_us < tick_us => budget_us + past_us,
            past_us => past_us,
        });
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        let ended = outcomes.iter().any(advanced_end(owner));
        assert_eq!(ended, wanted.is_none(), "{past_us}: {outcomes:?}");
        if let Some(reason) = wanted {
            let waits = |outcome: &Outcome| {
                matches!(outcome.step, Step::End { host, .. } if host == owner)
                    && outcome.verdict == Verdict::Wait(reason)
            };
            assert!(outcomes.iter().any(waits), "{past_us}: {outcomes:?}");
            assert_eq!(cell.volume(1).live(owner), Some(seq), "{past_us}");
            assert_eq!(detach_calls(&cell, owner), 0, "{past_us}");
        }
    }
}

#[test]
fn an_end_whose_nomination_expires_inside_the_tick_leaves_the_tick_s_write_to_the_next_step() {
    for at_entry in [false, true] {
        expired_end_leaves_the_write(at_entry);
    }
}

fn expired_end_leaves_the_write(at_entry: bool) {
    let (mut cell, owner, standby) = beside_a_failing_issue(1);
    let bounds = cell.bounds.clone();
    let (silent_us, tick_us) = (bounds.silent_us(), bounds.config().tick_us);
    let age_us = silent_us - tick_us / 2;
    let entry = nomination(&cell, Some(age_us));
    let survey = cell.survey_of(|number| match number == standby.get() {
        true => vec![entry],
        false => Vec::new(),
    });
    assert!(plans_end(&survey, owner));
    let budget_us = silent_us - held_of(&survey, standby) - age_us;
    assert!(budget_us + 1 < tick_us, "{budget_us}");
    match at_entry {
        true => cell.lag_us = budget_us + 1,
        false => cell.stall_us = Some(budget_us + 1),
    }
    let outcomes = cell.actuate(&survey);
    let moved = |outcome: &Outcome| {
        matches!(outcome.step, Step::End { host, .. } if host == owner)
            && outcome.verdict == Verdict::Wait(Reason::Moved)
    };
    assert!(outcomes.iter().any(moved), "{at_entry}: {outcomes:?}");
    assert_eq!(second(&outcomes), UNKNOWN, "{at_entry}: {outcomes:?}");
}

const UNKNOWN: Option<Verdict> = Some(Verdict::Wait(Reason::Unknown));

fn second(outcomes: &[Outcome]) -> Option<Verdict> {
    super::turns::replace_of(outcomes, 2).map(|step| step.verdict)
}

fn beside_a_failing_issue(writes: u32) -> (Cell, Host, Host) {
    let mut config = super::config::config_of(8);
    config.writes_per_tick = writes;
    let bounds = config.validate().unwrap();
    let mut cell = Cell::with(6, 2, true, bounds);
    cell.fixture.waiting = true;
    cell.run_until(160, |cell| enrolled(cell) && cell.designated());
    let owner = cell.shard(1).owner;
    let standby = cell.shard(1).standby.unwrap();
    let other = cell.shard(2);
    let layout = crate::failover::sim::layout();
    super::replace::open_with(&mut cell, &other, layout, true);
    (cell.fixture.world).volume(other.active, super::observe::error());
    let receipt = Key::Replacement(super::actuate::shard(2));
    cell.faults.borrow_mut().unwritten.push(receipt);
    let failing = (0..20).any(|_| second(&cell.tick().1) == UNKNOWN);
    assert!(failing, "shard 2's issue write fails");
    (cell, owner, standby)
}

/// The owner's end waits a settle time for its second listing at one write a tick, and shard 2's failing write runs
/// behind it on that tick. An end that keeps the write it waits with holds back the zone's other writes all that time.
#[test]
fn an_end_that_waits_for_its_second_listing_leaves_the_tick_s_write_to_the_next_step() {
    let (mut cell, owner, standby) = beside_a_failing_issue(1);
    let active = cell.shard(1).active;
    for host in [owner, standby] {
        cell.fixture.world.detach(active, instance(host.get()));
    }
    let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
    assert!(outcomes.iter().any(waiting_end(owner)), "{outcomes:?}");
    assert_eq!(second(&outcomes), UNKNOWN, "{outcomes:?}");
}

#[test]
fn an_end_whose_newest_listing_omits_an_earlier_sighting_leaves_the_tick_s_write_to_the_next_step()
{
    let (mut cell, owner, standby) = beside_a_failing_issue(2);
    let volume = cell.shard(1).active;
    let other = cell.shard(2);
    let taken: Vec<Host> = [Some(other.owner), other.standby]
        .into_iter()
        .flatten()
        .collect();
    let third = free_host(&cell, &taken);
    plant_volume(&cell, 1, |held| {
        let era = crate::failover::records::ERA;
        let seq = held.push(EventKind::Attach, third, era).unwrap();
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        let entry = entry.unwrap();
        (entry.kind, entry.instance) = (EventKind::Ended, Some(instance(third.get())));
    });
    cell.fixture.world.attach(volume, instance(third.get()));
    let entry = nomination(&cell, FRESH_US);
    let mut survey = cell.survey_of(|number| match number == standby.get() {
        true => vec![entry],
        false => Vec::new(),
    });
    let end = |step: &Step| matches!(step, Step::End { host, .. } if *host == owner);
    let detach = |step: &Step| matches!(step, Step::Detach { host, .. } if *host == third);
    let steps = &mut survey.edit().plan.steps;
    let ended = steps.iter().position(end).expect("the owner's End");
    let detached = steps
        .iter()
        .position(detach)
        .expect("the third host's Detach");
    if ended < detached {
        steps.swap(ended, detached);
    }
    let own = instance(owner.get());
    let surveyed = cell.listed(1);
    assert!(surveyed.iter().any(|id| id == own.as_str()), "{surveyed:?}");
    let later: Vec<String> = (surveyed.into_iter())
        .filter(|id| id != own.as_str())
        .collect();
    let answers = &mut cell.fixture.world.faults.answers;
    answers.insert(volume, [Ok(later)].into());
    let outcomes = cell.actuate(&survey);
    let unread = &cell.fixture.world.faults.answers[&volume];
    assert!(unread.is_empty(), "one step read the volume");
    let moved =
        |outcome: &Outcome| end(&outcome.step) && outcome.verdict == Verdict::Wait(Reason::Moved);
    assert!(outcomes.iter().any(moved), "{outcomes:?}");
    assert_eq!(second(&outcomes), UNKNOWN, "{outcomes:?}");
}

fn held_of(survey: &Survey, host: Host) -> u64 {
    let zone = survey.observation().zone.as_ref().ok().unwrap();
    let view = zone.hosts.iter().find(|view| view.entry.host == host);
    view.unwrap().held_us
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
    let successor = cell.shard(1).standby.unwrap();
    assert_ne!(successor, standby);
    let standby = successor;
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
fn a_nomination_at_the_owners_earlier_attempt_count_starts_no_fence_of_its_bumped_record() {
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

/// The entry of the deposed host ended by the fence. `named`, the record also names that host standby, as a
/// designation that crossed the end leaves it. Its entry goes gone in both forms, and the host is no candidate while
/// its last report shows a serving machine.
#[test]
fn a_deposed_host_whose_last_report_shows_a_serving_machine_is_no_candidate_behind_its_gone_entry()
{
    for named in [false, true] {
        let (mut cell, owner) = fenced_cell();
        let (lost, standby) = (cell.shard(1), cell.shard(1).standby.unwrap());
        run(&mut cell, Some(standby), TICKS, |cell| {
            marked(&cell.volume(1), owner)
        });
        let others = (1..=6).filter(|&number| ![owner.get(), standby.get()].contains(&number));
        others.for_each(|number| cell.lose(number));
        take_over(&cell, 1);
        if named {
            plant_shard(&cell, |record| record.standby = Some(owner));
        }
        let serving = VolumeEntry {
            shard: lost.shard,
            tenure: held_tenure(Target::of(&lost)),
            phase: Some(OwnerPhase::Serving),
            serving: Some(crate::failover::serving::State::Serving),
            ..bare(lost.active.as_str(), RecordedRole::Owner)
        };
        let latest = |cell: &Cell| cell.volume(1).latest_entry(owner).map(|(_, e)| e.kind);
        for tick in 0..80 {
            let survey = cell.survey_of(|number| match number == owner.get() {
                true => vec![serving],
                false => Vec::new(),
            });
            assert_eq!(
                state_of(survey.plan(), 1),
                (ShardState::NoCandidate, Some(Blocker::NoEligibleHost)),
                "tick {tick}, behind the entry's {:?}",
                latest(&cell)
            );
            cell.actuate(&survey);
            cell.after_actuate();
        }
        assert_eq!(latest(&cell), Some(EventKind::Gone));
        assert_eq!(cell.shard(1).standby, named.then_some(owner));
        let (survey, _) = cell.tick();
        let (need, phase) = (Need::Standby, EnrollPhase::Unreserved);
        assert_eq!(
            state_of(survey.plan(), 1),
            (
                ShardState::Enrolling {
                    need,
                    phase,
                    host: owner
                },
                Some(Blocker::NoEligibleHost)
            ),
            "a report that shows no serving machine makes the host the candidate, and the zone host hold stops its new attach"
        );
        cell.clean();
    }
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

pub(super) fn ticks_to(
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
    no_fence_on(|entry| {
        (entry.recovery.outcome, entry.recovery.check) = (Some(RecoveryOutcome::Completed), None);
    });
}

#[test]
fn an_attempt_of_unknown_outcome_in_the_standbys_report_starts_no_fence() {
    no_fence_on(|entry| {
        entry.recovery.outcome = None;
        let check = entry.recovery.check;
        assert_eq!(
            check,
            Some(crate::failover::report::RecoveryCheck::Unfenced)
        );
    });
}

#[test]
fn an_unrecorded_entry_in_the_standbys_report_starts_no_fence() {
    no_fence_on(|entry| entry.role = Some(RecordedRole::Unrecorded));
}

pub(super) fn bystander(cell: &Cell) -> Host {
    free_host(cell, &[])
}

pub(super) fn fill(cell: &Cell, host: Host) {
    fill_to(cell, host, crate::failover::records::MAX_EVENTS);
}

pub(super) fn fill_to(cell: &Cell, host: Host, len: usize) {
    use crate::failover::records::ERA;
    plant_volume(cell, 1, |held| {
        while held.events.len() < len {
            held.push(EventKind::Detach, host, ERA).unwrap();
        }
    });
}

pub(super) fn attachments(cell: &mut Cell) -> &mut Vec<String> {
    let active = cell.shard(1).active;
    let mut rows = cell.fixture.world.volumes.iter_mut();
    let row = rows.find(|row| row.volume == active).unwrap();
    &mut row.attachments
}

pub(super) fn alarmed(owner: Host, reason: Reason) -> impl Fn(&Outcome) -> bool {
    move |outcome: &Outcome| owner_step(owner)(outcome) && outcome.verdict == Verdict::Alarm(reason)
}

pub(super) fn end_alarmed(owner: Host, reason: Reason) -> impl Fn(&Outcome) -> bool {
    move |outcome: &Outcome| {
        let end = matches!(outcome.step, Step::End { host, .. } if host == owner);
        end && outcome.verdict == Verdict::Alarm(reason)
    }
}

/// While the listing includes the stray instance, the owner's fenced `End` raises `Reason::Foreign` at least once
/// in each phase, while the owner is paused and after it returns, and the owner's entry stays live. Once the
/// listing drops the stray instance, the owner's `End` advances before the detach request, and the fence marks the
/// owner.
#[test]
fn a_stray_attachment_at_a_paused_owner_s_loss_keeps_the_owner_live_under_the_end_s_foreign_alarm()
{
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let stray = instance(9).as_str().to_owned();
    attachments(&mut cell).push(stray.clone());
    cell.silent.push(owner.get());
    reach_verdict(&mut cell, owner, HostEvidence::Unknown);
    let live = cell.volume(1).live(owner);
    assert!(live.is_some(), "the paused owner's attach is live");
    let paused = run(&mut cell, Some(standby), 40, |_| false);
    cell.silent.retain(|silent| *silent != owner.get());
    let returned = run(&mut cell, Some(standby), 40, |_| false);
    for (phase, seen) in [("paused", &paused), ("returned", &returned)] {
        let outcomes: Vec<&Outcome> = seen.iter().flat_map(|(_, outcomes)| outcomes).collect();
        let no_end = !outcomes.iter().any(|outcome| advanced_end(owner)(outcome));
        assert!(no_end, "{phase}: {outcomes:?}");
        let stopped = |outcome: &&Outcome| end_alarmed(owner, Reason::Foreign)(outcome);
        assert!(outcomes.iter().any(stopped), "{phase}: {outcomes:?}");
    }
    assert_eq!(
        cell.volume(1).live(owner),
        live,
        "the owner's entry stays live"
    );
    assert_eq!(detach_calls(&cell, owner), 0);
    assert!(!marked(&cell.volume(1), owner));
    attachments(&mut cell).retain(|id| *id != stray);
    let seen = run(&mut cell, Some(standby), TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    assert!(
        marked(&cell.volume(1), owner),
        "no mark within {TICKS} ticks"
    );
    let end = first_at(&seen, advanced_end(owner)).unwrap();
    let detach = first_at(&seen, requested(owner)).unwrap();
    assert!(end < detach, "the end at {end}, the detach at {detach}");
    cell.clean();
}

/// The listing shows the owner's instance and omits the nominated standby's, so no survey plans the owner's fenced
/// `End`. With a stray instance beside the owner's each tick alarms `Foreign` on that end once and counts it, the
/// owner's entry stays live and no detach goes out. Without the stray no tick alarms. A plan that drops the end
/// ahead of the stray's check raises nothing in either form. The end follows once the listing is whole. Where the
/// stray stands longer, the fence's overdue alarm joins at `ZoneBounds::fence_us` behind the first nominated survey.
#[test]
fn a_stray_attachment_beside_the_owner_alarms_foreign_on_each_tick_with_no_standby_listed() {
    use crate::failover::report::alarm_tests::controls::slot;
    use crate::failover::report::status::{ALARMS, Alarmed};
    const ROUNDS: usize = 20;
    let counted = |cell: &Cell| cell.zone.telemetry.events.alarms[slot(ALARMS, Alarmed::Foreign)];
    for shown in [false, true] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let live = cell.volume(1).live(owner);
        let own = instance(standby.get()).as_str().to_owned();
        let stray = instance(9).as_str().to_owned();
        attachments(&mut cell).retain(|id| *id != own);
        if shown {
            attachments(&mut cell).push(stray.clone());
        }
        let (before, from) = (counted(&cell), cell.now_us);
        let mut rounds = ROUNDS as u64;
        for round in 0..ROUNDS {
            let (survey, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
            assert!(!plans_end(&survey, owner), "stray {shown}, round {round}");
            let alarms = outcomes
                .iter()
                .filter(|of| end_alarmed(owner, Reason::Foreign)(of));
            assert_eq!(
                alarms.count(),
                usize::from(shown),
                "stray {shown}, round {round}"
            );
            attachments(&mut cell).retain(|id| *id != own);
        }
        if shown {
            let mut waiting = cell.now_us - from;
            let overdue = |cell: &mut Cell| {
                let (_, outcomes) = nominated_tick(cell, standby, FRESH_US);
                attachments(cell).retain(|id| *id != own);
                assert!(outcomes.iter().any(end_alarmed(owner, Reason::Foreign)));
                outcomes.iter().any(end_alarmed(owner, Reason::Fence))
            };
            let bound = cell.bounds.fence_us();
            while waiting < bound {
                assert!(!overdue(&mut cell), "{waiting}");
                waiting = cell.now_us - from;
            }
            assert!(overdue(&mut cell), "{waiting}");
            rounds = (cell.now_us - from) / cell.bounds.config().tick_us;
        }
        let raised = u64::from(shown) * rounds;
        assert_eq!(u64::from(counted(&cell) - before), raised, "stray {shown}");
        assert_eq!(cell.volume(1).live(owner), live, "stray {shown}");
        assert_eq!(detach_calls(&cell, owner), 0, "stray {shown}");
        attachments(&mut cell).retain(|id| *id != stray);
        attachments(&mut cell).push(own);
        let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        assert!(outcomes.iter().any(advanced_end(owner)), "stray {shown}");
        cell.clean();
    }
}

/// A cell whose owner is lost and whose active volume lists neither the owner nor the nominated standby. The
/// provider refuses each later attach request, so the standby stays attached nowhere.
fn vacated() -> (Cell, Host, Host) {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let active = cell.shard(1).active;
    cell.lose(owner.get());
    for host in [owner, standby] {
        cell.fixture.world.detach(active, instance(host.get()));
    }
    let refused = [AttachFault::Refuse; 512];
    cell.fixture.world.faults.attach.extend(refused);
    (cell, owner, standby)
}

/// The volume lists nobody for `empty` ticks and then the owner again, which those listings can predate. Its entry
/// stays live and no detach goes out. `ahead`, the standby's `Attach` runs ahead of the end and reads a listing of
/// the volume in the end's own call; otherwise it runs behind the end. `delayed`, the survey behind those ticks is
/// empty as well, and the volume's own listing shows the owner. An end that takes two answers of one call for its
/// two listings takes the entry in the first two rows, one that counts the settle time of 30 ticks from the first
/// listing's own survey takes it in the third, and one that reads no listing in its last call takes it in the
/// fourth.
#[test]
fn an_owner_listed_again_within_a_settle_time_of_an_empty_listing_keeps_its_entry() {
    for (empty, ahead, delayed) in [
        (1, false, false),
        (1, true, false),
        (31, false, false),
        (31, false, true),
    ] {
        let row = format!("{empty} empty ticks, ahead {ahead}, delayed {delayed}");
        let (mut cell, owner, standby) = vacated();
        let (active, live) = (cell.shard(1).active, cell.volume(1).live(owner));
        assert!(live.is_some(), "{row}");
        for tick in 0..empty + 62 {
            if tick == empty {
                if delayed {
                    let stale = cell.fixture.world.volumes.clone();
                    cell.fixture.world.faults.surveys.push_back(stale);
                }
                cell.fixture.world.attach(active, instance(owner.get()));
            }
            let entry = nomination(&cell, FRESH_US);
            let mut survey = cell.survey_of(|number| match number == standby.get() {
                true => vec![entry],
                false => Vec::new(),
            });
            let planned = tick < empty + usize::from(delayed);
            assert_eq!(plans_end(&survey, owner), planned, "{row}, tick {tick}");
            let steps = &mut survey.edit().plan.steps;
            steps.sort_by_key(|step| matches!(step, Step::End { .. }) == ahead);
            if planned {
                let (first, attaches) =
                    (steps[0], |step: &Step| matches!(step, Step::Attach { .. }));
                assert_eq!(attaches(&first), ahead, "{row}: {steps:?}");
                assert!(steps.iter().any(attaches), "{row}: {steps:?}");
            }
            cell.actuate(&survey);
            cell.after_actuate();
        }
        assert_eq!(cell.volume(1).live(owner), live, "{row}");
        assert_eq!(detach_calls(&cell, owner), 0, "{row}");
    }
}

/// What tick 15 behind the first empty listing reads of the volume, or does.
#[derive(Debug, Clone, Copy)]
enum Between {
    Nobody,
    Owner,
    /// The survey's row reads in use and names no instance.
    Nameless,
    /// The survey's volume listing fails.
    Failed,
    /// The volume's own listing, which the standby's `Attach` asks, fails.
    Unanswered,
    /// A new run of the loop makes the survey.
    Start,
}

/// Both hosts have left the volume, and the owner's end goes out 31 ticks behind the first survey that plans it: the
/// next survey dates the first listing, and the second follows that date by the settle time of 30 ticks. A listing
/// that shows the owner and one that does not read each begin the pair again at tick 16. A new run plans no step for
/// 30 s, so it begins the pair at tick 18. An end that keeps its first listing across one of them goes out at tick
/// 31 in that row.
#[test]
fn an_owner_s_end_on_a_volume_both_hosts_left_waits_for_two_listings_a_settle_time_apart() {
    use crate::failover::attachments::Unlisted;
    use crate::failover::zone_loop::evidence::ListedVolumeState;
    for (between, wanted) in [
        (Between::Nobody, 31),
        (Between::Owner, 47),
        (Between::Nameless, 47),
        (Between::Failed, 47),
        (Between::Unanswered, 47),
        (Between::Start, 49),
    ] {
        let (mut cell, owner, standby) = vacated();
        let active = cell.shard(1).active;
        let mut ended = None;
        for tick in 0..80 {
            let world = &mut cell.fixture.world;
            let mut rows = world.volumes.clone();
            let row = rows.iter_mut().find(|row| row.volume == active).unwrap();
            match between {
                _ if tick != 15 => {}
                Between::Nobody => {}
                Between::Owner => {
                    row.attachments
                        .push(instance(owner.get()).as_str().to_owned());
                    row.condition.state = ListedVolumeState::InUse;
                    world.faults.surveys.push_back(rows);
                }
                Between::Nameless => {
                    row.condition.state = ListedVolumeState::InUse;
                    world.faults.surveys.push_back(rows);
                }
                Between::Failed => world.faults.volumes = true,
                Between::Unanswered => {
                    let answers = [Err(Unlisted)].into();
                    world.faults.answers.insert(active, answers);
                }
                Between::Start => cell.restart(),
            }
            let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
            cell.fixture.world.faults.volumes = false;
            if outcomes.iter().any(advanced_end(owner)) {
                ended = Some(tick);
                break;
            }
        }
        assert_eq!(ended, Some(wanted), "{between:?}");
        assert!(cell.volume(1).ended(owner), "{between:?}");
    }
}

/// The volume lists the nominated standby alone. The listed standby proves the end, so it goes out on the first
/// tick. An end that asks for two listings wherever the owner is omitted waits a settle time here.
#[test]
fn an_owner_s_end_beside_the_listed_standby_waits_for_no_second_survey() {
    let (mut cell, owner, standby) = vacated();
    let active = cell.shard(1).active;
    (cell.fixture.world).attach(active, instance(standby.get()));
    let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
    assert!(outcomes.iter().any(advanced_end(owner)), "{outcomes:?}");
}

/// The loop keeps a first listing for the owner's end, and behind it another loop ends the entry and the standby takes
/// the shard over. The ended entry goes gone behind two listings of its release's own. A release that counts the
/// end's listing as its first, kept less than a settle time behind the loop's start, asks a gone mark that the
/// reconciler refuses on every tick, and the entry stays ended.
#[test]
fn a_listing_kept_for_an_owner_s_end_serves_no_release_of_its_entry() {
    let (mut cell, owner, standby) = vacated();
    run(&mut cell, Some(standby), 2, |_| false);
    let seq = cell.volume(1).live(owner).expect("the owner's live entry");
    let kept = (cell.shard(1).shard, cell.shard(1).active, seq);
    assert!(cell.zone.clean.contains_key(&kept), "the end's listing");
    plant_volume(&cell, 1, |held| {
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        entry.unwrap().kind = EventKind::Ended;
    });
    take_over(&cell, 1);
    let gone = |cell: &Cell| {
        let latest = cell.volume(1).latest_entry(owner).map(|(_, e)| e.kind);
        latest == Some(EventKind::Gone)
    };
    run(&mut cell, None, 80, gone);
    assert!(gone(&cell), "{:?}", cell.volume(1));
}

/// The listing holds the nominated standby's instance twice, an attachment outside the desired state as
/// `attachments::check` reads it. The owner's entry stays live under `Alarm(Foreign)`, and the end follows the first
/// listing that holds the instance once.
#[test]
fn a_standby_listed_twice_ends_no_owner_and_alarms_foreign() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let live = cell.volume(1).live(owner);
    let own = instance(standby.get()).as_str().to_owned();
    attachments(&mut cell).push(own.clone());
    for round in 0..5 {
        let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        let alarms = outcomes
            .iter()
            .filter(|of| end_alarmed(owner, Reason::Foreign)(of));
        assert_eq!(alarms.count(), 1, "round {round}: {outcomes:?}");
        assert_eq!(cell.volume(1).live(owner), live, "round {round}");
    }
    let rows = attachments(&mut cell);
    let twice = rows.iter().rposition(|id| *id == own).unwrap();
    rows.remove(twice);
    let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
    assert!(outcomes.iter().any(advanced_end(owner)), "{outcomes:?}");
    cell.clean();
}

#[test]
fn a_volume_record_that_names_another_shard_takes_no_step_of_the_owner_s_fence() {
    let other = Shard::new(2).unwrap();
    let fence = |survey: &Survey, owner: Host| -> Vec<Step> {
        let plan = survey.plan();
        let lines = plan.unrun().map(|(step, _)| step);
        let of = |step: &Step| match *step {
            Step::End { host, .. }
            | Step::Detach { host, .. }
            | Step::ReleaseAttach { host, .. } => host == owner,
            _ => false,
        };
        plan.steps.iter().copied().chain(lines).filter(of).collect()
    };
    let live = |cell: &Cell, owner: Host| cell.volume(1).live(owner).is_some();
    type Reached = fn(&Cell, Host) -> bool;
    let states: [(&str, Reached, usize); 3] = [
        ("live", |_, _| true, 0),
        (
            "ended",
            |cell, owner| cell.volume(1).live(owner).is_none(),
            0,
        ),
        ("marked", |cell, owner| marked(&cell.volume(1), owner), 1),
    ];
    for (state, reached, sent) in states {
        for (named, fences) in [(None, true), (Some(other), false)] {
            let row = format!("{state}, naming {named:?}");
            let (mut cell, owner) = fenced_cell();
            let standby = cell.shard(1).standby.unwrap();
            if state != "live" {
                run(&mut cell, Some(standby), TICKS, |cell| reached(cell, owner));
            }
            assert!(reached(&cell, owner), "{row}");
            assert_eq!(live(&cell, owner), state == "live", "{row}");
            assert_eq!(detach_calls(&cell, owner), sent, "{row}");
            if state == "marked" {
                attachments(&mut cell).push(instance(owner.get()).as_str().to_owned());
            }
            plant_volume(&cell, 1, |held| held.shard = named);
            let before = cell.volume(1);
            let mut planned = Vec::new();
            for _ in 0..20 {
                let (survey, _) = nominated_tick(&mut cell, standby, FRESH_US);
                planned.extend(fence(&survey, owner));
            }
            assert_eq!(!planned.is_empty(), fences, "{row}: {planned:?}");
            let calls = sent + usize::from(fences);
            assert_eq!(detach_calls(&cell, owner), calls, "{row}");
            assert!(fences || cell.volume(1) == before, "{row}: no volume write");
        }
    }
}

fn nominated_part(
    cell: &mut Cell,
    standby: Host,
) -> (crate::failover::report::status::ZonePart, Vec<Outcome>) {
    let entry = nomination(cell, FRESH_US);
    let tick = super::slot_host::publishing_tick(cell, Some((standby, &[entry])));
    let outcomes = cell.actuate(&tick.survey);
    cell.after_actuate();
    (tick.part, outcomes)
}

/// The test uses actuation outcomes to locate the first alarm and published status parts to evaluate
/// `fence-foreign` and `fence-overdue`. During standby nomination after owner loss, a stray attachment triggers
/// `fence-foreign` and a detach that lingers past the fence's bound triggers `fence-overdue`. Clean fence runs
/// establish each row's baseline.
#[test]
fn the_fence_s_foreign_and_overdue_alarms_give_their_rows_and_a_clean_fence_their_twins() {
    use crate::failover::report::alarm_tests::{controls, fired_on_parts};
    use crate::failover::report::status::{ALARMS, Alarmed};
    let run = |reason: Reason, faulted: bool| {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        if faulted {
            match reason {
                Reason::Foreign => attachments(&mut cell).push(instance(9).as_str().to_owned()),
                _ => (cell.fixture.world.faults.detach).extend(vec![DetachFault::Lingers; 64]),
            }
        }
        cell.lose(owner.get());
        reach_verdict(&mut cell, owner, HostEvidence::Lost);
        let (mut parts, mut first) = (Vec::new(), None);
        for _ in 0..TICKS {
            let (part, outcomes) = nominated_part(&mut cell, standby);
            parts.push(part);
            let raised = outcomes.iter().any(alarmed(owner, reason));
            if raised && first.is_none() {
                first = Some(parts.len() - 1);
            }
            if first.is_some_and(|at| parts.len() > at + 1) || marked(&cell.volume(1), owner) {
                break;
            }
        }
        let (after, _) = nominated_part(&mut cell, standby);
        parts.push(after);
        cell.clean();
        (first, parts)
    };
    let slot = |alarm| controls::slot(ALARMS, alarm);
    let foreign = (Alarmed::Foreign, Reason::Foreign);
    let fence = (Alarmed::Fence, Reason::Fence);
    for ((alarm, reason), row, control) in [
        (foreign, "fence-foreign", controls::fence_foreign()),
        (fence, "fence-overdue", controls::fence_overdue()),
    ] {
        let (first, faulted) = run(reason, true);
        let at = first.expect("the faulted fence alarms");
        let fault = [
            faulted[at].events.begun[slot(alarm)],
            faulted[at + 1].events.begun[slot(alarm)],
        ];
        let (none, clean_parts) = run(reason, false);
        assert_eq!(none, None, "{row}: the clean fence raises no alarm");
        let clean = [0, clean_parts.len() - 1].map(|at| clean_parts[at].events.begun[slot(alarm)]);
        assert_eq!(controls::Twin { fault, clean }, control, "{row}");
        assert_eq!(fired_on_parts(row, &faulted), 1, "{row}");
        assert_eq!(fired_on_parts(row, &clean_parts), 0, "{row}");
    }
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
    cell.drops = false;
    cell.lose(owner.get());
    let detached = |cell: &Cell| detach_calls(cell, owner) > 0 && !listed(cell, owner);
    run(&mut cell, standby, TICKS, detached);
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
    let lingers = vec![DetachFault::Lingers; 64];
    cell.fixture.world.faults.detach.extend(lingers);
    let config = cell.bounds.config();
    let first = cell.now_us + config.detach_settle_us + 3 * config.tick_us;
    while cell.now_us < first {
        nominated_tick(&mut cell, standby.unwrap(), FRESH_US);
    }
    assert!(!marked(&cell.volume(1), owner));
    assert!(listed(&cell, third));
    cell.fixture.world.faults.detach.clear();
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
    cell.fixture
        .world
        .faults
        .detach
        .extend([DetachFault::Lingers]);
    let (_, outcomes) = cell.tick();
    let detached = |outcome: &Outcome| {
        requested(owner)(outcome) && outcome.verdict == Verdict::Alarm(Reason::Fence)
    };
    assert!(outcomes.iter().any(detached), "{outcomes:?}");
    assert_eq!(detach_calls(&cell, owner), 2);
    let (_, settling) = cell.tick();
    assert!(
        settling.iter().any(alarmed(owner, Reason::Fence)),
        "{settling:?}"
    );
    assert_eq!(detach_calls(&cell, owner), 2, "the repeat detach settles");
    assert!(marked(&cell.volume(1), owner), "the mark stands");
    cell.fixture.world.faults.unlisted.insert(active);
    let settle = cell.bounds.config().detach_settle_us;
    let unread = cell.now_us + 2 * settle;
    while cell.now_us < unread {
        let (survey, outcomes) = cell.tick();
        let detach = Step::Detach {
            shard: cell.shard(1).shard,
            host: owner,
        };
        assert!(survey.plan().steps.contains(&detach), "{:?}", survey.plan());
        let of = |outcome: &&Outcome| outcome.step == detach;
        let verdicts: Vec<Verdict> = outcomes.iter().filter(of).map(|o| o.verdict).collect();
        assert_eq!(
            verdicts,
            [Verdict::Alarm(Reason::Fence)],
            "a failed point read at {}",
            cell.now_us
        );
    }
    assert_eq!(
        detach_calls(&cell, owner),
        2,
        "no detach behind a failed read"
    );
    cell.clean();
}

#[test]
fn twenty_fenced_takeover_cycles_on_one_volume_each_commit_their_end_and_mark_within_the_event_cap()
{
    use crate::failover::records::MAX_EVENTS;
    use crate::failover::standbys::Closed;
    const CYCLES: u32 = 20;
    let (mut cell, _) = fenced_cell();
    let bounds = *cell.bounds.bounds();
    let first = cell.volume(1).next;
    let mut full = 0;
    for cycle in 0..CYCLES {
        let (owner, standby) = (cell.shard(1).owner, cell.shard(1).standby.unwrap());
        let before = cell.volume(1);
        let seq = before.live(owner).unwrap();
        full += u32::from(before.events.len() == MAX_EVENTS);
        let seen = run(&mut cell, Some(standby), TICKS, |cell| {
            marked(&cell.volume(1), owner)
        });
        let alarms: Vec<&Outcome> = (seen.iter().flat_map(|(_, outcomes)| outcomes))
            .filter(|outcome| matches!(outcome.verdict, Verdict::Alarm(_)))
            .collect();
        assert!(alarms.is_empty(), "cycle {cycle}: {alarms:?}");
        let mark = (seen.iter().flat_map(|(_, outcomes)| outcomes)).find(|outcome| {
            let release = matches!(outcome.step, Step::ReleaseAttach { host, .. } if host == owner);
            release && outcome.verdict == Verdict::Advance
        });
        let removed = mark.map(|mark| mark.reclaim == Some(Reclaim::Removed));
        let at_cap = before.events.len() == MAX_EVENTS;
        assert_eq!(removed, Some(at_cap), "cycle {cycle}: {mark:?}");
        let held = cell.volume(1);
        let fenced = Some((seq, instance(owner.get())));
        assert_eq!(held.deposed(owner), fenced, "cycle {cycle}: {held:?}");
        assert_eq!(held.next, before.next + 1, "cycle {cycle}: the mark alone");
        assert!(held.events.len() <= MAX_EVENTS, "cycle {cycle}: {held:?}");
        let left = before
            .events
            .iter()
            .filter(|entry| held.event(entry.seq).is_none());
        let bound = left.filter(|entry| entry.instance.is_some()).count();
        assert!(
            bound <= 1,
            "cycle {cycle}: the mark removed {bound} bound entries"
        );
        assert_eq!(take_over(&cell, 1), standby, "cycle {cycle}");
        let mut gone = false;
        let mut ticks = 0;
        while !enrolled(&cell) {
            let (_, outcomes) = cell.tick();
            ticks += 1;
            assert!(ticks <= TICKS, "cycle {cycle}: no standby in {TICKS} ticks");
            let alarm = |outcome: &&Outcome| matches!(outcome.verdict, Verdict::Alarm(_));
            assert_eq!(outcomes.iter().find(alarm), None, "cycle {cycle}");
            let held = cell.volume(1);
            gone |= (held.event(seq)).is_none_or(|entry| entry.kind == EventKind::Gone);
            let hosts = (1..=6).filter_map(Host::new);
            let mut closed = hosts.map(|host| Closed::of(&held, host, &bounds));
            let capped = closed.any(|closed| closed == Some(Closed::EntryCap));
            assert!(!(gone && capped), "cycle {cycle}: {held:?}");
        }
        let held = cell.volume(1);
        assert_eq!(
            held.next,
            before.next + 2,
            "cycle {cycle}: the mark and one attach"
        );
        assert!(held.events.len() <= MAX_EVENTS, "cycle {cycle}: {held:?}");
    }
    assert_eq!(cell.volume(1).next, first + 2 * CYCLES);
    assert!(full >= 5, "{full} fences began at a full record");
    cell.clean();
}

#[test]
fn a_standby_s_write_at_the_cap_ahead_of_the_gone_mark_is_refused_and_the_next_one_sheds() {
    use crate::failover::reconcile::{Binding, ReconcileError, Reconciler, StandbyGate};
    use crate::failover::records::{ERA, MAX_EVENTS};
    use crate::failover::standbys::Closed;
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    run(&mut cell, Some(standby), TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    let (seq, _) = cell.volume(1).deposed(owner).unwrap();
    fill(&cell, Host::new(40).unwrap());
    take_over(&cell, 1);
    let before = cell.volume(1);
    let third = free_host(&cell, &[owner]);
    let bounds = *cell.bounds.bounds();
    assert_eq!(Closed::of(&before, third, &bounds), Some(Closed::EntryCap));
    let peers = cell.fixture.directory().peers();
    let listed = cell.listed(1);
    let binding = Binding {
        instance: instance(third.get()),
        unbound: &peers,
        listing: Some(&listed),
        stated: &[],
    };
    let gate = StandbyGate::qualified();
    let mut peer = Reconciler::new(super::actuate::reconciler_client(cell.store()));
    let active = cell.shard(1).active;
    let shard = cell.shard(1).shard;
    assert_eq!(
        peer.standby_ready(shard, active, third),
        Ok(Readiness::Ready)
    );
    let written = commits(&cell);
    let refused = peer.record_standby(&gate, shard, active, third, ERA, &bounds, &binding);
    assert_eq!(refused.err(), Some(ReconcileError::Conflict));
    assert_eq!(cell.volume(1), before, "the refused call wrote");
    assert_eq!(commits(&cell), written, "the refused call wrote");
    let seen = cell.run_until(TICKS, enrolled);
    let shed = |outcome: &&Outcome| {
        let record = matches!(outcome.step, Step::RecordAttach { .. });
        record && outcome.verdict == Verdict::Advance && outcome.reclaim == Some(Reclaim::Removed)
    };
    assert!(seen.iter().any(|outcome| shed(&outcome)), "{seen:?}");
    let held = cell.volume(1);
    assert_eq!((held.event(seq), held.events.len()), (None, MAX_EVENTS));
    cell.clean();
}

#[test]
fn a_marked_owner_s_repeat_detach_takes_its_turn_behind_another_shard_s_older_request() {
    use super::config::config_of;
    use super::reclaim::spread_partitions;
    use super::turns::calls_since;
    let mut config = config_of(8);
    config.detach_settle_us = config.tick_us;
    let bounds = config.validate_under_settle_floor(0).unwrap();
    let mut cell = Cell::with(12, 2, true, bounds.with_calls(1));
    spread_partitions(&mut cell);
    cell.run_until(400, |cell| cell.designated() && enrolled(cell));
    let (owner, standby) = (cell.shard(1).owner, cell.shard(1).standby);
    run(&mut cell, standby, TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    assert!(
        marked(&cell.volume(1), owner),
        "no mark within {TICKS} ticks"
    );
    let lost = cell.shard(2).standby.unwrap();
    assert!(lost != owner && Some(lost) != standby);
    cell.drops = false;
    cell.lose(lost.get());
    cell.run_until(300, |cell| {
        let named = cell.shard(2).standby;
        cell.volume(2).ended(lost) && named.is_some_and(|named| named != lost)
    });
    (cell.fixture.world.faults.detach).extend([DetachFault::Lingers; 64]);
    cell.drops = true;
    let from = cell.fixture.world.events().len();
    cell.run_until(60, |cell| calls_since(cell, from).0 == [2]);
    attachments(&mut cell).push(instance(owner.get()).as_str().to_owned());
    let mut turns = Vec::new();
    for _ in 0..8 {
        let from = cell.fixture.world.events().len();
        cell.tick();
        turns.push(calls_since(&cell, from).0);
    }
    let first = turns.iter().position(|sent| sent == &[1]);
    let first = first.expect("the marked owner's repeat detach");
    assert_eq!(
        turns[first + 1..first + 5],
        [[2], [1], [2], [1]],
        "{turns:?}"
    );
}

type Planted = (EventKind, u64, bool);

fn commits(cell: &Cell) -> [usize; 2] {
    let record = cell.shard(1);
    let store = cell.store().0.borrow();
    [Key::Volume(record.active), Key::Shard(record.shard)].map(|key| store.commit_count(&key))
}

fn fronted_cell(front: &[Planted], behind: &[Planted]) -> (Cell, Host) {
    let (mut cell, owner) = fenced_cell();
    plant_front(&mut cell, front, behind);
    (cell, owner)
}

fn plant_front(cell: &mut Cell, front: &[Planted], behind: &[Planted]) {
    use crate::failover::evidence_tests::pair;
    use crate::failover::records::{AttachmentEvent, ERA, RecordedPair, attachment_key};
    let event = |&(kind, n, bound): &Planted| AttachmentEvent {
        seq: 0,
        kind,
        host: Host::new(n).unwrap(),
        era: ERA,
        instance: bound.then(|| instance(n)),
    };
    plant_volume(cell, 1, |held| {
        for pair in &mut held.pairs {
            pair.attach += front.len() as u32;
            pair.pair.key = attachment_key(pair.attach).unwrap();
        }
        held.events.splice(0..0, front.iter().map(event));
        held.events.extend(behind.iter().map(event));
        (held.events.iter_mut().zip(0..)).for_each(|(entry, seq)| entry.seq = seq);
        held.next = held.events.len() as u32;
        held.forced |= front.iter().any(|planted| planted.0 == EventKind::Force);
        for (&(kind, n, bound), attach) in front.iter().zip(0..) {
            if kind == EventKind::Attach && bound {
                let (host, pair) = (Host::new(n).unwrap(), pair(n as u8, 1, attach + 1));
                held.pairs.push(RecordedPair {
                    host,
                    pair,
                    attach,
                    limits: None,
                });
            }
        }
    });
    fill(cell, Host::new(40).unwrap());
    cell.restart();
}

fn standby_first(cell: &mut Cell) {
    use crate::failover::records::attachment_key;
    plant_volume(cell, 1, |held| {
        held.events.swap(0, 1);
        (held.events.iter_mut().zip(0..)).for_each(|(entry, seq)| entry.seq = seq);
        for pair in &mut held.pairs {
            pair.attach = 1 - pair.attach;
            pair.pair.key = attachment_key(pair.attach).unwrap();
        }
    });
}

#[test]
fn a_front_that_no_writer_moves_keeps_the_one_entry_shed_and_then_refuses_the_end_by_name() {
    use crate::failover::records::MAX_EVENTS;
    use EventKind::{Attach, Gone};
    let fronts: [(&str, &[Planted]); 2] = [
        ("the named standby's attach", &[]),
        ("a gone entry with no instance", &[(Gone, 41, false)]),
    ];
    let planted = |front: &[Planted], behind: &[Planted]| {
        let (mut cell, owner) = fenced_cell();
        if front.is_empty() {
            standby_first(&mut cell);
        }
        plant_front(&mut cell, front, behind);
        (cell, owner)
    };
    for (row, front) in fronts {
        let (mut cell, owner) = planted(front, &[(Gone, 42, true)]);
        let standby = cell.shard(1).standby;
        let first = cell.volume(1).events[0];
        match front {
            [] => assert_eq!((Some(first.host), first.kind), (standby, Attach), "{row}"),
            _ => assert_eq!((first.kind, first.instance), (Gone, None), "{row}"),
        }
        run(&mut cell, standby, TICKS, |cell| {
            marked(&cell.volume(1), owner)
        });
        let held = cell.volume(1);
        assert!(marked(&held, owner), "{row}: no mark within {TICKS} ticks");
        assert_eq!(held.events[0], first, "{row}");
        assert_eq!(held.events.len(), MAX_EVENTS, "{row}: {held:?}");
        assert!(
            !held.events.iter().any(|entry| entry.host.get() == 42),
            "{row}: {held:?}"
        );
        cell.clean();

        let mut held = Held::new(Owner::NoEntry);
        if front.is_empty() {
            standby_first(&mut held.cell);
        }
        plant_front(&mut held.cell, front, &[]);
        let owner = held.owner;
        let (before, written) = (held.cell.volume(1), commits(&held.cell));
        held.overdue_from_three_settle_times(row, |_, at, outcomes| {
            assert!(
                outcomes.iter().any(end_alarmed(owner, Reason::EntryCap)),
                "{row}: {outcomes:?} at {at}"
            );
        });
        let cell = held.cell;
        assert_eq!(cell.volume(1), before, "{row}: a write");
        assert_eq!(commits(&cell), written, "{row}: a write");
        assert_eq!(detach_calls(&cell, owner), 0, "{row}");
        cell.clean();
    }
}

#[test]
fn a_front_whose_host_takes_no_mark_keeps_the_owner_attached_under_that_host_s_fence_alarm() {
    use EventKind::{Attach, Detach, Ended, Force, Gone};
    let fronts: [(&str, &[Planted]); 3] = [
        (
            "a detach-marked attach with no instance",
            &[(Attach, 41, false), (Detach, 41, false)],
        ),
        ("a force-detach", &[(Force, 41, false)]),
        ("an ended entry with no instance", &[(Ended, 41, false)]),
    ];
    let third = Host::new(41).unwrap();
    for (row, front) in fronts {
        let (mut cell, owner) = fronted_cell(front, &[(Gone, 42, true)]);
        let standby = cell.shard(1).standby;
        let (before, written) = (cell.volume(1), commits(&cell));
        let seen = run(&mut cell, standby, 40, |_| false);
        assert!(
            first_at(&seen, alarmed(third, Reason::Fence)).is_some(),
            "{row}: {seen:?}"
        );
        assert_eq!(first_at(&seen, advanced_end(owner)), None, "{row}");
        assert_eq!(cell.volume(1), before, "{row}: a write");
        assert_eq!(commits(&cell), written, "{row}: a write");
        assert_eq!(detach_calls(&cell, owner), 0, "{row}");
        cell.clean();
    }
}

#[test]
fn a_third_host_s_attach_at_the_front_leaves_the_record_once_the_fence_released_it() {
    use EventKind::{Attach, Gone};
    let (mut cell, owner) = fronted_cell(&[(Attach, 41, true)], &[(Gone, 42, true)]);
    let standby = cell.shard(1).standby;
    let third = Host::new(41).unwrap();
    plant_volume(&cell, 1, |held| {
        held.pairs.retain(|pair| pair.host != third)
    });
    cell.unenrolled.push(third.get());
    assert!(cell.volume(1).live(third).is_some());
    run(&mut cell, standby, TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    let held = cell.volume(1);
    assert!(marked(&held, owner), "no mark within {TICKS} ticks");
    assert_eq!(held.latest(third), None, "{held:?}");
    assert_eq!(held.fenced_beside(standby.unwrap()), Ok(()));
    cell.clean();
}

fn marked_past_a_bare_detach() -> (Cell, Host) {
    use crate::failover::records::MAX_EVENTS;
    use crate::failover::standbys::Closed;
    use EventKind::{Detach, Gone};
    let (mut cell, owner) = fenced_cell();
    let third = bystander(&cell);
    plant_front(
        &mut cell,
        &[(Detach, third.get(), false), (Gone, 42, true)],
        &[],
    );
    let standby = cell.shard(1).standby;
    let bounds = *cell.bounds.bounds();
    let closed = Closed::of(&cell.volume(1), third, &bounds);
    assert_eq!(closed, Some(Closed::OwnEntry));
    run(&mut cell, standby, TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    let held = cell.volume(1);
    assert!(marked(&held, owner), "no mark within {TICKS} ticks");
    assert_eq!((held.latest(third), held.events.len()), (None, MAX_EVENTS));
    assert_eq!(Closed::of(&held, third, &bounds), None, "{held:?}");
    take_over(&cell, 1);
    (cell, third)
}

#[test]
fn a_host_closed_behind_a_bare_detach_takes_a_new_entry_once_the_mark_at_the_cap_removed_it() {
    use crate::failover::reconcile::{Binding, ReconcileError, Reconciler, StandbyGate};
    use crate::failover::records::ERA;
    let (cell, third) = marked_past_a_bare_detach();
    let (before, written) = (cell.volume(1), commits(&cell));
    let peers = cell.fixture.directory().peers();
    let omits = cell.listed(1);
    let mut shows = omits.clone();
    shows.push(instance(third.get()).as_str().to_owned());
    let bounds = *cell.bounds.bounds();
    let (shard, active) = (cell.shard(1).shard, cell.shard(1).active);
    let gate = StandbyGate::qualified();
    let mut peer = Reconciler::new(super::actuate::reconciler_client(cell.store()));
    assert_eq!(
        peer.standby_ready(shard, active, third),
        Ok(Readiness::Ready)
    );
    let mut record = |listing: &[String]| {
        let binding = Binding {
            instance: instance(third.get()),
            unbound: &peers,
            listing: Some(listing),
            stated: &[],
        };
        let recorded = peer.record_standby(&gate, shard, active, third, ERA, &bounds, &binding);
        recorded.map(drop)
    };
    assert_eq!(record(&shows), Err(ReconcileError::Conflict));
    assert_eq!(
        (cell.volume(1), commits(&cell)),
        (before.clone(), written),
        "a write under a listing of the instance"
    );
    assert_eq!(record(&omits), Ok(()));
    let held = cell.volume(1);
    let entry = held.live(third).and_then(|seq| held.event(seq));
    let bound = entry.map(|entry| (entry.seq, entry.instance));
    assert_eq!(bound, Some((before.next, Some(instance(third.get())))));
}

#[test]
fn a_late_attach_of_a_gone_entry_behind_a_flip_cut_between_its_two_writes_is_detached_and_the_flip_lands()
 {
    use super::replace::{FLIP_TICKS, fenced, flipped, lost_zone};
    use EventKind::Gone;
    let (mut cell, lost) = lost_zone();
    let named = cell.shard(1).standby.unwrap();
    let third = (1..=4).filter_map(Host::new);
    let third = third.filter(|host| ![cell.shard(1).owner, named].contains(host));
    let third = third.last().unwrap();
    plant_front(
        &mut cell,
        &[(Gone, 41, true), (Gone, 42, true), (Gone, 43, true)],
        &[],
    );
    fenced(&mut cell);
    cell.unenrolled.push(third.get());
    plant_volume(&cell, 1, |held| {
        let entry = held.events.last_mut().unwrap();
        (entry.kind, entry.host) = (EventKind::Attach, third);
        entry.instance = Some(instance(third.get()));
    });
    let displaced = cell.shard(1).active;
    let faults = cell.faults.clone();
    let cut = Box::new(move || faults.borrow_mut().dead = true);
    *cell.after.borrow_mut() = Some((Key::Volume(displaced), cut));
    cell.run_until(FLIP_TICKS, |cell| cell.after.borrow().is_none());
    assert!(
        cell.after.borrow().is_none() && !flipped(&cell, &lost),
        "no cut"
    );
    let held = cell.volume(1);
    assert!(held.marked(third).is_some(), "{held:?}");
    let late = instance(43).as_str().to_owned();
    attachments(&mut cell).push(late.clone());
    let outcomes = cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    let foreign = outcomes
        .iter()
        .filter(|of| of.verdict == Verdict::Alarm(Reason::Foreign));
    assert_eq!(foreign.count(), 0);
    assert!(flipped(&cell, &lost), "no flip behind the late attach");
}

#[test]
fn a_new_loop_waits_a_settle_time_to_record_an_attach_on_a_record_the_mark_compacted() {
    let (mut cell, _) = marked_past_a_bare_detach();
    assert!(!cell.volume(1).uncompacted());
    cell.restart();
    let config = cell.bounds.config();
    let settled = cell.now_us + 2 * config.tick_us + config.detach_settle_us;
    let recording = |outcome: &&Outcome| matches!(outcome.step, Step::RecordAttach { .. });
    let (mut waited, mut recorded) = (false, None);
    for _ in 0..TICKS {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        for outcome in outcomes.iter().filter(recording) {
            waited |= outcome.verdict == Verdict::Wait(Reason::Settling);
            if outcome.verdict == Verdict::Advance {
                recorded.get_or_insert(at);
            }
        }
        if recorded.is_some() {
            break;
        }
    }
    assert!(waited, "no wait ahead of the attach record");
    assert_eq!(recorded, Some(settled));
    cell.clean();
}

/// `plant_gone` makes `EventKind::Gone` for instance `bound` the latest event for `host`.
pub(super) fn plant_gone(
    held: &mut VolumeRecord,
    host: Host,
    bound: crate::failover::attachments::InstanceId,
) {
    let seq = held.push(EventKind::Attach, host, crate::failover::records::ERA);
    let entry = held.events.iter_mut().find(|entry| Some(entry.seq) == seq);
    let entry = entry.unwrap();
    (entry.kind, entry.instance) = (EventKind::Gone, Some(bound));
}

pub(super) fn free_host(cell: &Cell, taken: &[Host]) -> Host {
    let record = cell.shard(1);
    let named =
        |host: Host| host == record.owner || Some(host) == record.standby || taken.contains(&host);
    let mut hosts = (1..=6).filter_map(Host::new);
    hosts.find(|&host| !named(host)).unwrap()
}

#[test]
fn an_end_whose_record_fills_behind_its_survey_writes_nothing_and_the_next_survey_caps_it() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let seq = cell.volume(1).live(owner).unwrap();
    let entry = nomination(&cell, FRESH_US);
    let survey = cell.survey_of(|number| match number == standby.get() {
        true => vec![entry],
        false => Vec::new(),
    });
    assert!(plans_end(&survey, owner), "the survey plans the End");
    fill(&cell, bystander(&cell));
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    assert!(!outcomes.iter().any(advanced_end(owner)), "{outcomes:?}");
    assert_eq!(
        cell.volume(1).live(owner),
        Some(seq),
        "the End wrote nothing"
    );
    assert_eq!(detach_calls(&cell, owner), 0);
    let (_, next) = nominated_tick(&mut cell, standby, FRESH_US);
    assert!(
        next.iter().any(alarmed(owner, Reason::EntryCap)),
        "{next:?}"
    );
    assert_eq!(cell.volume(1).live(owner), Some(seq));
    assert_eq!(detach_calls(&cell, owner), 0);
    cell.clean();
}

/// If the record fills between the survey and the End, the survey's listing decides the End: a listing that shows
/// the only removable gone entry's instance keeps the owner live, and the next survey caps the End where its
/// listing also shows that instance. A listing that omits it lets the End proceed and the mark shed that entry.
#[test]
fn an_end_whose_record_fills_behind_a_survey_that_lists_the_only_shed_s_instance_writes_nothing() {
    use crate::failover::records::MAX_EVENTS;
    for listed in [true, false] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let third = bystander(&cell);
        let filler = free_host(&cell, &[third]);
        let gone = instance(third.get());
        let seq = cell.volume(1).live(owner).unwrap();
        plant_volume(&cell, 1, |held| plant_gone(held, third, gone));
        fill_to(&cell, filler, MAX_EVENTS - 1);
        let row = format!("listed {listed}");
        if listed {
            attachments(&mut cell).push(gone.as_str().to_owned());
        }
        let entry = nomination(&cell, FRESH_US);
        let survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        assert!(plans_end(&survey, owner), "{row}: the survey plans the End");
        attachments(&mut cell).retain(|id| id != gone.as_str());
        fill(&cell, filler);
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        let ended = outcomes.iter().any(advanced_end(owner));
        assert_eq!(ended, !listed, "{row}: {outcomes:?}");
        if listed {
            assert_eq!(cell.volume(1).live(owner), Some(seq), "{row}: an End");
            assert_eq!(detach_calls(&cell, owner), 0);
            attachments(&mut cell).push(gone.as_str().to_owned());
            let (_, next) = nominated_tick(&mut cell, standby, FRESH_US);
            let capped = next.iter().any(alarmed(owner, Reason::EntryCap));
            assert!(capped, "{row}: {next:?}");
            assert_eq!(cell.volume(1).live(owner), Some(seq));
            assert_eq!(detach_calls(&cell, owner), 0);
        } else {
            run(&mut cell, Some(standby), TICKS, |cell| {
                marked(&cell.volume(1), owner)
            });
            let held = cell.volume(1);
            assert!(marked(&held, owner), "{row}: no mark within {TICKS} ticks");
            let shed = |entry: &crate::failover::records::AttachmentEvent| {
                entry.host == third && entry.kind == EventKind::Gone
            };
            assert!(!held.events.iter().any(shed), "{row}: {held:?}");
        }
        cell.clean();
    }
}

/// The directory mapping binds the standby to X when its live entry lacks an instance binding, and the fence
/// retains the gone entry on X. A full record at planning time blocks the End;
/// if the record fills after planning, the owner stays live. A gone entry on an unmapped instance lets the fence
/// reach its mark. The cell's listing shows X, which keeps the gone entry by itself, so each row also asks for the
/// room under a listing that omits the entry's instance, where the standby's directory row alone decides.
#[test]
fn a_gone_entry_on_the_instance_the_directory_binds_to_the_standby_gives_the_fence_no_room() {
    use crate::failover::attachments::Peer;
    use crate::failover::reconcile::mark_room;
    use crate::failover::records::{ERA, MAX_EVENTS};
    for (looked_up, behind) in [(true, false), (true, true), (false, false), (false, true)] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let filler = bystander(&cell);
        let seq = cell.volume(1).live(owner).unwrap();
        let own = instance(standby.get());
        let gone = match looked_up {
            true => own,
            false => instance(7),
        };
        plant_volume(&cell, 1, |held| {
            let at = held.live(standby).unwrap();
            let entry = held.events.iter_mut().find(|entry| entry.seq == at);
            let entry = entry.unwrap();
            (entry.kind, entry.instance) = (EventKind::Gone, Some(gone));
            let again = held.push(EventKind::Attach, standby, ERA).unwrap();
            let pairs = held.pairs.iter_mut().filter(|pair| pair.host == standby);
            pairs.for_each(|pair| pair.attach = again);
        });
        let row = format!("looked up {looked_up}, filled behind the survey {behind}");
        assert!(enrolled(&cell), "{row}: the standby stays enrolled");
        assert!(cell.volume(1).bound_by_lookup(standby), "{row}");
        let before = match behind {
            true => MAX_EVENTS - 1,
            false => MAX_EVENTS,
        };
        fill_to(&cell, filler, before);
        let entry = nomination(&cell, FRESH_US);
        let survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        fill(&cell, filler);
        let full = cell.volume(1);
        let room = |mapped| {
            let peers = [Peer {
                host: standby,
                instance: mapped,
            }];
            let own = Some(instance(owner.get()));
            mark_room(&full, (standby, owner), own, &peers, &[])
        };
        assert_eq!((room(gone), room(instance(8))), (false, true), "{row}");
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        let ended = outcomes.iter().any(advanced_end(owner));
        assert_eq!(ended, !looked_up, "{row}: {outcomes:?}");
        if looked_up {
            assert_eq!(plans_end(&survey, owner), behind, "{row}");
            assert_eq!(cell.volume(1).live(owner), Some(seq), "{row}: an End");
            assert_eq!(detach_calls(&cell, owner), 0, "{row}");
            let (_, next) = nominated_tick(&mut cell, standby, FRESH_US);
            let mut seen = outcomes.iter().chain(&next);
            let capped = seen.any(alarmed(owner, Reason::EntryCap));
            assert!(capped, "{row}: {outcomes:?} {next:?}");
            assert_eq!(cell.volume(1).live(owner), Some(seq), "{row}");
            assert_eq!(detach_calls(&cell, owner), 0, "{row}");
        } else {
            run(&mut cell, Some(standby), TICKS, |cell| {
                marked(&cell.volume(1), owner)
            });
            let marked = marked(&cell.volume(1), owner);
            assert!(marked, "{row}: no mark within {TICKS} ticks");
        }
        cell.clean();
    }
}

/// The `Ended` entry's `instance` field protects the only gone entry from removal even when the survey listing
/// omits that instance: the owner stays live whether the record was full at planning or filled after it, and an
/// outcome of that actuation or the next tick reports `Reason::EntryCap` for the owner.
#[test]
fn a_gone_entry_whose_instance_an_ended_entry_binds_gives_the_fence_no_room_while_unlisted() {
    use crate::failover::records::{ERA, MAX_EVENTS};
    for behind in [true, false] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let third = bystander(&cell);
        let filler = free_host(&cell, &[third]);
        let bound = instance(third.get());
        let seq = cell.volume(1).live(owner).unwrap();
        plant_volume(&cell, 1, |held| {
            plant_gone(held, third, bound);
            let at = held.push(EventKind::Attach, third, ERA).unwrap();
            let entry = held.events.iter_mut().find(|entry| entry.seq == at);
            let entry = entry.unwrap();
            (entry.kind, entry.instance) = (EventKind::Ended, Some(bound));
        });
        let row = format!("filled behind the survey {behind}");
        assert!(!listed(&cell, third), "{row}");
        let before = match behind {
            true => MAX_EVENTS - 1,
            false => MAX_EVENTS,
        };
        fill_to(&cell, filler, before);
        let entry = nomination(&cell, FRESH_US);
        let survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        assert_eq!(plans_end(&survey, owner), behind, "{row}");
        fill(&cell, filler);
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        assert!(
            !outcomes.iter().any(advanced_end(owner)),
            "{row}: {outcomes:?}"
        );
        assert_eq!(cell.volume(1).live(owner), Some(seq), "{row}: an End");
        assert_eq!(detach_calls(&cell, owner), 0, "{row}");
        let (_, next) = nominated_tick(&mut cell, standby, FRESH_US);
        let mut seen = outcomes.iter().chain(&next);
        let capped = seen.any(alarmed(owner, Reason::EntryCap));
        assert!(capped, "{row}: {outcomes:?} {next:?}");
        assert_eq!(cell.volume(1).live(owner), Some(seq), "{row}");
        assert_eq!(detach_calls(&cell, owner), 0, "{row}");
        cell.clean();
    }
}

/// The survey treats the volume's attachment listing as unread when a row lacks an instance ID, and the record
/// then keeps an unlisted, unbound gone entry at the cap: a full record blocks the survey from planning the End,
/// and if the record fills after planning, the owner stays live. Once the listing reads again, the End proceeds
/// and the fence reaches its mark.
#[test]
fn an_unread_survey_listing_gives_the_fence_no_room_at_the_cap_until_it_reads_again() {
    use crate::failover::records::MAX_EVENTS;
    const UNREADABLE: &str = "a row with no instance ID";
    for behind in [true, false] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let third = bystander(&cell);
        let filler = free_host(&cell, &[third]);
        let seq = cell.volume(1).live(owner).unwrap();
        plant_volume(&cell, 1, |held| {
            plant_gone(held, third, instance(third.get()))
        });
        let row = format!("filled behind the survey {behind}");
        let before = match behind {
            true => MAX_EVENTS - 1,
            false => MAX_EVENTS,
        };
        fill_to(&cell, filler, before);
        attachments(&mut cell).push(UNREADABLE.to_owned());
        let entry = nomination(&cell, FRESH_US);
        let survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        assert!(!plans_end(&survey, owner), "{row}");
        fill(&cell, filler);
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        assert!(
            !outcomes.iter().any(advanced_end(owner)),
            "{row}: {outcomes:?}"
        );
        assert_eq!(cell.volume(1).live(owner), Some(seq), "{row}: an End");
        assert_eq!(detach_calls(&cell, owner), 0, "{row}");
        attachments(&mut cell).retain(|id| id != UNREADABLE);
        let seen = run(&mut cell, Some(standby), TICKS, |cell| {
            marked(&cell.volume(1), owner)
        });
        let ended = seen.iter().flat_map(|(_, outcomes)| outcomes);
        assert!(ended.clone().any(advanced_end(owner)), "{row}: no End");
        assert!(
            marked(&cell.volume(1), owner),
            "{row}: no mark within {TICKS} ticks"
        );
        cell.clean();
    }
}

#[test]
fn a_full_record_whose_only_gone_entry_binds_another_attach_caps_the_end_and_an_unbound_one_marks()
{
    use crate::failover::records::ERA;
    for bound in [true, false] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let third = bystander(&cell);
        let seq = cell.volume(1).live(owner).unwrap();
        plant_volume(&cell, 1, |held| match bound {
            true => {
                let at = held.live(standby).unwrap();
                let entry = held.events.iter_mut().find(|entry| entry.seq == at);
                let entry = entry.unwrap();
                (entry.kind, entry.instance) = (EventKind::Gone, Some(instance(standby.get())));
                let again = held.push(EventKind::Attach, standby, ERA).unwrap();
                let entry = held.events.iter_mut().find(|entry| entry.seq == again);
                entry.unwrap().instance = Some(instance(standby.get()));
                let pairs = held.pairs.iter_mut().filter(|pair| pair.host == standby);
                pairs.for_each(|pair| pair.attach = again);
            }
            false => plant_gone(held, third, instance(third.get())),
        });
        assert!(enrolled(&cell), "bound {bound}: the standby stays enrolled");
        fill(&cell, free_host(&cell, &[third]));
        let seen = run(&mut cell, Some(standby), TICKS, |cell| {
            marked(&cell.volume(1), owner)
        });
        let outcomes: Vec<&Outcome> = seen.iter().flat_map(|(_, outcomes)| outcomes).collect();
        let ended = outcomes.iter().any(|outcome| advanced_end(owner)(outcome));
        let capped = outcomes
            .iter()
            .any(|outcome| alarmed(owner, Reason::EntryCap)(outcome));
        assert_eq!(
            (ended, capped),
            (!bound, bound),
            "bound {bound}: {outcomes:?}"
        );
        match bound {
            true => {
                assert_eq!(cell.volume(1).live(owner), Some(seq));
                assert_eq!(detach_calls(&cell, owner), 0);
            }
            false => {
                let held = cell.volume(1);
                assert!(marked(&held, owner), "no mark within {TICKS} ticks");
                let gone = |entry: &&crate::failover::records::AttachmentEvent| {
                    entry.host == third && entry.kind == EventKind::Gone
                };
                assert!(!held.events.iter().any(|entry| gone(&entry)), "{held:?}");
            }
        }
        cell.clean();
    }
}

#[test]
fn a_kept_listing_that_shows_the_only_shed_s_instance_is_taken_again_once_a_listing_omits_it() {
    use crate::failover::records::ERA;
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby;
    let third = bystander(&cell);
    let bound = instance(third.get());
    cell.drops = false;
    cell.lose(owner.get());
    run(&mut cell, standby, TICKS, |cell| {
        detach_calls(cell, owner) > 0
    });
    plant_volume(&cell, 1, |held| {
        plant_gone(held, third, bound);
        plant_gone(held, third, bound);
        let seq = held.push(EventKind::Attach, third, ERA);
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
    fill(&cell, free_host(&cell, &[third]));
    let lingers = vec![DetachFault::Lingers; 64];
    cell.fixture.world.faults.detach.extend(lingers);
    let config = cell.bounds.config();
    let (settle, tick) = (config.detach_settle_us, config.tick_us);
    let refused = cell.now_us + 2 * settle + 3 * tick;
    while cell.now_us < refused {
        nominated_tick(&mut cell, standby.unwrap(), FRESH_US);
    }
    assert!(!marked(&cell.volume(1), owner), "a mark over a listed shed");
    cell.fixture.world.faults.detach.clear();
    attachments(&mut cell).retain(|id| id != bound.as_str());
    let removed = cell.now_us;
    let seen = run(&mut cell, standby, TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    assert!(
        marked(&cell.volume(1), owner),
        "no mark within {TICKS} ticks"
    );
    let mark = seen.last().unwrap().0;
    assert!(
        mark >= removed + settle,
        "the mark at {mark}, a settle time {settle} after the removal at {removed} at the earliest"
    );
    assert!(
        mark <= removed + 2 * settle + 3 * tick,
        "the mark at {mark}, the shed's instance gone from the listing at {removed}"
    );
    cell.clean();
}

#[test]
fn a_kept_listing_that_shows_an_instance_inside_the_leading_run_keeps_the_run_s_entries_from_it_on()
{
    use crate::failover::records::{ERA, MAX_EVENTS};
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby;
    let third = bystander(&cell);
    let bound = instance(third.get());
    let front = [
        (EventKind::Gone, 41, true),
        (EventKind::Gone, third.get(), true),
    ];
    plant_front(&mut cell, &front, &[]);
    plant_volume(&cell, 1, |held| held.events.truncate(MAX_EVENTS - 1));
    cell.drops = false;
    cell.lose(owner.get());
    let detached = |cell: &Cell| detach_calls(cell, owner) > 0 && !listed(cell, owner);
    run(&mut cell, standby, TICKS, detached);
    assert!(
        cell.zone.clean.is_empty(),
        "a listing kept ahead of the plant"
    );
    plant_volume(&cell, 1, |held| {
        let seq = held.push(EventKind::Attach, third, ERA);
        let entry = held.events.iter_mut().find(|entry| Some(entry.seq) == seq);
        entry.unwrap().instance = Some(bound);
    });
    attachments(&mut cell).push(bound.as_str().to_owned());
    cell.enroll_listed();
    plant_volume(&cell, 1, |held| {
        let entry = held.events.iter_mut().rfind(|entry| entry.host == third);
        entry.unwrap().kind = EventKind::Ended;
    });
    let lingers = vec![DetachFault::Lingers; 64];
    cell.fixture.world.faults.detach.extend(lingers);
    let inside = cell.volume(1).events[1];
    assert_eq!(
        (inside.kind, inside.instance),
        (EventKind::Gone, Some(bound))
    );
    run(&mut cell, standby, TICKS, |cell| {
        !cell.zone.clean.is_empty()
    });
    assert!(listed(&cell, third), "the kept listing shows the instance");
    cell.fixture.world.faults.detach.clear();
    attachments(&mut cell).retain(|id| id != bound.as_str());
    run(&mut cell, standby, TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    let held = cell.volume(1);
    assert!(marked(&held, owner), "no mark within {TICKS} ticks");
    assert_eq!(
        (held.events[0], held.events.len()),
        (inside, MAX_EVENTS),
        "the mark removes the one entry ahead of the instance its kept listing shows: {held:?}"
    );
    cell.clean();
}

/// RELEASE-SETTLED at the cap: surveys take turns omitting one of two removable gone instances. Each survey
/// therefore restarts the owner's release settlement. The release alarms `Fence` within `fence_us` and one tick of
/// the owner's first detach request, and the record stays unmarked.
#[test]
fn listings_that_alternate_between_two_sheds_at_the_cap_alarm_fence_at_the_bound_with_no_mark() {
    use crate::failover::records::ERA;
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let first = bystander(&cell);
    let second = free_host(&cell, &[first]);
    let gone = [first, second].map(|host| (host, instance(host.get())));
    cell.drops = false;
    cell.lose(owner.get());
    let seen = run(&mut cell, Some(standby), TICKS, |cell| {
        detach_calls(cell, owner) > 0
    });
    let request = first_at(&seen, requested(owner)).unwrap();
    plant_volume(&cell, 1, |held| {
        for (host, bound) in gone {
            plant_gone(held, host, bound);
            let seq = held.push(EventKind::Attach, host, ERA);
            let entry = held.events.iter_mut().find(|entry| Some(entry.seq) == seq);
            entry.unwrap().instance = Some(bound);
        }
    });
    attachments(&mut cell).extend(gone.map(|(_, bound)| bound.as_str().to_owned()));
    cell.enroll_listed();
    plant_volume(&cell, 1, |held| {
        for (host, _) in gone {
            let entry = held.events.iter_mut().rfind(|entry| entry.host == host);
            entry.unwrap().kind = EventKind::Ended;
        }
    });
    assert!(
        gone.iter()
            .all(|&(host, _)| cell.volume(1).records_pair_of(host))
    );
    fill(&cell, free_host(&cell, &[first, second]));
    let fence_us = super::config::bounds().fence_us();
    let tick = cell.bounds.config().tick_us;
    let bound = request + fence_us + tick;
    let mut alarmed = None;
    let mut round = 0;
    while alarmed.is_none() && cell.now_us <= bound {
        let (hidden, shown) = (gone[round % 2].1, gone[(round + 1) % 2].1);
        let rows = attachments(&mut cell);
        rows.retain(|id| id != hidden.as_str());
        if !rows.iter().any(|id| id == shown.as_str()) {
            rows.push(shown.as_str().to_owned());
        }
        round += 1;
        let at = cell.now_us;
        let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        assert!(
            !marked(&cell.volume(1), owner),
            "a mark at {at} from listings a tick apart"
        );
        if outcomes.iter().any(alarmed_release(owner)) {
            alarmed = Some(at);
        }
    }
    let at =
        alarmed.unwrap_or_else(|| panic!("no Fence alarm by {bound}, the request at {request}"));
    assert!(at <= bound, "the alarm at {at}, the bound {bound}");
    cell.clean();
}

fn alarmed_release(owner: Host) -> impl Fn(&Outcome) -> bool {
    move |outcome: &Outcome| {
        let release = matches!(outcome.step, Step::ReleaseAttach { host, .. } if host == owner);
        release && outcome.verdict == Verdict::Alarm(Reason::Fence)
    }
}

#[test]
fn the_mark_at_the_cap_sheds_a_gone_entry_ahead_of_one_behind_another_host_s_mark() {
    use crate::failover::records::ERA;
    use crate::failover::standbys::own_entry_closed;
    for harmless in [true, false] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby;
        let behind = bystander(&cell);
        let other = free_host(&cell, &[behind]);
        plant_volume(&cell, 1, |held| {
            plant_gone(held, behind, instance(behind.get()));
            held.push(EventKind::Detach, behind, ERA).unwrap();
            if harmless {
                plant_gone(held, other, instance(other.get()));
            }
        });
        assert!(!own_entry_closed(&cell.volume(1), behind));
        fill(&cell, free_host(&cell, &[behind, other]));
        cell.lose(owner.get());
        run(&mut cell, standby, TICKS, |cell| {
            marked(&cell.volume(1), owner)
        });
        let held = cell.volume(1);
        assert!(
            marked(&held, owner),
            "harmless {harmless}: no mark within {TICKS} ticks"
        );
        let kept = held
            .events
            .iter()
            .any(|entry| entry.host == behind && entry.kind == EventKind::Gone);
        assert_eq!(kept, harmless, "{held:?}");
        assert_eq!(own_entry_closed(&held, behind), !harmless, "{held:?}");
        cell.clean();
    }
}

#[test]
fn a_standby_bound_through_the_directory_to_the_owner_s_instance_takes_no_fence() {
    for shares in [true, false] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let seq = cell.volume(1).live(owner).unwrap();
        let bound = match shares {
            true => instance(standby.get()),
            false => instance(owner.get()),
        };
        plant_volume(&cell, 1, |held| {
            let own = held.events.iter_mut().find(|entry| entry.seq == seq);
            own.unwrap().instance = Some(bound);
            let at = held.live(standby).unwrap();
            let standing = held.events.iter_mut().find(|entry| entry.seq == at);
            standing.unwrap().instance = None;
        });
        assert!(cell.volume(1).bound_by_lookup(standby));
        let mut outcomes = Vec::new();
        for _ in 0..40 {
            outcomes.extend(nominated_tick(&mut cell, standby, FRESH_US).1);
        }
        let ended = outcomes.iter().any(advanced_end(owner));
        assert_eq!(ended, !shares, "shares {shares}: {outcomes:?}");
        if shares {
            let refused = |outcome: &Outcome| {
                matches!(outcome.step, Step::End { host, .. } if host == owner)
                    && outcome.verdict == Verdict::Alarm(Reason::Binding)
            };
            assert!(outcomes.iter().any(refused), "{outcomes:?}");
            assert!(!outcomes.iter().any(requested(owner)), "{outcomes:?}");
            assert_eq!(detach_calls(&cell, standby), 0);
            assert_eq!(cell.volume(1).live(owner), Some(seq));
        }
        cell.clean();
    }
}

/// A bystander's recorded attach pair keeps it eligible for lookup after `EventKind::Detach` or
/// `EventKind::Force`, and the directory names its instance. When the owner entry binds the bystander's instance,
/// the nominated fence returns `Alarm(Binding)` for `Step::End`, the owner entry stays live at `seq`, and the
/// bystander's detach call count stays at zero. When the entry binds the owner's own instance, the owner entry
/// stays live at `seq` and the bystander's `ReleaseAttach` returns `Alarm(Fence)`.
#[test]
fn an_owner_instance_a_paired_bystander_holds_through_the_directory_behind_its_marker_takes_no_fence()
 {
    use crate::failover::evidence::Pair;
    use crate::failover::records::{ERA, RecordedPair};
    for marker in [EventKind::Detach, EventKind::Force] {
        for shares in [true, false] {
            let (mut cell, owner) = fenced_cell();
            let standby = cell.shard(1).standby.unwrap();
            let third = bystander(&cell);
            let seq = cell.volume(1).live(owner).unwrap();
            let bound = match shares {
                true => instance(third.get()),
                false => instance(owner.get()),
            };
            plant_volume(&cell, 1, |held| {
                let own = held.events.iter_mut().find(|entry| entry.seq == seq);
                own.unwrap().instance = Some(bound);
                let attach = held.push(EventKind::Attach, third, ERA).unwrap();
                let n = third.get();
                let pair = Pair {
                    key: held.attach_key(third).unwrap(),
                    ..crate::failover::evidence_tests::pair(n as u8, n as u32, n as u32)
                };
                (held.pairs).push(RecordedPair {
                    host: third,
                    pair,
                    attach,
                    limits: None,
                });
                held.push(marker, third, ERA).unwrap();
            });
            let held = cell.volume(1);
            assert!(held.live(third).is_none() && held.bound_by_lookup(third));
            let mut outcomes = Vec::new();
            for _ in 0..40 {
                outcomes.extend(nominated_tick(&mut cell, standby, FRESH_US).1);
            }
            let ended = outcomes.iter().any(advanced_end(owner));
            assert!(!ended, "{marker:?}, shares {shares}: {outcomes:?}");
            assert_eq!(cell.volume(1).live(owner), Some(seq));
            let unmarked = |outcome: &Outcome| {
                matches!(outcome.step, Step::ReleaseAttach { host, .. } if host == third)
                    && outcome.verdict == Verdict::Alarm(Reason::Fence)
            };
            assert!(outcomes.iter().any(unmarked), "{marker:?}: {outcomes:?}");
            if shares {
                let refused = |outcome: &Outcome| {
                    matches!(outcome.step, Step::End { host, .. } if host == owner)
                        && outcome.verdict == Verdict::Alarm(Reason::Binding)
                };
                assert!(outcomes.iter().any(refused), "{marker:?}: {outcomes:?}");
                assert!(!outcomes.iter().any(requested(owner)), "{marker:?}");
                assert_eq!(detach_calls(&cell, third), 0);
                assert_eq!(cell.volume(1).live(owner), Some(seq));
            }
            cell.clean();
        }
    }
}

#[test]
fn only_a_takeover_attempt_refused_unfenced_starts_the_fence() {
    use crate::failover::report::RecoveryCheck;
    let attempts = [
        (RecoveryOutcome::Refused, Some(RecoveryCheck::Local), false),
        (RecoveryOutcome::Refused, None, false),
        (
            RecoveryOutcome::Refused,
            Some(RecoveryCheck::Unfenced),
            true,
        ),
        (RecoveryOutcome::Running, None, false),
    ];
    for (outcome, check, fences) in attempts {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let mut outcomes = Vec::new();
        for _ in 0..40 {
            let mut entry = nomination(&cell, FRESH_US);
            (entry.recovery.outcome, entry.recovery.check) = (Some(outcome), check);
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
            "{outcome:?} {check:?}: {outcomes:?}"
        );
        if !fences {
            assert!(!outcomes.iter().any(owner_step(owner)), "{outcomes:?}");
        }
        cell.clean();
    }
}

/// Only a takeover attempt refused `Unfenced` counts as the standby's nomination.
#[test]
fn the_status_a_standby_s_wait_publishes_nominates_at_the_fence_refusal() {
    use crate::failover::poll::Holder;
    use crate::failover::report::{RecoveryCheck, RecoveryRefusal, RecoveryStatus};
    use crate::failover::takeover::{Check, Refused};
    use crate::host::recover::LOCAL_REFUSALS;
    let states = [
        (None, 0, false),
        (Some(Some(Check::Stale)), 0, false),
        (Some(Some(Check::Unfenced)), 0, true),
        (Some(None), 0, false),
        (Some(Some(Check::Stale)), LOCAL_REFUSALS, false),
        (Some(Some(Check::Unfenced)), LOCAL_REFUSALS, true),
    ];
    for (attempt, counted, fences) in states {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let record = cell.shard(1);
        let mut recovery = RecoveryStatus::NO_ATTEMPT;
        for _ in 0..counted {
            recovery.checked(true);
        }
        let started_us = cell.now_us;
        if let Some(check) = attempt.clone() {
            recovery.start_takeover(Target::of(&record), started_us);
            if let Some(check) = check {
                let refused = Refused {
                    check,
                    recovery: None,
                };
                recovery.refuse(RecoveryRefusal::from(&refused));
                if let Some(passed) = refused.local_check() {
                    recovery.checked(!passed);
                }
            }
        }
        let holder = Holder {
            volume: record.active,
            host: standby,
            instance: instance(standby.get()),
        };
        let mut outcomes = Vec::new();
        for _ in 0..40 {
            let run = crate::host::link::tests::run(7);
            let (volume, now_us) = (cell.volume(1), cell.now_us.max(started_us + 1));
            let shard = record.shard;
            let published = recovery.takeover(now_us);
            let stated = recovery.refusals() >= LOCAL_REFUSALS;
            let status = crate::host::recover::standing(
                (&holder, shard, run),
                (&volume, &record),
                published,
                stated,
            );
            let entry = VolumeEntry {
                phase: Some(status.phase),
                ended: status.ended,
                ..status.entry.unwrap()
            };
            let role = match stated {
                true => RecordedRole::Unrecorded,
                false => RecordedRole::Standby,
            };
            assert_eq!(entry.role, Some(role), "{entry:?}");
            assert_eq!(entry.local_refused(), stated, "{entry:?}");
            let survey = cell.survey_of(|number| match number == standby.get() {
                true => vec![entry],
                false => Vec::new(),
            });
            outcomes.extend(cell.actuate(&survey));
            cell.after_actuate();
        }
        let check = recovery
            .takeover(cell.now_us)
            .and_then(|(part, _)| part.check);
        assert_eq!(
            check.is_some(),
            matches!(attempt, Some(Some(_))),
            "{check:?}"
        );
        assert!(
            check.is_none_or(
                |check| [RecoveryCheck::Stale, RecoveryCheck::Unfenced].contains(&check)
            )
        );
        assert_eq!(
            outcomes.iter().any(advanced_end(owner)),
            fences,
            "{check:?} behind {counted} refused checks: {outcomes:?}"
        );
        if !fences {
            assert!(!outcomes.iter().any(owner_step(owner)), "{outcomes:?}");
            assert!(cell.volume(1).live(owner).is_some());
        }
        cell.clean();
    }
}

/// After an unanswered read, the standby's first advance has no measured gap and its second advance plans the End.
/// With every read answered, the advance at `report_period_us + tick_us` plans the End. For a gap one tick past that
/// bound, the following advance plans the End.
#[test]
fn a_nomination_behind_an_unanswered_read_or_past_the_gap_bound_waits_an_advance_and_one_at_the_bound_ends()
 {
    for (unanswered, held, ends) in [(true, 1, false), (false, 1, true), (false, 2, false)] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let config = cell.bounds.config();
        let (period_us, tick_us) = (config.report_period_us, config.tick_us);
        assert_eq!(period_us, tick_us, "one tick spans one report period");
        let row = format!("unanswered {unanswered}, {held} held ticks");
        match unanswered {
            true => {
                cell.fixture.world.faults.reports.insert(standby);
            }
            false => cell.silent.push(standby.get()),
        }
        for _ in 0..held {
            let (survey, _) = nominated_tick(&mut cell, standby, FRESH_US);
            assert!(!plans_end(&survey, owner), "{row}: the held report");
        }
        cell.fixture.world.faults.reports.remove(&standby);
        cell.silent.retain(|&number| number != standby.get());
        let (first, _) = nominated_tick(&mut cell, standby, FRESH_US);
        assert_eq!(verdict_of(&first, standby), HostEvidence::Live, "{row}");
        let measured = (!unanswered).then_some(period_us + held * tick_us);
        assert_eq!(gap_of(&first, standby), measured, "{row}");
        assert_eq!(plans_end(&first, owner), ends, "{row}: the first advance");
        if !ends {
            let (next, _) = nominated_tick(&mut cell, standby, FRESH_US);
            assert_eq!(gap_of(&next, standby), Some(tick_us), "{row}");
            assert!(plans_end(&next, owner), "{row}: the next advance");
        }
        cell.clean();
    }
}

fn gap_of(survey: &Survey, host: Host) -> Option<u64> {
    let zone = survey.observation().zone.as_ref().ok().unwrap();
    let view = zone.hosts.iter().find(|view| view.entry.host == host);
    view.unwrap().gap_us
}

/// A failed standby read clears the measured gap after the loop has planned an End for the held nomination. After a
/// repeat of the held report, the loop next plans an End on the second advance of the standby's report, when the
/// measured gap returns to `tick_us`.
#[test]
fn a_failed_read_behind_a_nomination_not_acted_on_plans_no_end_until_a_measured_advance() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let tick_us = cell.bounds.config().tick_us;
    cell.ends = false;
    let (held, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(gap_of(&held, standby), Some(tick_us));
    assert!(plans_end(&held, owner), "the nomination at its advance");
    cell.fixture.world.faults.reports.insert(standby);
    cell.silent.push(standby.get());
    let (failed, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(verdict_of(&failed, standby), HostEvidence::Live);
    assert_eq!(gap_of(&failed, standby), None);
    assert!(
        !plans_end(&failed, owner),
        "the held nomination behind a failed read"
    );
    cell.fixture.world.faults.reports.remove(&standby);
    let (repeat, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(verdict_of(&repeat, standby), HostEvidence::Live);
    assert_eq!(gap_of(&repeat, standby), None);
    assert!(!plans_end(&repeat, owner), "a repeat of the held report");
    cell.silent.retain(|&number| number != standby.get());
    let (first, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(gap_of(&first, standby), None);
    assert!(
        !plans_end(&first, owner),
        "the advance behind the failed read"
    );
    let (next, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(gap_of(&next, standby), Some(tick_us));
    assert!(plans_end(&next, owner), "the next advance");
    cell.clean();
}

/// A fresh writer seals `host`'s report under a boot nonce of its own, at sequence 1.
fn sealed_by_another_boot(host: Host, entries: &[VolumeEntry]) -> Vec<u8> {
    let period = core::num::NonZeroU64::new(super::config::REPORT_PERIOD_US).unwrap();
    let key = super::directory::host_key(host.get());
    let mut writer = crate::failover::report::Writer::new(host, &key, period).unwrap();
    let state = super::observe::host_state();
    writer.seal(&state, entries, 1, 0).unwrap()
}

/// The loop stamps a delayed nomination from a boot new to the reader as an advance with gap `None`. The live boot's
/// rise and promotion each yield gap `None`; its next advance plans the End.
#[test]
fn a_delayed_report_of_a_boot_the_reader_has_not_kept_plans_no_end_through_the_live_boot_s_return()
{
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let tick_us = cell.bounds.config().tick_us;
    let delayed = sealed_by_another_boot(standby, &[nomination(&cell, FRESH_US)]);
    cell.silent.push(standby.get());
    cell.fixture.world.reports.insert(standby, delayed);
    let (stale, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(verdict_of(&stale, standby), HostEvidence::Live);
    assert_eq!(gap_of(&stale, standby), None);
    assert!(
        !plans_end(&stale, owner),
        "the delayed report of another boot"
    );
    cell.silent.retain(|&number| number != standby.get());
    let (rose, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(verdict_of(&rose, standby), HostEvidence::Live);
    assert_eq!(gap_of(&rose, standby), None);
    assert!(!plans_end(&rose, owner), "the live boot's rise");
    let (promoted, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(gap_of(&promoted, standby), None);
    assert!(!plans_end(&promoted, owner), "the live boot's promotion");
    let (next, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(gap_of(&next, standby), Some(tick_us));
    assert!(plans_end(&next, owner), "the live boot's next advance");
    cell.clean();
}

/// The loop holds a measured nomination when a kept earlier boot reports a higher sequence. That report marks its
/// boot risen and clears the gap. The survey resumes planning the End on the live boot's next measured advance.
#[test]
fn a_kept_earlier_boot_s_return_behind_a_measured_nomination_plans_no_end_until_a_measured_advance()
{
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let tick_us = cell.bounds.config().tick_us;
    cell.ends = false;
    let period = core::num::NonZeroU64::new(super::config::REPORT_PERIOD_US).unwrap();
    let key = super::directory::host_key(standby.get());
    let mut other = crate::failover::report::Writer::new(standby, &key, period).unwrap();
    let state = super::observe::host_state();
    let entries = [nomination(&cell, FRESH_US)];
    cell.silent.push(standby.get());
    let first = other.seal(&state, &entries, 1, 0).unwrap();
    cell.fixture.world.reports.insert(standby, first);
    let (kept, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(gap_of(&kept, standby), None);
    cell.silent.retain(|&number| number != standby.get());
    let mut measured = None;
    for _ in 0..4 {
        let (survey, _) = nominated_tick(&mut cell, standby, FRESH_US);
        if gap_of(&survey, standby) == Some(tick_us) {
            measured = Some(survey);
            break;
        }
    }
    let measured = measured.expect("the live boot reaches a measured advance");
    assert!(plans_end(&measured, owner), "the measured nomination");
    cell.silent.push(standby.get());
    let risen = other
        .seal(&state, &entries, 1 + period.get(), period.get())
        .unwrap();
    cell.fixture.world.reports.insert(standby, risen);
    let (rose, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(verdict_of(&rose, standby), HostEvidence::Live);
    assert_eq!(gap_of(&rose, standby), None);
    assert!(
        !plans_end(&rose, owner),
        "the held nomination behind the kept boot's return"
    );
    cell.silent.retain(|&number| number != standby.get());
    let (promoted, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(gap_of(&promoted, standby), None);
    assert!(!plans_end(&promoted, owner), "the live boot's promotion");
    let (next, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(gap_of(&next, standby), Some(tick_us));
    assert!(plans_end(&next, owner), "the measured advance behind it");
    cell.clean();
}

/// The reader admits the restarted standby's boot on its first report and the loop records an advance with gap
/// `None`; the new boot's next advance plans the End.
#[test]
fn a_restarted_standby_s_first_report_plans_no_end_and_its_next_advance_does() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let tick_us = cell.bounds.config().tick_us;
    cell.fixture.reboot(standby.get());
    let (first, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(verdict_of(&first, standby), HostEvidence::Live);
    assert_eq!(gap_of(&first, standby), None);
    assert!(!plans_end(&first, owner), "the new boot's first report");
    let (next, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(gap_of(&next, standby), Some(tick_us));
    assert!(plans_end(&next, owner), "the new boot's next advance");
    cell.clean();
}

#[test]
fn the_second_advance_behind_a_survey_pause_past_the_listing_gap_plans_the_end() {
    use crate::failover::zone_loop::evidence::LISTING_GAP_TICKS;
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let tick_us = cell.bounds.config().tick_us;
    cell.ends = false;
    let (before, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert!(
        plans_end(&before, owner),
        "the standing nomination ahead of the pause"
    );
    cell.now_us += LISTING_GAP_TICKS * tick_us;
    let (first, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(verdict_of(&first, standby), HostEvidence::Live);
    assert_eq!(gap_of(&first, standby), None);
    assert!(
        !plans_end(&first, owner),
        "the advance on the call behind the pause"
    );
    let (second, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(verdict_of(&second, standby), HostEvidence::Live);
    assert_eq!(gap_of(&second, standby), Some(tick_us));
    assert!(
        plans_end(&second, owner),
        "the second advance behind the pause"
    );
    cell.clean();
}

#[test]
fn a_report_accepted_at_a_loop_time_below_the_previous_stamp_reads_gap_none_and_plans_no_end() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let tick_us = cell.bounds.config().tick_us;
    cell.ends = false;
    let (before, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert!(plans_end(&before, owner), "the nomination at its advance");
    cell.now_us -= 2 * tick_us;
    let (rewound, _) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(verdict_of(&rewound, standby), HostEvidence::Live);
    assert_eq!(gap_of(&rewound, standby), None);
    assert!(
        !plans_end(&rewound, owner),
        "the advance below the previous stamp"
    );
    cell.clean();
}

#[test]
fn an_unrecorded_instance_listed_beside_the_owner_s_alarms_foreign_ahead_of_its_first_detach() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby;
    let foreign = instance(9).as_str().to_owned();
    cell.lose(owner.get());
    let ended = |cell: &Cell| {
        let latest = cell.volume(1).latest(owner).map(|(_, entry)| entry.kind);
        latest == Some(EventKind::Ended)
    };
    run(&mut cell, standby, TICKS, ended);
    assert!(ended(&cell), "no End within {TICKS} ticks");
    attachments(&mut cell).push(foreign.clone());
    let seen = run(&mut cell, standby, 10, |_| false);
    let outcomes: Vec<&Outcome> = seen.iter().flat_map(|(_, outcomes)| outcomes).collect();
    let foreign_alarm = |outcome: &&Outcome| alarmed(owner, Reason::Foreign)(outcome);
    assert!(outcomes.iter().any(foreign_alarm), "{outcomes:?}");
    assert_eq!(detach_calls(&cell, owner), 0);
    assert!(!marked(&cell.volume(1), owner));
    attachments(&mut cell).retain(|id| *id != foreign);
    run(&mut cell, standby, TICKS, |cell| {
        detach_calls(cell, owner) > 0
    });
    assert_eq!(detach_calls(&cell, owner), 1);
    cell.clean();
}

#[test]
fn a_marked_predecessor_that_lists_beside_a_wide_record_alarms_fence_and_takes_no_detach() {
    let _narrow = crate::storage::store_tests::narrow_writer();
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby;
    cell.lose(owner.get());
    run(&mut cell, standby, TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    assert!(marked(&cell.volume(1), owner));
    cell.drops = false;
    take_over(&cell, 1);
    assert_ne!(cell.shard(1).owner, owner);
    super::wide_record::chain_ending_at(&cell, super::wide_record::NARROW_END + 1);
    attachments(&mut cell).push(instance(owner.get()).as_str().to_owned());
    let calls = detach_calls(&cell, owner);
    let (survey, outcomes) = cell.tick();
    let detach = Step::Detach {
        shard: cell.shard(1).shard,
        host: owner,
    };
    assert!(survey.plan().steps.is_empty(), "{:?}", survey.plan().steps);
    assert_eq!(survey.plan().relisted, [detach]);
    let sighted = |outcome: &Outcome| {
        outcome.step == detach && outcome.verdict == Verdict::Alarm(Reason::Fence)
    };
    assert!(outcomes.iter().any(sighted), "{outcomes:?}");
    assert_eq!(detach_calls(&cell, owner), calls);
}

#[test]
fn a_marked_predecessor_that_lists_after_the_takeover_alarms_fence_on_the_next_survey() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby;
    cell.lose(owner.get());
    run(&mut cell, standby, TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    assert!(marked(&cell.volume(1), owner));
    cell.drops = false;
    take_over(&cell, 1);
    assert_ne!(cell.shard(1).owner, owner);
    attachments(&mut cell).push(instance(owner.get()).as_str().to_owned());
    let (survey, outcomes) = cell.tick();
    let detach = Step::Detach {
        shard: cell.shard(1).shard,
        host: owner,
    };
    assert_eq!(survey.plan().relisted, [detach]);
    let sighted = |outcome: &Outcome| {
        outcome.step == detach && outcome.verdict == Verdict::Alarm(Reason::Fence)
    };
    assert!(outcomes.iter().any(sighted), "{outcomes:?}");
    assert_eq!(
        detach_calls(&cell, owner),
        1,
        "no detach without a witness of the entry"
    );
    assert!(marked(&cell.volume(1), owner));
    let active = cell.shard(1).active;
    cell.fixture.world.faults.unlisted.insert(active);
    let (_, unread) = cell.tick();
    assert!(
        unread.iter().any(sighted),
        "a failed point read: {unread:?}"
    );
    let spent = cell.bounds.clone().spent();
    (cell.bounds, cell.zone.bounds) = (spent.clone(), spent);
    let (_, budgeted) = cell.tick();
    assert!(budgeted.iter().any(sighted), "a spent budget: {budgeted:?}");
    assert_eq!(detach_calls(&cell, owner), 1);
    cell.clean();
}

#[test]
fn a_marked_owner_whose_instance_another_entry_binds_takes_no_repeat_detach() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby;
    cell.lose(owner.get());
    run(&mut cell, standby, TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    assert!(marked(&cell.volume(1), owner));
    let standing = standby.unwrap();
    plant_volume(&cell, 1, |held| {
        let at = held.live(standing).unwrap();
        let entry = held.events.iter_mut().find(|entry| entry.seq == at);
        entry.unwrap().instance = Some(instance(owner.get()));
    });
    attachments(&mut cell).push(instance(owner.get()).as_str().to_owned());
    let (survey, outcomes) = cell.tick();
    let detach = Step::Detach {
        shard: cell.shard(1).shard,
        host: owner,
    };
    assert!(
        survey.plan().refused.contains(&detach),
        "{:?}",
        survey.plan()
    );
    assert!(
        !survey.plan().steps.contains(&detach),
        "the shared detach runs: {:?}",
        survey.plan()
    );
    let refused = |outcome: &Outcome| {
        outcome.step == detach && outcome.verdict == Verdict::Alarm(Reason::Binding)
    };
    assert!(outcomes.iter().any(refused), "{outcomes:?}");
    let moved = |outcome: &Outcome| {
        outcome.step == detach && outcome.verdict == Verdict::Wait(Reason::Moved)
    };
    assert!(!outcomes.iter().any(moved), "{outcomes:?}");
    assert_eq!(detach_calls(&cell, owner), 1, "no repeat detach");
    cell.clean();
}

#[test]
fn a_host_with_two_marks_in_the_record_alarms_fence_once_on_a_tick_that_lists_it() {
    use crate::failover::records::{ERA, attachment_key};
    use crate::failover::report::alarm_tests::controls::slot;
    use crate::failover::report::status::{ALARMS, Alarmed};
    let (mut cell, deposed) = fenced_cell();
    let standby = cell.shard(1).standby;
    cell.lose(deposed.get());
    run(&mut cell, standby, TICKS, |cell| {
        marked(&cell.volume(1), deposed)
    });
    assert!(marked(&cell.volume(1), deposed));
    cell.drops = false;
    take_over(&cell, 1);
    plant_volume(&cell, 1, |held| {
        let (first, _) = held.latest_entry(deposed).unwrap();
        let second = held.push(EventKind::Attach, deposed, ERA).unwrap();
        for entry in &mut held.events {
            if entry.seq == first {
                entry.kind = EventKind::Gone;
            } else if entry.seq == second {
                entry.kind = EventKind::Ended;
                entry.instance = Some(instance(deposed.get()));
            }
        }
        held.push(EventKind::Detach, deposed, ERA).unwrap();
        let pair = held.pairs.iter_mut().find(|pair| pair.host == deposed);
        let pair = pair.unwrap();
        pair.attach = second;
        pair.pair.key = attachment_key(second).unwrap();
    });
    let held = cell.volume(1);
    let mark = |kind: EventKind, bound: bool| kind == EventKind::Detach && !bound;
    let marks = held.events.iter().filter(|entry| entry.host == deposed);
    let marks = marks.filter(|entry| mark(entry.kind, entry.instance.is_some()));
    assert_eq!(marks.count(), 2);
    assert!(marked(&held, deposed));
    attachments(&mut cell).push(instance(deposed.get()).as_str().to_owned());
    let counted = |cell: &Cell| cell.zone.telemetry.events.alarms[slot(ALARMS, Alarmed::Fence)];
    let before = counted(&cell);
    let (_, outcomes) = cell.tick();
    let alarms = (outcomes.iter()).filter(|outcome| alarmed(deposed, Reason::Fence)(outcome));
    assert_eq!(alarms.count(), 1, "{outcomes:?}");
    assert_eq!(counted(&cell), before + 1);
    cell.clean();
}

#[test]
fn the_fleet_tick_log_holds_each_alarm_only_step_actuate_reports() {
    use crate::net::takeover_history_tests::fleet::degraded::{Kind, Logged};
    let behind = |survey: &Survey, outcomes: &[Outcome]| -> Vec<(Kind, u32)> {
        let rows = outcomes[survey.plan().steps.len()..].iter();
        let row = |outcome: &Outcome| (Kind::of(&outcome.step), outcome.step.shard().get());
        rows.map(row).collect()
    };
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let shard = cell.shard(1).shard;
    fill(&cell, bystander(&cell));
    let (survey, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
    assert_eq!(
        survey.plan().capped,
        [Step::End {
            shard,
            host: owner,
            fenced: true
        }]
    );
    let logged = Logged::of(&survey);
    assert_eq!(logged.refused, behind(&survey, &outcomes));
    assert_eq!(logged.refused, [(Kind::End, shard.get())]);
    cell.clean();

    let (mut cell, deposed) = fenced_cell();
    let standby = cell.shard(1).standby;
    cell.lose(deposed.get());
    run(&mut cell, standby, TICKS, |cell| {
        marked(&cell.volume(1), deposed)
    });
    assert!(marked(&cell.volume(1), deposed));
    cell.drops = false;
    let successor = take_over(&cell, 1);
    attachments(&mut cell).push(instance(deposed.get()).as_str().to_owned());
    let detach = Step::Detach {
        shard,
        host: deposed,
    };
    let (survey, outcomes) = cell.tick();
    assert_eq!(survey.plan().relisted, [detach]);
    assert!(
        !survey.plan().steps.contains(&detach),
        "{:?}",
        survey.plan()
    );
    let logged = Logged::of(&survey);
    assert_eq!(logged.refused, behind(&survey, &outcomes));
    assert_eq!(logged.refused, [(Kind::Detach, shard.get())]);
    assert_eq!(logged.steps.len(), survey.plan().steps.len());
    assert!(!logged.fenced.contains(&(Kind::Detach, shard.get())));

    cell.run_until(TICKS, enrolled);
    let next = cell.shard(1).standby.expect("the successor's standby");
    fill(&cell, free_host(&cell, &[deposed]));
    let (survey, outcomes) = nominated_tick(&mut cell, next, FRESH_US);
    let end = Step::End {
        shard,
        host: successor,
        fenced: true,
    };
    assert_eq!(survey.plan().capped, [end]);
    assert!(survey.plan().relisted.is_empty(), "{:?}", survey.plan());
    assert!(survey.plan().steps.contains(&detach), "{:?}", survey.plan());
    let rows = behind(&survey, &outcomes);
    assert_eq!(Logged::of(&survey).refused, rows);
    assert_eq!(rows, [(Kind::End, shard.get())]);
    cell.clean();
}

pub(super) fn fence_steps(survey: &Survey, owner: Host) -> (bool, bool) {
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
pub(super) fn awaits_flip(cell: &Cell) -> bool {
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

pub(super) fn nominated_step(cell: &mut Cell, owner: Host) -> ((bool, bool), bool, Vec<Outcome>) {
    let awaits = awaits_flip(cell);
    let (survey, outcomes) = match cell.shard(1).standby {
        Some(standby) => nominated_tick(cell, standby, FRESH_US),
        None => cell.tick(),
    };
    (fence_steps(&survey, owner), awaits, outcomes)
}

/// ONE-FENCE (`flip_awaits` in `zone_loop::plan`): abandoning shard 1's spare reopens the takeover fence for the
/// owner's `End` on the next survey. Both hosts have left the volume, so that end waits for its second listing.
#[test]
fn an_abandoned_spare_gives_the_owner_s_end_back_to_the_takeover_fence() {
    use super::replace::{flipped, lost_zone, named};
    use super::turns::replace_of;
    use crate::failover::zone_loop::replace::Replaced;
    let (mut cell, lost) = lost_zone();
    let owner = cell.shard(1).owner;
    named(&mut cell);
    let unlisted = instance(lost.standby.unwrap().get());
    cell.fixture.world.detach(lost.active, unlisted);
    let host = cell.shard(1).spare.map(|(_, host)| host).unwrap();
    let mut rows = Vec::new();
    while !flipped(&cell, &lost) && rows.len() < TICKS {
        let (steps, awaits, outcomes) = nominated_step(&mut cell, owner);
        let replaced = replace_of(&outcomes, 1).and_then(|outcome| outcome.replaced);
        let asked = outcomes.iter().any(waiting_end(owner));
        rows.push((steps, awaits, replaced, asked));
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
        "the survey behind the abandon asks the owner's end: {rows:?}"
    );
    let renamed = (rows.iter().skip(abandon + 1)).position(|row| row.1);
    assert!(renamed.is_some(), "the next attempt's spare is named");
    cell.clean();
}

/// The helper writes the modified shard 1 record directly to the store.
pub(super) fn plant_shard(cell: &Cell, change: impl FnOnce(&mut ShardRecord)) {
    let mut planted = cell.shard(1);
    change(&mut planted);
    plant_shard_of(cell.store(), planted);
}

pub(super) fn plant_shard_of(store: &crate::storage::store::sim::Shared, planted: ShardRecord) {
    use crate::storage::store::{Outcome as Written, Store, Tracked, Write};
    let key = Key::Shard(super::actuate::shard(1));
    let mut store = store.clone();
    let item = store.0.borrow().current(&key).cloned().unwrap();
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
    use crate::failover::evidence::Pair;
    use crate::failover::records::{RecordedPair, attachment_key};
    let (mut cell, lost) = lost_zone();
    let (owner, standby) = (lost.owner, lost.standby.unwrap());
    let displaced = cell.volume(1);
    let seq = displaced.live(standby).unwrap();
    let era = displaced.event(seq).unwrap().era;
    let pair = displaced.enrolled(standby).unwrap();
    let displaced_pair = displaced.enrolled(owner).unwrap();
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
        let own = held.live(flipped.owner).unwrap();
        let own = RecordedPair {
            host: flipped.owner,
            pair: Pair {
                key: attachment_key(own).unwrap(),
                ..displaced_pair
            },
            attach: own,
            limits: None,
        };
        held.pairs.extend([
            own,
            RecordedPair {
                host,
                pair,
                attach,
                limits: None,
            },
        ]);
    });
    plant_shard(&cell, |record| {
        record.attempts = 1;
        record.standby = Some(standby);
    });
    (cell.fixture.world).attach(flipped.active, instance(standby.get()));
    assert!(!awaits_flip(&cell));
    let steps = [(); 2].map(|()| {
        let (survey, _) = nominated_tick(&mut cell, standby, FRESH_US);
        fence_steps(&survey, flipped.owner)
    });
    assert_eq!(steps, [(false, false), (true, false)]);
}

#[test]
fn a_loss_fence_past_its_bound_with_no_detach_gives_the_owner_s_end_back_to_the_takeover_fence() {
    use super::replace::{flipped, lost_zone, named};
    let (mut cell, lost) = lost_zone();
    let owner = cell.shard(1).owner;
    named(&mut cell);
    cell.fixture
        .world
        .volume(lost.active, super::observe::unvalued());
    let mut rows = Vec::new();
    while rows.len() < TICKS {
        let (steps, awaits, outcomes) = nominated_step(&mut cell, owner);
        let sent = outcomes
            .iter()
            .any(|outcome| matches!(outcome.step, Step::Replace { .. }) && outcome.reply.is_some());
        rows.push((steps.0, awaits, sent));
        if steps.0 {
            break;
        }
    }
    let ended = (rows.iter())
        .position(|row| row.0)
        .expect("the owner's End is planned once the loss fence passes its bound");
    assert!(
        rows[ended].1,
        "the replacement still awaits its flip: {rows:?}"
    );
    assert!(
        ended > 0,
        "the End waits behind the loss fence's bound: {rows:?}"
    );
    assert!(
        rows.iter().all(|row| !row.2),
        "the loss fence sent no detach: {rows:?}"
    );
    assert!(!flipped(&cell, &lost));
}

#[test]
fn a_loss_fence_past_its_bound_over_a_receipt_that_holds_a_fence_mark_keeps_the_owner_s_end_deferred()
 {
    use super::replace::{flipped, lost_zone, named, peer};
    use crate::failover::loss::FenceMark;
    use crate::failover::reconcile::StandbyGate;
    for marked in [false, true] {
        let (mut cell, lost) = lost_zone();
        let owner = cell.shard(1).owner;
        named(&mut cell);
        cell.fixture
            .world
            .volume(lost.active, super::observe::unvalued());
        if marked {
            let record = cell.shard(1);
            let gate = StandbyGate::qualified();
            let mut other = peer(&cell);
            let (target, spare) = (Target::of(&record), record.spare.unwrap());
            let witness = other.displacement(&gate, record.shard, target, spare, &[], &[]);
            let mark = FenceMark {
                volume: lost.active,
                streak: 1,
                origin_us: cell.now_us,
            };
            (other.bar_marked(&gate, &witness.unwrap(), Some(mark))).unwrap();
        }
        let mut ended = false;
        for _ in 0..TICKS {
            let (steps, awaits, _) = nominated_step(&mut cell, owner);
            assert!(awaits, "{marked}: the replacement awaits its flip");
            ended = steps.0;
            if ended {
                break;
            }
        }
        assert_eq!(
            ended, !marked,
            "the owner's End is planned behind the bound of a loss fence with no mark alone"
        );
        assert!(!flipped(&cell, &lost), "{marked}");
    }
}

#[test]
fn a_takeover_the_loss_stage_defers_with_no_fence_alarms_fence_from_the_stage_s_bound_with_no_replace_step()
 {
    use super::replace::{flipped, lost_zone, named};
    use super::turns::replace_of;
    for ended in [false, true] {
        let (mut cell, lost) = lost_zone();
        named(&mut cell);
        let (owner, shard) = (lost.owner, lost.shard);
        let host = owner;
        let deferred = match ended {
            false => Step::End {
                shard,
                host,
                fenced: true,
            },
            true => {
                plant_volume(&cell, 1, |held| {
                    let seq = held.live(owner).unwrap();
                    let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
                    entry.unwrap().kind = EventKind::Ended;
                });
                (cell.fixture.world).detach(lost.active, instance(owner.get()));
                Step::ReleaseAttach { shard, host }
            }
        };
        let mut held = cell.fixture.listing.clone().unwrap();
        held.version += 1;
        held.zone_hold = true;
        cell.fixture.listing = Some(held);
        let bound = cell.zone.stage_from(shard).expect("the loss stage") + cell.bounds.fence_us();
        let mut alarms = 0;
        while cell.now_us < bound + 30_000_000 {
            let at = cell.now_us;
            let (steps, awaits, outcomes) = nominated_step(&mut cell, owner);
            assert!(awaits, "{ended} {at}");
            assert_eq!(steps, (false, false), "{ended} {at}: the deferral stays");
            assert_eq!(replace_of(&outcomes, 1), None, "{ended} {at}");
            let lines = outcomes.iter().filter(|line| owner_step(owner)(line));
            let lines: Vec<(Step, Verdict)> = lines.map(|line| (line.step, line.verdict)).collect();
            match at >= bound {
                true => assert_eq!(lines, [(deferred, Verdict::Alarm(Reason::Fence))]),
                false => assert_eq!(lines, [], "{ended} {at} {bound}"),
            }
            alarms += usize::from(at >= bound);
        }
        assert_eq!(alarms, 3, "{ended}");
        assert_eq!(cell.zone.fence_from(shard), None, "{ended}");
        assert!(!flipped(&cell, &lost), "{ended}");
    }
}

#[test]
fn an_overdue_fence_of_an_earlier_attempt_keeps_the_next_attempt_s_deferral() {
    use super::replace::{lost_zone, named};
    use crate::failover::loss::Receipt;
    use crate::failover::records::Record;
    use crate::storage::store::{Store, Write};
    let run = |plant_at: Option<usize>| {
        let (mut cell, lost) = lost_zone();
        let owner = cell.shard(1).owner;
        named(&mut cell);
        cell.fixture
            .world
            .volume(lost.active, super::observe::unvalued());
        for at in 0..TICKS {
            if plant_at == Some(at) {
                let key = Key::Replacement(super::actuate::shard(1));
                let item = cell.store().0.borrow().current(&key).cloned().unwrap();
                let mut next = Receipt::decode(&item.value).unwrap();
                next.attempt += 1;
                let write = Write::Exact {
                    expect: item.version,
                    value: next.encode(),
                };
                let mut raw = cell.store().clone();
                assert!(matches!(
                    raw.write(&key, &write),
                    crate::storage::store::Outcome::Committed(_)
                ));
            }
            let (steps, awaits, _) = nominated_step(&mut cell, owner);
            if steps.0 || plant_at == Some(at) {
                return (at, steps.0, awaits);
            }
        }
        panic!("no End within {TICKS} ticks");
    };
    let (lapse, ended, _) = run(None);
    assert!(ended && lapse > 0, "the control's End waits for the lapse");
    let (_, ended, awaits) = run(Some(lapse));
    assert!(awaits, "the next attempt's receipt awaits its flip");
    assert!(
        !ended,
        "an earlier attempt's overdue fence lifts the next attempt's deferral"
    );
}

#[test]
fn a_held_mark_writer_keeps_the_owner_s_end_deferred_past_the_loss_fence_s_bound_under_fence() {
    use super::replace::{flipped, lost_zone, named};
    use super::turns::replace_of;
    use crate::failover::zone_loop::actuate::{Reason, Verdict};
    let writer_held = crate::failover::loss::WriterHeld::set();
    let (mut cell, lost) = lost_zone();
    let owner = cell.shard(1).owner;
    named(&mut cell);
    cell.fixture
        .world
        .volume(lost.active, super::observe::unvalued());
    let (mut ended, mut alarms) = (false, 0);
    for _ in 0..TICKS {
        let (steps, awaits, outcomes) = nominated_step(&mut cell, owner);
        ended |= steps.0;
        assert!(awaits, "the replacement awaits its flip");
        let fenced = replace_of(&outcomes, 1).map(|step| step.verdict);
        alarms += usize::from(fenced == Some(Verdict::Alarm(Reason::Fence)));
    }
    drop(writer_held);
    assert!(
        !ended,
        "the writer-held build plans the owner's End behind the bound"
    );
    assert!(alarms > 0, "the loss fence's bound raises no Fence alarm");
    assert!(!flipped(&cell, &lost));
}

#[test]
fn a_receipt_past_the_next_generation_leaves_the_owner_s_end_to_the_takeover_fence() {
    use super::replace::{lost_zone, named};
    use crate::failover::loss::Receipt;
    let (mut cell, _lost) = lost_zone();
    let owner = cell.shard(1).owner;
    named(&mut cell);
    assert!(
        awaits_flip(&cell),
        "the named spare's receipt awaits its flip"
    );
    let mut other = super::actuate::reconciler_client(cell.store());
    let key = Key::Replacement(super::actuate::shard(1));
    let read = other.read::<Receipt>(key).unwrap();
    let mut far = read.value().clone();
    far.request.generation =
        crate::net::ownership::ShardGeneration::new(far.request.generation.get() + 1).unwrap();
    other.replace(&read, far).unwrap();
    let (steps, _, _) = nominated_step(&mut cell, owner);
    assert!(
        steps.0,
        "a receipt the Replace step refuses leaves the owner's End planned"
    );
}

#[test]
fn the_fence_ends_no_unbound_owner_entry_by_a_row_that_the_owner_s_statement_contradicts() {
    use super::first_binding::{bound, run_stray};
    use super::reclaim::{detaches, rebind};
    for stated in [Some(false), Some(true), None] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let own = instance(owner.get());
        let stray = run_stray(&mut cell);
        rebind(&cell, owner, None);
        if let Some(agrees) = stated {
            let states = if agrees { own } else { stray };
            cell.fixture.stated.insert(owner.get(), states);
        }
        let end = Step::End {
            shard: Shard::new(1).unwrap(),
            host: owner,
            fenced: true,
        };
        let mut seen = Vec::new();
        for _ in 0..6 {
            let at = cell.now_us;
            let (survey, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
            let vetoed = survey.plan().mismatched.contains(&end);
            assert_eq!(vetoed, stated == Some(false), "{stated:?} {at}");
            seen.push((at, outcomes));
        }
        let ended = first_at(&seen, advanced_end(owner)).is_some();
        let alarmed = first_at(&seen, end_alarmed(owner, Reason::RowMismatch)).is_some();
        assert_eq!(
            (ended, alarmed),
            (stated != Some(false), stated == Some(false)),
            "{stated:?}"
        );
        let held = cell.volume(1);
        let (_, event) = held.latest(owner).unwrap();
        match stated {
            Some(false) => {
                assert_eq!((event.kind, event.instance), (EventKind::Attach, None));
                assert_eq!(bound(&cell, 1, owner), None);
                assert!(!detaches(&cell).contains(&own));
            }
            _ => assert_eq!(event.instance, Some(own), "{stated:?}"),
        }
    }
}

#[test]
fn a_fence_whose_volume_listing_stays_unread_behind_the_end_alarms_fence_at_the_bound() {
    for (sent, late) in [(0, false), (1, false), (1, true)] {
        let row = format!("{sent} detaches, late {late}");
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby;
        let (fence_us, tick_us) = (cell.bounds.fence_us(), cell.bounds.config().tick_us);
        if late {
            (cell.fixture.world.faults.detach).extend([DetachFault::Lingers; 64]);
        }
        cell.lose(owner.get());
        run(&mut cell, standby, TICKS, |cell| {
            let latest = cell.volume(1).latest(owner).map(|(_, entry)| entry.kind);
            latest == Some(EventKind::Ended) && detach_calls(cell, owner) == sent
        });
        assert_eq!(detach_calls(&cell, owner), sent, "premise: the detaches");
        let from = cell.now_us;
        if late {
            let ahead = run(&mut cell, standby, TICKS, |cell| {
                cell.now_us >= from + fence_us - 4 * tick_us
            });
            assert_eq!(
                first_at(&ahead, alarmed(owner, Reason::Fence)),
                None,
                "{row}"
            );
        }
        let (unread, calls) = (cell.now_us, detach_calls(&cell, owner));
        cell.fixture.world.faults.volumes = true;
        let seen = run(&mut cell, standby, TICKS, |cell| {
            cell.now_us > from + fence_us + 8 * tick_us
        });
        let alarm = first_at(&seen, alarmed(owner, Reason::Fence)).expect("the fence's alarm");
        assert!(
            alarm + tick_us >= from + fence_us && alarm <= from + fence_us + 2 * tick_us,
            "{row}: the alarm at {alarm}, the fence from {from}, the listing unread from {unread}"
        );
        for (at, outcomes) in seen.iter().filter(|(at, _)| *at >= alarm) {
            let alarms = outcomes.iter().any(alarmed(owner, Reason::Fence));
            assert!(alarms, "{row}: silent at {at} behind the alarm at {alarm}");
        }
        assert_eq!(
            detach_calls(&cell, owner),
            calls,
            "{row}: no detach unlisted"
        );
        assert!(!marked(&cell.volume(1), owner), "{row}: no mark unlisted");
        cell.fixture.world.faults.volumes = false;
        cell.fixture.world.faults.detach.clear();
        run(&mut cell, standby, TICKS, |cell| {
            marked(&cell.volume(1), owner)
        });
        assert!(marked(&cell.volume(1), owner), "{row}: no mark");
        cell.clean();
    }
}

#[test]
fn a_fence_reads_the_directory_row_of_an_unbound_entry_s_host_in_another_zone() {
    for third in [true, false] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby;
        let elsewhere = if third { bystander(&cell) } else { owner };
        let own = instance(elsewhere.get()).as_str().to_owned();
        plant_volume(&cell, 1, |held| {
            if third {
                (held.push(EventKind::Attach, elsewhere, crate::failover::records::ERA)).unwrap();
            }
            let seq = held.live(elsewhere).unwrap();
            let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
            entry.unwrap().instance = None;
        });
        if third {
            attachments(&mut cell).push(own);
        }
        let mut listing = super::directory::listing(cell.fixture.hosts, cell.fixture.shards);
        let row = (listing.hosts.iter_mut()).find(|entry| entry.host == elsewhere);
        row.unwrap().placement.zone = crate::failover::standbys::Zone(2);
        cell.fixture.listing = Some(listing);
        cell.restart();
        let seen = run(&mut cell, standby, TICKS, |cell| {
            marked(&cell.volume(1), owner)
        });
        let mut outcomes = seen.iter().flat_map(|(_, outcomes)| outcomes);
        let foreign = outcomes.find(|outcome| alarmed(owner, Reason::Foreign)(outcome));
        assert_eq!(foreign, None, "third {third}: {elsewhere:?} elsewhere");
        assert!(
            marked(&cell.volume(1), owner),
            "third {third}: no mark within {TICKS} ticks"
        );
        cell.clean();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    Lost,
    Silent,
    NoEntry,
    Serving,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cause {
    StandbyUnlisted,
    FullRecord,
    BoundElsewhere,
    SharedInstance,
    ListingUnread,
    GoneRelisted,
}

impl Cause {
    fn verdict(self) -> Option<Reason> {
        match self {
            Self::StandbyUnlisted | Self::ListingUnread => None,
            Self::FullRecord => Some(Reason::EntryCap),
            Self::BoundElsewhere | Self::SharedInstance | Self::GoneRelisted => {
                Some(Reason::Binding)
            }
        }
    }

    fn set(self, cell: &mut Cell, held: bool) {
        let (record, third) = (cell.shard(1), bystander(cell));
        let (owner, standby) = (record.owner, record.standby.unwrap());
        let own = instance(standby.get()).as_str().to_owned();
        let bind = |volume: &mut VolumeRecord, host: Host, to| {
            let seq = volume.live(host).unwrap();
            let entry = volume.events.iter_mut().find(|entry| entry.seq == seq);
            entry.unwrap().instance = to;
        };
        match self {
            Self::StandbyUnlisted => {
                attachments(cell).retain(|id| *id != own);
                if !held {
                    attachments(cell).push(own);
                }
            }
            Self::ListingUnread => cell.fixture.world.faults.volumes = held,
            Self::FullRecord if held => fill(cell, third),
            Self::FullRecord => {
                plant_volume(cell, 1, |volume| volume.events.retain(|e| e.host != third));
            }
            Self::BoundElsewhere => plant_volume(cell, 1, |volume| {
                volume.events.retain(|event| event.host != third);
                bind(volume, owner, None);
                if held {
                    let era = crate::failover::records::ERA;
                    volume.push(EventKind::Ended, third, era).unwrap();
                    let entry = volume.events.last_mut();
                    entry.unwrap().instance = Some(instance(owner.get()));
                }
            }),
            Self::GoneRelisted => {
                let listed = instance(owner.get());
                if held {
                    plant_volume(cell, 1, |volume| {
                        volume.events.retain(|event| event.host != third);
                        bind(volume, owner, None);
                        let era = crate::failover::records::ERA;
                        volume.push(EventKind::Gone, third, era).unwrap();
                        volume.events.last_mut().unwrap().instance = Some(listed);
                    });
                }
                let listed = listed.as_str().to_owned();
                attachments(cell).retain(|id| *id != listed);
                if held {
                    attachments(cell).push(listed);
                }
            }
            Self::SharedInstance => plant_volume(cell, 1, |volume| {
                let bound = if held { standby } else { owner };
                bind(volume, owner, Some(instance(bound.get())));
                let kept = (!held).then(|| instance(standby.get()));
                bind(volume, standby, kept);
            }),
        }
    }
}

struct Held {
    cell: Cell,
    owner: Host,
    standby: Host,
    is: Owner,
    parts: Vec<crate::failover::report::status::ZonePart>,
    pages: usize,
    warming: bool,
}

impl Held {
    fn new(is: Owner) -> Self {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        match is {
            Owner::Lost => cell.lose(owner.get()),
            Owner::Silent => cell.silent.push(owner.get()),
            Owner::NoEntry | Owner::Serving => {}
        }
        Self {
            cell,
            owner,
            standby,
            is,
            parts: Vec::new(),
            pages: 0,
            warming: false,
        }
    }

    fn tick(&mut self, nominates: bool) -> (u64, bool, Vec<Outcome>) {
        let cell = &mut self.cell;
        let record = cell.shard(1);
        let waiting = nominates.then(|| nomination(cell, FRESH_US));
        let serving = (self.is == Owner::Serving).then(|| VolumeEntry {
            shard: record.shard,
            tenure: held_tenure(Target::of(&record)),
            phase: Some(OwnerPhase::Serving),
            serving: Some(crate::failover::serving::State::Serving),
            ..bare(record.active.as_str(), RecordedRole::Owner)
        });
        for number in 1..=cell.fixture.hosts {
            let entry = match number {
                _ if number == self.standby.get() => waiting,
                _ if number == self.owner.get() => serving,
                _ => None,
            };
            if !cell.silent.contains(&number) {
                cell.fixture.publish(number, entry.as_slice());
            }
        }
        let (at, directory) = (cell.now_us, Ok(cell.fixture.directory()));
        let tick = (cell.zone).tick(directory, &mut cell.fixture.world, at);
        let nominated = !tick.survey.plan().awaited.is_empty();
        self.warming = tick.survey.status().holds.warm_up;
        let outcomes = cell.actuate(&tick.survey);
        cell.after_actuate();
        self.parts.drain(..self.parts.len().saturating_sub(1));
        self.parts.push(tick.part);
        self.pages +=
            crate::failover::report::alarm_tests::fired_on_parts("fence-overdue", &self.parts);
        (at, nominated, outcomes)
    }

    fn overdue_from_three_settle_times(
        &mut self,
        row: &str,
        mut each: impl FnMut(&mut Cell, u64, &[Outcome]),
    ) {
        let config = self.cell.bounds.config();
        let (settle_us, tick_us) = (config.detach_settle_us, config.tick_us);
        let (mut from, mut fence) = (None, false);
        for _ in 0..TICKS {
            let (at, nominated, outcomes) = self.tick(true);
            let pages = usize::from(fence);
            assert_eq!(self.paged(), pages, "{row}: fence-overdue at {at}");
            let first = if self.warming { at + tick_us } else { at };
            let from = *from.get_or_insert(first);
            assert!(nominated, "{row}: the nomination stands at {at}");
            fence = outcomes.iter().any(overdue_end(self.owner));
            let due = at >= from + 3 * settle_us;
            assert_eq!(fence, due, "{row}: Fence at {at} from {from}");
            if !self.warming {
                each(&mut self.cell, at, &outcomes);
            }
            if at >= from + 4 * settle_us {
                return;
            }
        }
        panic!("{row}: no survey four settle times behind the first within {TICKS} ticks");
    }

    fn paged(&self) -> usize {
        self.pages
    }
}

fn overdue_end(owner: Host) -> impl Fn(&Outcome) -> bool {
    end_alarmed(owner, Reason::Fence)
}

#[test]
fn a_nominated_end_that_any_cause_holds_back_alarms_fence_at_the_bound_and_goes_out_behind_it() {
    let table = [
        (Owner::Lost, Cause::StandbyUnlisted),
        (Owner::Silent, Cause::StandbyUnlisted),
        (Owner::NoEntry, Cause::StandbyUnlisted),
        (Owner::Serving, Cause::StandbyUnlisted),
        (Owner::Lost, Cause::FullRecord),
        (Owner::Serving, Cause::FullRecord),
        (Owner::Lost, Cause::BoundElsewhere),
        (Owner::Serving, Cause::BoundElsewhere),
        (Owner::Lost, Cause::SharedInstance),
        (Owner::Lost, Cause::ListingUnread),
        (Owner::Serving, Cause::ListingUnread),
        (Owner::Lost, Cause::GoneRelisted),
        (Owner::Serving, Cause::GoneRelisted),
    ];
    crate::failover::sim::on_threads(table.len(), |at| {
        let (is, cause) = table[at];
        let row = format!("{is:?} {cause:?}");
        let mut held = Held::new(is);
        let owner = held.owner;
        cause.set(&mut held.cell, true);
        let before = held.cell.volume(1);
        let mut named = false;
        held.overdue_from_three_settle_times(&row, |cell, _, outcomes| {
            assert!(!outcomes.iter().any(advanced_end(owner)), "{row}");
            named |= (cause.verdict())
                .is_none_or(|reason| outcomes.iter().any(end_alarmed(owner, reason)));
            if cause == Cause::StandbyUnlisted {
                cause.set(cell, true);
            }
        });
        assert!(named, "{row}: the cause keeps its own verdict");
        for _ in 0..5 {
            let (at, _, outcomes) = held.tick(true);
            assert!(
                outcomes.iter().any(overdue_end(owner)),
                "{row}: silent at {at} behind the alarm"
            );
            if cause == Cause::StandbyUnlisted {
                cause.set(&mut held.cell, true);
            }
        }
        assert_eq!(held.paged(), 1, "{row}: one firing of fence-overdue");
        assert_eq!(held.cell.volume(1), before, "{row}: no volume write");
        assert_eq!(detach_calls(&held.cell, owner), 0, "{row}");
        cause.set(&mut held.cell, false);
        let gone = (0..TICKS).any(|_| {
            let (.., outcomes) = held.tick(true);
            outcomes.iter().any(advanced_end(owner))
        });
        assert!(gone, "{row}: no End behind the cause");
        held.cell.clean();
    });
}

#[test]
fn a_nomination_that_lapses_starts_the_held_end_s_clock_anew() {
    let mut held = Held::new(Owner::Lost);
    let (owner, cause) = (held.owner, Cause::FullRecord);
    let (fence_us, tick_us) = (
        held.cell.bounds.fence_us(),
        held.cell.bounds.config().tick_us,
    );
    cause.set(&mut held.cell, true);
    let (first, ..) = held.tick(true);
    while held.cell.now_us < first + fence_us {
        let (at, nominated, outcomes) = held.tick(true);
        assert!(
            nominated && !outcomes.iter().any(overdue_end(owner)),
            "{at}"
        );
    }
    let (_, nominated, outcomes) = held.tick(false);
    assert!(!nominated && !outcomes.iter().any(overdue_end(owner)));
    let (again, nominated, _) = held.tick(true);
    assert!(nominated);
    let alarm = loop {
        let (at, _, outcomes) = held.tick(true);
        if outcomes.iter().any(overdue_end(owner)) {
            break at;
        }
        assert!(at < again + fence_us, "silent at {at} from {again}");
    };
    assert!(alarm >= again + fence_us && alarm < again + fence_us + tick_us);
    held.cell.clean();
}

#[test]
fn the_fence_of_an_ended_entry_counts_from_its_own_start_behind_a_long_held_end() {
    let mut held = Held::new(Owner::Lost);
    let (owner, cause) = (held.owner, Cause::FullRecord);
    let fence_us = held.cell.bounds.fence_us();
    (held.cell.fixture.world.faults.detach).extend(vec![DetachFault::Lingers; 64]);
    cause.set(&mut held.cell, true);
    let (first, ..) = held.tick(true);
    while held.cell.now_us < first + fence_us {
        held.tick(true);
    }
    cause.set(&mut held.cell, false);
    let mut sent = None;
    let alarm = loop {
        let (at, _, outcomes) = held.tick(true);
        if outcomes.iter().any(requested(owner)) {
            sent.get_or_insert(at);
        }
        if outcomes.iter().any(alarmed(owner, Reason::Fence)) {
            break at;
        }
        assert!(at < first + 4 * fence_us, "no alarm by {at}");
    };
    let sent = sent.expect("the detach");
    assert!(
        alarm >= sent + fence_us,
        "the alarm at {alarm}, sent at {sent}"
    );
    held.cell.clean();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Restated {
    Never,
    AheadOfTheEnd,
    BehindTheEnd,
}

type Fenced = (bool, bool, bool, bool, bool, bool);

/// The owner's entry binds none, and the listing shows the standby's instance and one more, which the row of a
/// host with an older ended entry that binds none accounts for. While a fresh report of that host states
/// another instance, the row accounts for no listed instance: the plan holds the end in `Plan::mismatched`,
/// the end and the mark write nothing, and each alarms `RowMismatch`. A fence that judges the listing over
/// every row ends the owner's entry on its own row's instance and marks it while the listed attachment stands.
#[test]
fn the_fence_counts_no_listed_instance_by_a_row_that_its_host_s_report_contradicts() {
    use super::first_binding::run_stray;
    use super::reclaim::rebind;
    use crate::failover::records::ERA;
    let fence = |restated: Restated| -> Fenced {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let older = free_host(&cell, &[]);
        let stray = run_stray(&mut cell);
        rebind(&cell, owner, None);
        plant_volume(&cell, 1, |held| {
            held.push(EventKind::Attach, older, ERA).unwrap();
        });
        let active = cell.shard(1).active;
        cell.fixture.world.detach(active, instance(owner.get()));
        cell.fixture.world.attach(active, instance(older.get()));
        if restated == Restated::AheadOfTheEnd {
            cell.fixture.stated.insert(older.get(), stray);
        }
        let end = Step::End {
            shard: Shard::new(1).unwrap(),
            host: owner,
            fenced: true,
        };
        let release = |outcome: &Outcome| {
            let step = matches!(outcome.step, Step::ReleaseAttach { host, .. } if host == owner);
            step && outcome.verdict == Verdict::Alarm(Reason::RowMismatch)
        };
        let ended = |cell: &Cell| {
            let held = cell.volume(1);
            let latest = held.latest_entry(owner);
            latest.is_some_and(|(_, entry)| entry.kind == EventKind::Ended)
        };
        let owner_alone = |cell: &mut Cell| {
            let entry = nomination(cell, FRESH_US);
            let mut survey = cell.survey_of(|number| match number == standby.get() {
                true => vec![entry],
                false => Vec::new(),
            });
            let other = |step: &Step| matches!(step, Step::End { host, .. } if *host == older);
            survey.edit().plan.steps.retain(|step| !other(step));
            let outcomes = cell.actuate(&survey);
            cell.after_actuate();
            (survey, outcomes)
        };
        let (mut seen, mut vetoes, mut surveys) = (Vec::new(), 0, 0);
        for _ in 0..100 {
            let at = cell.now_us;
            let live = !ended(&cell);
            let (survey, outcomes) = match restated == Restated::BehindTheEnd && live {
                true => owner_alone(&mut cell),
                false => nominated_tick(&mut cell, standby, FRESH_US),
            };
            surveys += usize::from(live);
            vetoes += usize::from(survey.plan().mismatched.contains(&end));
            if outcomes.iter().any(release) {
                let seq = cell.volume(1).latest_entry(owner).unwrap().0;
                let kept = (Shard::new(1).unwrap(), active, seq);
                assert!(!cell.zone.clean.contains_key(&kept), "{restated:?}");
                let own = |step: &Step| matches!(step, Step::ReleaseAttach { host, .. } if *host == owner);
                let tried = cell.zone.tried.iter().any(|(step, ..)| own(step));
                assert!(!tried, "{restated:?}: the refused mark kept its write");
            }
            seen.push((at, outcomes));
            if restated == Restated::BehindTheEnd && ended(&cell) {
                cell.fixture.stated.insert(older.get(), stray);
            }
            if marked(&cell.volume(1), owner) {
                break;
            }
        }
        let listed = cell.listed(1);
        let stands = listed.contains(&instance(older.get()).as_str().to_owned());
        assert_eq!(stands, restated != Restated::Never);
        (
            ended(&cell),
            marked(&cell.volume(1), owner),
            first_at(&seen, end_alarmed(owner, Reason::RowMismatch)).is_some(),
            first_at(&seen, release).is_some(),
            vetoes == surveys,
            first_at(&seen, end_alarmed(owner, Reason::Fence)).is_some(),
        )
    };
    let read = [
        Restated::Never,
        Restated::AheadOfTheEnd,
        Restated::BehindTheEnd,
    ]
    .map(fence);
    let held: [Fenced; 3] = [
        (true, true, false, false, false, false),
        (false, false, true, false, true, true),
        (true, false, false, true, false, false),
    ];
    assert_eq!(read, held);
}

/// BIND-LISTED at the fenced End's write. The owner's entry binds no instance and the listing shows the owner's
/// directory instance, so the survey plans the End. Behind the survey a third host's gone entry binds that
/// instance. The End step reads the moved record, alarms `Binding` and writes nothing, no detach request goes
/// to the listed instance, and the next survey reports the End with the same alarm.
#[test]
fn an_end_whose_record_takes_a_gone_entry_of_its_instance_behind_its_survey_alarms_binding() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let third = bystander(&cell);
    plant_volume(&cell, 1, |held| {
        let seq = held.live(owner).unwrap();
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        entry.unwrap().instance = None;
    });
    assert!(
        listed(&cell, owner),
        "the listing shows the owner's instance"
    );
    let entry = nomination(&cell, FRESH_US);
    let survey = cell.survey_of(|number| match number == standby.get() {
        true => vec![entry],
        false => Vec::new(),
    });
    assert!(plans_end(&survey, owner), "the survey plans the End");
    plant_volume(&cell, 1, |held| {
        plant_gone(held, third, instance(owner.get()))
    });
    let before = cell.volume(1);
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    let alarm = end_alarmed(owner, Reason::Binding);
    assert!(outcomes.iter().any(&alarm), "{outcomes:?}");
    assert_eq!(cell.volume(1), before, "the End wrote nothing");
    assert_eq!(detach_calls(&cell, owner), 0);
    let (next, reported) = nominated_tick(&mut cell, standby, FRESH_US);
    assert!(!plans_end(&next, owner), "the next survey plans no End");
    assert!(reported.iter().any(&alarm), "{reported:?}");
    assert_eq!(cell.volume(1), before);
    assert_eq!(detach_calls(&cell, owner), 0);
    cell.clean();
}

fn standby_recorded_over(
    build: impl Fn(&mut VolumeRecord, Host, Host),
) -> (Cell, Host, Host, VolumeRecord) {
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.run_until(40, |cell| super::first_binding::slot(cell, 1).is_some());
    let owner = cell.shard(1).owner;
    let candidate = super::first_binding::slot(&cell, 1).unwrap().host;
    assert_eq!(cell.volume(1).live(candidate), None);
    let bounds = *cell.bounds.bounds();
    plant_volume(&cell, 1, |held| {
        held.pairs.clear();
        build(held, owner, candidate);
        let pair = super::actuate::attach_pair(held, owner.get());
        *held = held.enroll(owner, pair, &bounds).unwrap().unwrap();
    });
    let planted = cell.volume(1);
    cell.run_until(200, enrolled);
    assert_eq!(cell.shard(1).standby, Some(candidate));
    (cell, owner, candidate, planted)
}

fn standby_on_a_full_record(fill: impl Fn(&mut VolumeRecord, Host)) -> (Cell, Host, Host, u32) {
    use crate::failover::records::{ERA, MAX_EVENTS};
    let build = |held: &mut VolumeRecord, owner: Host, candidate: Host| {
        let own = instance(owner.get());
        (held.events[0].kind, held.events[0].instance) = (EventKind::Gone, Some(own));
        while held.events.len() < MAX_EVENTS - 1 {
            fill(held, candidate);
        }
        held.push(EventKind::Attach, owner, ERA).unwrap();
        held.events.last_mut().unwrap().instance = Some(own);
    };
    let (mut cell, owner, candidate, full) = standby_recorded_over(build);
    assert_eq!(full.events.len(), MAX_EVENTS);
    cell.lose(owner.get());
    (cell, owner, candidate, full.events[0].seq)
}

#[test]
fn a_returning_standby_s_record_keeps_the_row_of_the_owner_s_mark_and_the_standby_takes_over() {
    use crate::failover::records::{ERA, MAX_EVENTS};
    for (ahead, behind) in [(0, 14), (15, 0)] {
        let build = |held: &mut VolumeRecord, owner: Host, candidate: Host| {
            let theirs = instance(candidate.get());
            held.events.clear();
            (0..ahead).for_each(|_| plant_gone(held, candidate, theirs));
            held.push(EventKind::Attach, owner, ERA).unwrap();
            held.events.last_mut().unwrap().instance = Some(instance(owner.get()));
            (0..behind).for_each(|_| plant_gone(held, candidate, theirs));
        };
        let (mut cell, owner, standby, planted) = standby_recorded_over(build);
        assert_eq!(planted.events.len(), ahead + behind + 1);
        let recorded = cell.volume(1).events.len();
        assert_eq!(recorded, MAX_EVENTS - 1, "{ahead} ahead");
        cell.lose(owner.get());
        let seen = run(&mut cell, Some(standby), TICKS, |cell| {
            marked(&cell.volume(1), owner)
        });
        let mut outcomes = seen.iter().flat_map(|(_, outcomes)| outcomes);
        let capped = outcomes.any(end_alarmed(owner, Reason::EntryCap));
        assert!(!capped, "{ahead} ahead: {seen:?}");
        assert!(marked(&cell.volume(1), owner), "{ahead} ahead");
        assert_eq!(take_over(&cell, 1), standby, "{ahead} ahead");
        cell.clean();
    }
}

#[test]
fn a_protected_shard_whose_owner_cannot_be_fenced_reads_attach_closed_while_the_owner_lives() {
    use crate::failover::records::{ERA, MAX_EVENTS};
    use crate::failover::report::alarm_tests::fired_on_parts;
    use crate::failover::standbys::Closed;
    let bystander = Host::new(40).unwrap();
    let stray = instance(bystander.get());
    let build = |held: &mut VolumeRecord, owner: Host, _: Host| {
        held.events.clear();
        plant_gone(held, bystander, stray);
        while held.events.len() < MAX_EVENTS - 2 {
            held.push(EventKind::Attach, Host::new(41).unwrap(), ERA)
                .unwrap();
            held.events.last_mut().unwrap().kind = EventKind::Gone;
        }
        held.push(EventKind::Attach, owner, ERA).unwrap();
        held.events.last_mut().unwrap().instance = Some(instance(owner.get()));
    };
    let (mut cell, owner, standby, planted) = standby_recorded_over(build);
    let witness = planted.events[0].seq;
    assert_eq!(cell.volume(1).events.len(), MAX_EVENTS);
    let row_of = |survey: &Survey| {
        let row = survey.plan().shards[0];
        (row.state, row.blocker, row.closed)
    };
    let clean = (ShardState::Protected, None, None);
    let capped = (
        ShardState::Protected,
        Some(Blocker::AttachClosed),
        Some(Closed::EntryCap),
    );
    assert_eq!(row_of(&cell.survey()), clean, "the record has the room");
    let active = cell.shard(1).active;
    cell.fixture.world.attach(active, stray);
    (cell.fixture.world.faults.detach).extend(vec![DetachFault::Lingers; 2]);
    let (mut parts, mut rows) = (Vec::new(), Vec::new());
    while rows.len() < TICKS && rows.last() != Some(&clean) {
        let tick = super::slot_host::part_tick(&mut cell);
        assert!(!plans_end(&tick.survey, owner), "no nomination stands");
        rows.push(row_of(&tick.survey));
        cell.actuate(&tick.survey);
        cell.after_actuate();
        parts.push(tick.part);
    }
    let named = rows.iter().filter(|row| **row == capped).count();
    assert!(named >= 2 && named + 1 == rows.len(), "{rows:?}");
    assert!(fired_on_parts("attach-closed", &parts) >= 1);
    assert!(!listed(&cell, bystander), "the loop detached the instance");
    assert!(cell.volume(1).live(owner).is_some());
    assert_eq!(detach_calls(&cell, owner), 0);

    cell.lose(owner.get());
    let seen = run(&mut cell, Some(standby), TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    let mut outcomes = seen.iter().flat_map(|(_, outcomes)| outcomes);
    assert!(
        !outcomes.any(end_alarmed(owner, Reason::EntryCap)),
        "{seen:?}"
    );
    assert!(marked(&cell.volume(1), owner), "no mark in {TICKS} ticks");
    assert_eq!(cell.volume(1).event(witness), None, "the mark removes it");
    assert_eq!(take_over(&cell, 1), standby);
    cell.clean();
}

fn full_record_over_a_bystander_s_gone_entry() -> (Cell, Host, Host) {
    use crate::failover::records::{ERA, MAX_EVENTS};
    let bystander = Host::new(40).unwrap();
    let build = |held: &mut VolumeRecord, owner: Host, _: Host| {
        held.events.clear();
        plant_gone(held, bystander, instance(bystander.get()));
        while held.events.len() < MAX_EVENTS - 2 {
            held.push(EventKind::Attach, Host::new(41).unwrap(), ERA)
                .unwrap();
            held.events.last_mut().unwrap().kind = EventKind::Gone;
        }
        held.push(EventKind::Attach, owner, ERA).unwrap();
        held.events.last_mut().unwrap().instance = Some(instance(owner.get()));
    };
    let (cell, owner, _, _) = standby_recorded_over(build);
    assert_eq!(cell.volume(1).events.len(), MAX_EVENTS);
    (cell, owner, bystander)
}

/// The owner's device holds no row for its mark, and four of six hosts are lost, so its standby gathers no quorum.
/// The row names the quorum, which pages, and shows the entry cap beside it, for a lost owner and for a silent one.
#[test]
fn a_shard_whose_standby_gathers_no_quorum_names_it_ahead_of_the_entry_cap_beside_a_lost_or_silent_owner()
 {
    use crate::failover::standbys::Closed;
    for lost in [true, false] {
        let (mut cell, owner, bystander) = full_record_over_a_bystander_s_gone_entry();
        let record = cell.shard(1);
        let roles = [Some(owner), record.standby];
        for number in 1..=cell.fixture.hosts {
            if !roles.contains(&Host::new(number)) {
                cell.lose(number);
            }
        }
        cell.fixture
            .world
            .attach(record.active, instance(bystander.get()));
        (cell.fixture.world.faults.detach).extend(vec![DetachFault::Lingers; TICKS]);
        match lost {
            true => cell.lose(owner.get()),
            false => cell.silent.push(owner.get()),
        }
        let wanted = (
            ShardState::Protected,
            Some(Blocker::QuorumUnreachable),
            Some(Closed::EntryCap),
        );
        let mut rows = Vec::new();
        while rows.last() != Some(&wanted) && rows.len() < TICKS {
            let tick = super::slot_host::publishing_tick(&mut cell, None);
            let row = tick.survey.plan().shards[0];
            rows.push((row.state, row.blocker, row.closed));
            cell.actuate(&tick.survey);
            cell.after_actuate();
        }
        assert_eq!(rows.last(), Some(&wanted), "{lost}: {rows:?}");
    }
}

#[test]
fn a_handoff_is_refused_no_standby_while_the_owner_s_fence_has_no_row_for_its_mark() {
    use super::observe::S;
    use crate::failover::reconcile::StandbyGate;
    use crate::failover::report::ExitOperation;
    use crate::failover::rollout::{Bounds, Command, Decision, Reason as Refusal};
    use crate::failover::standbys::Closed;
    let (mut cell, _, bystander) = full_record_over_a_bystander_s_gone_entry();
    let bounds = Bounds::new(1, 1, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let deadline = std::num::NonZeroU32::new(20_000_000).unwrap();
    let opened = (cell.zone).open_served(&StandbyGate::qualified(), bounds, deadline, 100);
    assert_eq!(opened, Ok(()));
    let rebuilt = (cell.zone).rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    let record = cell.shard(1);
    let handoff = Command::Handoff {
        id: ExitOperation::new([7; 16]).unwrap(),
        shard: record.shard,
        generation: record.generation,
        attempts: record.attempts,
    };
    assert_eq!(cell.zone.command(handoff), Ok(()));
    let decided = |cell: &mut Cell| {
        let survey = super::deploy::surveyed_as(cell, |_| {});
        let row = survey.plan().shards[0];
        let answers = cell.zone.gate_answers(&survey, cell.now_us);
        let answers = answers.expect("an open phase");
        let decisions = answers.map(|(outcome, ..)| outcome.decisions);
        ((row.state, row.blocker, row.closed), decisions)
    };
    let (row, [every, watched]) = decided(&mut cell);
    assert_eq!(row, (ShardState::Protected, None, None));
    assert!(matches!(every[..], [Decision::Admitted(_)]), "{every:?}");
    assert_eq!(watched, every);
    cell.fixture
        .world
        .attach(record.active, instance(bystander.get()));
    let (row, [every, watched]) = decided(&mut cell);
    let capped = (
        ShardState::Protected,
        Some(Blocker::AttachClosed),
        Some(Closed::EntryCap),
    );
    assert_eq!(row, capped);
    assert_eq!(every, [Decision::Refused(Refusal::NoStandby)]);
    assert_eq!(watched, every);
    cell.clean();
}

#[test]
fn a_handoff_is_refused_control_plane_on_a_survey_with_no_listing_of_the_owner_s_volume() {
    use super::observe::S;
    use crate::failover::reconcile::StandbyGate;
    use crate::failover::report::ExitOperation;
    use crate::failover::rollout::{Bounds, Command, Decision, Reason as Refusal};
    let shapes = [
        "a row that is no instance ID",
        "no row of the volume",
        "a failed listing",
    ];
    let mut seen = Vec::new();
    for (at, shape) in shapes.into_iter().enumerate() {
        let (mut cell, _, _) = full_record_over_a_bystander_s_gone_entry();
        let bounds = Bounds::new(1, 1, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
        let deadline = std::num::NonZeroU32::new(20_000_000).unwrap();
        let opened = (cell.zone).open_served(&StandbyGate::qualified(), bounds, deadline, 100);
        assert_eq!(opened, Ok(()), "{shape}");
        let rebuilt = (cell.zone).rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
        assert_eq!(rebuilt, Some(Ok(())), "{shape}");
        let record = cell.shard(1);
        let handoff = Command::Handoff {
            id: ExitOperation::new([7; 16]).unwrap(),
            shard: record.shard,
            generation: record.generation,
            attempts: record.attempts,
        };
        assert_eq!(cell.zone.command(handoff), Ok(()), "{shape}");
        let decided = |cell: &mut Cell| {
            let survey = super::deploy::surveyed_as(cell, |_| {});
            let row = survey.plan().shards[0];
            let answers = cell.zone.gate_answers(&survey, cell.now_us);
            let answers = answers.expect("an open phase");
            let decisions = answers.map(|(outcome, ..)| outcome.decisions);
            (row.closed, decisions)
        };
        let (closed, [every, watched]) = decided(&mut cell);
        assert_eq!(closed, None, "{shape}: the listing reads");
        assert!(
            matches!(every[..], [Decision::Admitted(_)]),
            "{shape}: {every:?}"
        );
        assert_eq!(watched, every, "{shape}");
        match at {
            0 => attachments(&mut cell).push("a row with no instance ID".to_owned()),
            1 => {
                let rows = cell.fixture.world.omitting(record.active);
                cell.fixture.world.faults.surveys.push_back(rows);
            }
            _ => cell.fixture.world.faults.volumes = true,
        }
        let (closed, [every, watched]) = decided(&mut cell);
        assert_eq!(watched, every, "{shape}");
        seen.push((shape, closed, every));
        cell.clean();
    }
    let refused = vec![Decision::Refused(Refusal::ControlPlane)];
    let expected: Vec<_> = shapes
        .into_iter()
        .map(|shape| (shape, None, refused.clone()))
        .collect();
    assert_eq!(seen, expected);
}

#[test]
fn a_fence_with_no_row_for_its_mark_reads_attach_closed_ahead_of_the_owner_s_device_hold() {
    use crate::failover::report::alarm_tests::fired_on_parts;
    use crate::failover::standbys::Closed;
    let (mut cell, owner, bystander) = full_record_over_a_bystander_s_gone_entry();
    let record = cell.shard(1);
    let (name, generation) = (record.active, record.generation.get());
    let hold = VolumeEntry {
        phase: Some(OwnerPhase::Held),
        ..super::observe::entry(name.as_str(), 1, generation, record.attempts)
    };
    let read = |cell: &mut Cell| {
        let tick = super::slot_host::publishing_tick(cell, Some((owner, &[hold])));
        let row = tick.survey.plan().shards[0];
        ((row.state, row.blocker, row.closed), tick.part)
    };
    let (row, roomy) = read(&mut cell);
    let held = (
        ShardState::Protected,
        Some(Blocker::DeviceFailureHold),
        None,
    );
    assert_eq!(row, held, "the record has the room");
    let fired = |part| fired_on_parts("attach-closed", std::slice::from_ref(part));
    assert_eq!(fired(&roomy), 0);
    cell.fixture
        .world
        .attach(record.active, instance(bystander.get()));
    let (row, short) = read(&mut cell);
    let capped = (
        ShardState::Protected,
        Some(Blocker::AttachClosed),
        Some(Closed::EntryCap),
    );
    assert_eq!(row, capped);
    let counted = |blocker: Blocker| short.blockers[blocker.position()];
    let counts = (
        counted(Blocker::AttachClosed),
        counted(Blocker::DeviceFailureHold),
    );
    assert_eq!(counts, (1, 0));
    assert!(fired(&short) >= 1);
    cell.clean();
}

#[test]
fn a_standby_recorded_on_a_full_record_leaves_the_fence_its_room_and_takes_over() {
    let gone = |held: &mut VolumeRecord, candidate: Host| {
        plant_gone(held, candidate, instance(candidate.get()));
    };
    let (mut cell, owner, standby, first) = standby_on_a_full_record(gone);
    let recorded = cell.volume(1);
    let kept = recorded.event(first).map(|entry| entry.kind);
    assert_eq!(kept, Some(EventKind::Gone), "the owner's gone entry stays");
    let seen = run(&mut cell, Some(standby), TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    let mut outcomes = seen.iter().flat_map(|(_, outcomes)| outcomes);
    let capped = outcomes.any(alarmed(owner, Reason::EntryCap));
    assert!(!capped, "the owner's End is capped: {seen:?}");
    assert!(marked(&cell.volume(1), owner), "no mark in {TICKS} ticks");
    assert_eq!(cell.volume(1).event(first), None, "the mark sheds it");
    assert_eq!(take_over(&cell, 1), standby);
    cell.clean();
}

#[test]
fn a_standby_whose_record_takes_the_one_gone_entry_leaves_the_owner_s_end_at_the_entry_cap() {
    let unbound = |held: &mut VolumeRecord, _| {
        let filler = Host::new(40).unwrap();
        let era = crate::failover::records::ERA;
        held.push(EventKind::Attach, filler, era).unwrap();
        held.events.last_mut().unwrap().kind = EventKind::Gone;
    };
    let (mut cell, owner, standby, first) = standby_on_a_full_record(unbound);
    assert_eq!(cell.volume(1).event(first), None, "the record sheds it");
    let seen = run(&mut cell, Some(standby), 60, |cell| {
        marked(&cell.volume(1), owner)
    });
    let mut outcomes = seen.iter().flat_map(|(_, outcomes)| outcomes);
    assert!(
        outcomes.any(end_alarmed(owner, Reason::EntryCap)),
        "{seen:?}"
    );
    assert!(cell.volume(1).live(owner).is_some());
    assert_eq!(detach_calls(&cell, owner), 0);
    cell.clean();
}

/// BIND-STATED at the takeover fence's proof of the standby, through the plan. The standby's entry binds no
/// instance, an ended entry of a third host binds the instance that the standby's row names, and the listing
/// shows it beside the lost owner's. With no statement the row proves the standby attached and the loop ends the
/// owner's entry. Where the standby's report states another instance, which no listing shows, the plan holds
/// the owner's `End` in `Plan::mismatched`, each round reads `Alarm(RowMismatch)` on it and the owner's entry
/// stays live over forty rounds. A plan that asks the row alone ends the owner's entry under that report.
#[test]
fn a_standby_row_that_its_own_report_contradicts_holds_the_owner_s_end_under_row_mismatch() {
    use crate::failover::records::ERA;
    let scene = |contradicted: bool| {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        plant_volume(&cell, 1, |held| {
            let seq = held.live(standby).unwrap();
            let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
            entry.unwrap().instance = None;
        });
        if contradicted {
            (cell.fixture.stated).insert(standby.get(), instance(99));
        }
        cell.lose(owner.get());
        (cell, owner, standby)
    };
    let (mut cell, owner, standby) = scene(false);
    run(&mut cell, Some(standby), 40, |cell| {
        cell.volume(1).live(owner).is_none()
    });
    assert!(cell.volume(1).live(owner).is_none(), "the row alone");

    let (mut cell, owner, standby) = scene(true);
    let end = Step::End {
        shard: super::actuate::shard(1),
        host: owner,
        fenced: true,
    };
    let mut named = 0;
    for _ in 0..40 {
        let (survey, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        assert!(!survey.plan().steps.contains(&end));
        let line = |outcome: &Outcome| {
            outcome.step == end && outcome.verdict == Verdict::Alarm(Reason::RowMismatch)
        };
        let held = survey.plan().mismatched.contains(&end);
        assert_eq!(outcomes.iter().any(line), held);
        named += usize::from(held);
    }
    assert!(named >= 30, "{named} rounds name the held End");
    assert!(cell.volume(1).live(owner).is_some());
    assert_eq!(detach_calls(&cell, owner), 0);
}

fn first_format_hold(cell: &Cell) -> VolumeEntry {
    use crate::failover::report::{Ended, Metadata};
    let record = cell.shard(1);
    VolumeEntry {
        role: Some(RecordedRole::Owner),
        metadata: Some(Metadata::Unformatted),
        phase: Some(OwnerPhase::Recovering),
        ended: Some(Ended::Held),
        ..VolumeEntry::unobserved(record.active, record.shard)
    }
}

fn reporting_tick(cell: &mut Cell, reports: &[(Host, VolumeEntry)]) -> (Survey, Vec<Outcome>) {
    let survey = cell.survey_of(|number| {
        let of = |(host, _): &&(Host, VolumeEntry)| host.get() == number;
        reports.iter().filter(of).map(|(_, entry)| *entry).collect()
    });
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    (survey, outcomes)
}

const HOLD_TICKS: usize = 120;

fn unnamed_cell() -> (Cell, Host) {
    let mut cell = Cell::with(6, 1, true, super::config::bounds());
    cell.fixture.waiting = true;
    let owner = cell.shard(1).owner;
    (cell, owner)
}

fn held_back_cell() -> (Cell, Host) {
    let held = (ShardState::NoCandidate, Some(Blocker::DeviceFailureHold));
    let (mut cell, owner) = unnamed_cell();
    let hold = first_format_hold(&cell);
    let mut seen = false;
    for tick in 0..HOLD_TICKS {
        let reports = match tick < 4 {
            true => vec![(owner, hold)],
            false => Vec::new(),
        };
        let (survey, outcomes) = reporting_tick(&mut cell, &reports);
        let row = state_of(survey.plan(), 1);
        seen |= row == held;
        if seen {
            assert_eq!(row, held, "tick {tick}");
            let reserves = |outcome: &Outcome| matches!(outcome.step, Step::Reserve { .. });
            assert!(!outcomes.iter().any(reserves), "tick {tick}: {outcomes:?}");
        }
    }
    assert!(seen, "no row names the hold");
    assert_eq!(cell.shard(1).standby, None);
    assert_eq!(cell.shard(1).owner, owner);
    assert_eq!(detach_calls(&cell, owner), 0);
    (cell, owner)
}

#[test]
fn a_shard_whose_owner_holds_its_first_format_gets_no_standby_until_the_volume_opens_or_the_record_names_another()
 {
    use crate::failover::records::VolumeId;
    use crate::failover::report::Metadata;
    use crate::storage::store::{Outcome as Written, Store, Tracked, Write};
    let (mut cell, _) = unnamed_cell();
    cell.run_until(80, enrolled);
    assert!(enrolled(&cell), "the control names a standby");

    let (mut cell, owner) = held_back_cell();
    let open = VolumeEntry {
        metadata: Some(Metadata::Open),
        phase: Some(OwnerPhase::Serving),
        ended: None,
        ..first_format_hold(&cell)
    };
    reporting_tick(&mut cell, &[(owner, open)]);
    cell.run_until(80, enrolled);
    assert!(enrolled(&cell), "the volume opened");
    assert_eq!(cell.shard(1).owner, owner);

    let (mut cell, owner) = held_back_cell();
    let next = VolumeId::new("vol-0f").unwrap();
    let mut copy = cell.volume(1);
    copy.volume = next;
    let key = Key::Volume(next);
    let mut store = cell.store().clone();
    let written = store.write(&key, &Write::Create(copy.encoded(&key).unwrap()));
    assert!(matches!(written, Written::Committed(_)), "{written:?}");
    cell.fixture.world.volume(next, super::observe::in_use());
    cell.fixture.world.attach(next, instance(owner.get()));
    super::actuate::plant_shard(&cell, 1, |record| record.active = next);
    let named = |cell: &Cell| {
        let held: VolumeRecord = super::actuate::stored(cell.store(), key);
        let standby = cell.shard(1).standby;
        standby.is_some_and(|standby| held.enrolled(standby).is_some())
    };
    let outcomes = cell.run_until(80, named);
    assert!(named(&cell), "the record names another volume");
    assert!(!outcomes.iter().any(owner_step(owner)), "{outcomes:?}");
    assert_eq!(cell.shard(1).owner, owner);
    let held: VolumeRecord = super::actuate::stored(cell.store(), key);
    assert!(held.live(owner).is_some(), "the owner keeps its attach");
    assert_eq!(detach_calls(&cell, owner), 0);
}

#[test]
fn a_nominated_standby_ends_no_attach_of_an_owner_that_holds_its_first_format() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    run(&mut cell, Some(standby), 40, |cell| {
        cell.volume(1).live(owner).is_none()
    });
    assert!(cell.volume(1).live(owner).is_none(), "the control");

    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let hold = first_format_hold(&cell);
    let held = (ShardState::Protected, Some(Blocker::DeviceFailureHold));
    for tick in 0..HOLD_TICKS {
        let mut reports = vec![(standby, nomination(&cell, FRESH_US))];
        if tick < 2 {
            reports.push((owner, hold));
        }
        let (survey, outcomes) = reporting_tick(&mut cell, &reports);
        assert!(
            !outcomes.iter().any(owner_step(owner)),
            "tick {tick}: {outcomes:?}"
        );
        assert_eq!(state_of(survey.plan(), 1), held, "tick {tick}");
    }
    assert!(cell.volume(1).live(owner).is_some());
    assert_eq!(detach_calls(&cell, owner), 0);

    cell.lose(owner.get());
    run(&mut cell, Some(standby), TICKS, |cell| {
        marked(&cell.volume(1), owner)
    });
    assert!(marked(&cell.volume(1), owner), "a lost owner is fenced");
}
