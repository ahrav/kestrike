//! An owner's end needs a standby's refusal with an age. A further host's end behind the owner's mark needs the
//! refusal alone.

use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{EventKind, Host, ShardRecord};
use crate::failover::report::{RecoveryCheck, VolumeEntry};
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::plan::Step;
use crate::failover::zone_loop::sources::Elapsed;
use crate::failover::zone_loop::status::ShardState;
use crate::net::ownership::ActivatedEpoch;
use crate::storage::store::sim::Arm;
use crate::storage::store::{Key, Outcome as Written, Refusal};

use super::actuate::{Cell, census_of, plant_volume, shard};
use super::directory::instance;
use super::observe::{S, volume};
use super::takeover_fence::{
    FRESH_US, TICKS, advanced_end, alarmed, detach_calls, fenced_cell, fenced_under, free_host,
    marked, nominated_tick, nomination, owner_step, plans_end, verdict_of,
};
use super::takeover_set::{attach, marked_owner};
use super::world::{AttachFault, Event, Log};

const TICK: u64 = 10 * S;
const WINDOW: u64 = S;

fn cell() -> (Cell, Host, Host) {
    let (cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let bounds = &cell.bounds;
    assert_eq!(bounds.config().tick_us, TICK);
    assert_eq!(bounds.silent_us(), 60 * S);
    (cell, owner, standby)
}

#[test]
fn a_refusal_sealed_with_no_age_sends_no_end_of_a_live_owner_on_any_tick() {
    let (mut cell, owner, standby) = cell();
    let seq = cell.volume(1).live(owner).unwrap();
    for tick in 0..8 {
        let (survey, outcomes) = nominated_tick(&mut cell, standby, None);
        assert_eq!(verdict_of(&survey, owner), HostEvidence::Live, "{tick}");
        assert_eq!(verdict_of(&survey, standby), HostEvidence::Live, "{tick}");
        assert!(!plans_end(&survey, owner), "tick {tick}: an End");
        assert!(!outcomes.iter().any(owner_step(owner)), "tick {tick}");
    }
    assert_eq!(cell.volume(1).live(owner), Some(seq));
    cell.clean();
}

#[test]
fn an_end_held_back_on_its_nomination_s_tick_stays_back_once_the_nomination_ends() {
    let (mut cell, owner, standby) = cell();
    let seq = cell.volume(1).live(owner).unwrap();
    cell.ends = false;
    let (survey, _) = nominated_tick(&mut cell, standby, Some(WINDOW));
    assert!(plans_end(&survey, owner), "the nomination's own tick");
    cell.ends = true;
    for tick in 1..8 {
        let (survey, outcomes) = nominated_tick(&mut cell, standby, None);
        assert!(!plans_end(&survey, owner), "tick {tick}");
        assert!(!outcomes.iter().any(owner_step(owner)), "tick {tick}");
    }
    assert_eq!(cell.volume(1).live(owner), Some(seq));
    cell.clean();
}

#[test]
fn an_owner_that_stays_silent_is_ended_on_the_nomination_s_tick_and_behind_a_late_report() {
    for windows in [1, 3, 5, 7, 9, 11, 13] {
        let age_us = Some(windows * WINDOW);
        for late in 0..=3 {
            let (mut cell, owner, standby) = cell();
            cell.lose(owner.get());
            let row = format!("sealed at {age_us:?}, {late} ticks late");
            cell.ends = late == 0;
            let (survey, mut outcomes) = nominated_tick(&mut cell, standby, age_us);
            assert!(plans_end(&survey, owner), "{row}: the first tick");
            cell.silent.push(standby.get());
            for tick in 1..=late {
                assert!(!outcomes.iter().any(advanced_end(owner)), "{row}");
                cell.ends = tick == late;
                let (survey, next) = cell.tick();
                let read = verdict_of(&survey, standby);
                assert_eq!(read, HostEvidence::Live, "{row}: tick {tick}");
                assert!(plans_end(&survey, owner), "{row}: tick {tick}");
                outcomes = next;
            }
            assert!(outcomes.iter().any(advanced_end(owner)), "{row}");
            assert!(cell.volume(1).ended(owner), "{row}");
            assert_eq!(detach_calls(&cell, owner), 0, "{row}");
            cell.clean();
        }
    }
}

fn raise(cell: &Cell) {
    let mut client = super::actuate::owner(cell.store());
    let key = Key::Shard(cell.shard(1).shard);
    let read = client.read::<ShardRecord>(key).unwrap();
    client.bump(&read).unwrap();
    assert_eq!(cell.shard(1).attempts, read.value().attempts + 1);
}

#[test]
fn a_raise_between_the_plan_and_the_end_keeps_the_owner_and_no_later_tick_ends_him() {
    let (mut cell, owner, standby) = cell();
    let entry = nomination(&cell, FRESH_US);
    let nominate = |cell: &mut Cell| {
        cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        })
    };
    let survey = nominate(&mut cell);
    assert!(plans_end(&survey, owner), "the plan ahead of the raise");
    raise(&cell);
    let (raised, held) = (cell.shard(1), cell.volume(1));
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    let waits = |of: &Outcome| {
        let end = matches!(of.step, Step::End { host, .. } if host == owner);
        end && of.verdict == Verdict::Wait(Reason::Moved)
    };
    assert!(outcomes.iter().any(waits), "{outcomes:?}");
    for tick in 0..8 {
        let survey = nominate(&mut cell);
        assert!(!plans_end(&survey, owner), "tick {tick}");
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        assert!(!outcomes.iter().any(owner_step(owner)), "tick {tick}");
    }
    assert_eq!((cell.shard(1), cell.volume(1)), (raised, held));
    cell.clean();
}

fn fence_alarms(ages: impl Fn(usize) -> Option<u64>) -> (Vec<usize>, bool) {
    let mut config = super::config::config_of(8);
    config.silent_periods = 50;
    config.detach_settle_us = 131 * S;
    let bounds = config.validate().unwrap();
    assert!(bounds.fence_us() + TICK + WINDOW < bounds.silent_us());
    let (mut cell, owner) = fenced_under(bounds);
    let standby = cell.shard(1).standby.unwrap();
    cell.ends = false;
    let mut alarms = Vec::new();
    for tick in 0..50 {
        let (_, outcomes) = nominated_tick(&mut cell, standby, ages(tick));
        if outcomes.iter().any(alarmed(owner, Reason::Fence)) {
            alarms.push(tick);
        }
    }
    let live = cell.volume(1).live(owner).is_some();
    (alarms, live)
}

#[test]
fn a_nomination_that_ended_leaves_no_end_awaited_under_a_fence_bound_below_the_silent_window() {
    let (ended, live) = fence_alarms(|tick| (tick == 0).then_some(WINDOW));
    assert_eq!((ended, live), (Vec::new(), true), "one attempt, then none");
    let (standing, live) = fence_alarms(|_| Some(WINDOW));
    assert!(live, "the withheld End");
    assert_eq!(standing.first(), Some(&40), "a standing nomination");
}

fn ended_owner() -> (Cell, Host, Host) {
    let (mut cell, owner, standby) = cell();
    cell.drops = false;
    cell.lose(owner.get());
    nominated_tick(&mut cell, standby, Some(WINDOW));
    let held = cell.volume(1);
    assert!(held.ended(owner) && held.deposed(owner).is_none());
    (cell, owner, standby)
}

fn marked_at_the_third_host_s_end(
    (mut cell, owner, standby): (Cell, Host, Host),
    age_us: Option<u64>,
) -> bool {
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    let row = format!("a refusal of age {age_us:?}");
    let (mut marked, mut alarms) = (Vec::new(), 0);
    for _ in 0..120 {
        let (_, outcomes) = nominated_tick(&mut cell, standby, age_us);
        if outcomes.iter().any(advanced_end(third)) {
            marked.push(cell.volume(1).deposed(owner).is_some());
        }
        alarms += usize::from(outcomes.iter().any(alarmed(third, Reason::Fence)));
    }
    assert_eq!((marked.len(), alarms), (1, 0), "{row}");
    let held = cell.volume(1);
    assert!(held.fenced(third) && held.deposed(owner).is_some(), "{row}");
    cell.clean();
    marked[0]
}

const REFUSALS: [Option<u64>; 3] = [None, Some(5 * WINDOW), Some(61 * S)];

#[test]
fn a_third_host_behind_the_owner_s_mark_is_ended_and_marked_with_no_standing_nomination() {
    for age_us in REFUSALS {
        let marked = marked_at_the_third_host_s_end(marked_owner(), age_us);
        assert!(marked, "a refusal of age {age_us:?}");
    }
}

#[test]
fn a_third_host_is_ended_ahead_of_the_mark_of_an_ended_owner_with_no_standing_nomination() {
    for age_us in REFUSALS {
        let marked = marked_at_the_third_host_s_end(ended_owner(), age_us);
        assert!(!marked, "a refusal of age {age_us:?}");
    }
}

#[test]
fn a_third_host_keeps_its_attach_without_a_refusal_at_the_present_tenure_in_a_measured_report() {
    let other = |change: fn(&mut VolumeEntry)| {
        move |cell: &Cell| {
            let mut entry = nomination(cell, FRESH_US);
            change(&mut entry);
            vec![entry]
        }
    };
    type Entries<'a> = (&'a str, Box<dyn Fn(&Cell) -> Vec<VolumeEntry>>);
    let earlier = |entry: &mut VolumeEntry| {
        let (generation, epoch) = entry.tenure.unwrap();
        let epoch = ActivatedEpoch::new(epoch.get() - 2).unwrap();
        assert!(epoch.is_activated());
        entry.tenure = Some((generation, epoch));
    };
    let rows: [Entries<'_>; 4] = [
        ("no entry", Box::new(|_| Vec::new())),
        ("an earlier attempt", Box::new(other(earlier))),
        (
            "another check",
            Box::new(other(|entry| {
                entry.recovery.check = Some(RecoveryCheck::Preempt);
            })),
        ),
        (
            "a standby not named at its seal",
            Box::new(other(|entry| entry.named = Some(false))),
        ),
    ];
    for marked in [true, false] {
        let (mut cell, owner, standby) = match marked {
            true => marked_owner(),
            false => ended_owner(),
        };
        let third = free_host(&cell, &[]);
        attach(&mut cell, third);
        raise(&cell);
        for (row, entries) in &rows {
            let row = format!("the owner marked {marked}: {row}");
            for _ in 0..4 {
                let entries = entries(&cell);
                let survey = cell.survey_of(|number| match number == standby.get() {
                    true => entries.clone(),
                    false => Vec::new(),
                });
                assert!(!plans_end(&survey, third), "{row}");
                cell.actuate(&survey);
                cell.after_actuate();
            }
        }
        let row = format!("the owner marked {marked}");
        let nominate = |cell: &mut Cell| nominated_tick(cell, standby, None).0;
        cell.ends = false;
        let measured = nominate(&mut cell);
        assert!(plans_end(&measured, third), "{row}: a measured report");
        cell.silent.push(standby.get());
        let kept = cell.fixture.world.reports.remove(&standby).unwrap();
        let unread = nominate(&mut cell);
        assert_eq!(verdict_of(&unread, standby), HostEvidence::Live);
        assert!(!plans_end(&unread, third), "{row}: an unmeasured report");
        cell.fixture.world.reports.insert(standby, kept);
        let again = nominate(&mut cell);
        assert_eq!(verdict_of(&again, standby), HostEvidence::Live);
        assert!(!plans_end(&again, third), "{row}: the same report again");
        assert_eq!(cell.volume(1).deposed(owner).is_some(), marked, "{row}");
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Lands {
    AheadOfTheSurvey,
    AheadOfTheWriteBack,
    BehindTheWriteBack,
}

fn verdict_of_end(outcomes: &[Outcome], host: Host) -> Verdict {
    let ends = |of: &&Outcome| matches!(of.step, Step::End { host: of, .. } if of == host);
    outcomes.iter().find(ends).expect("an End").verdict
}

#[test]
fn an_owner_s_end_with_a_lost_reply_commits_ahead_of_the_next_write_back_or_not_at_all() {
    for lands in [
        Lands::AheadOfTheSurvey,
        Lands::AheadOfTheWriteBack,
        Lands::BehindTheWriteBack,
    ] {
        let (mut cell, owner, standby) = cell();
        let seq = cell.volume(1).live(owner).unwrap();
        cell.fault_next(Arm::Hold);
        let (_, outcomes) = nominated_tick(&mut cell, standby, Some(WINDOW));
        let lost = Verdict::Wait(Reason::Unknown);
        assert_eq!(verdict_of_end(&outcomes, owner), lost, "{lands:?}");
        assert_eq!(cell.volume(1).live(owner), Some(seq), "{lands:?}");
        let release = |cell: &Cell, wanted: Lands| {
            if lands == wanted {
                let landed = cell.store().release();
                let commits = matches!(landed[..], [Written::Committed(_)]);
                assert_eq!(commits, lands != Lands::BehindTheWriteBack, "{landed:?}");
            }
        };

        release(&cell, Lands::AheadOfTheSurvey);
        let entry = nomination(&cell, None);
        let survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        assert!(!plans_end(&survey, owner), "{lands:?}");
        release(&cell, Lands::AheadOfTheWriteBack);
        cell.actuate(&survey);
        cell.after_actuate();
        release(&cell, Lands::BehindTheWriteBack);

        if lands == Lands::BehindTheWriteBack {
            for tick in 0..8 {
                let (_, outcomes) = nominated_tick(&mut cell, standby, None);
                assert!(!outcomes.iter().any(owner_step(owner)), "tick {tick}");
            }
            assert_eq!(cell.volume(1).live(owner), Some(seq));
        } else {
            assert!(cell.volume(1).ended(owner), "{lands:?}");
            for _ in 0..TICKS {
                if marked(&cell.volume(1), owner) {
                    break;
                }
                nominated_tick(&mut cell, standby, None);
            }
            assert!(marked(&cell.volume(1), owner), "{lands:?}: no mark");
        }
        cell.clean();
    }
}

#[test]
fn a_drained_host_s_end_with_a_lost_reply_ends_no_entry_once_the_host_is_active_again() {
    let (mut cell, _, _) = cell();
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    cell.unenrolled.push(third.get());
    plant_volume(&cell, 1, |held| {
        held.pairs.retain(|pair| pair.host != third)
    });
    let seq = cell.volume(1).live(third).unwrap();
    cell.drain(third);
    cell.fault_next(Arm::Hold);
    let (_, outcomes) = cell.tick();
    let lost = Verdict::Wait(Reason::Unknown);
    assert_eq!(verdict_of_end(&outcomes, third), lost);
    cell.list(third, DirectoryState::Active);
    let (survey, _) = cell.tick();
    assert!(!plans_end(&survey, third));
    let refused = Written::NotCommitted(Refusal::Condition);
    assert_eq!(cell.store().release(), [refused]);
    assert_eq!(cell.volume(1).live(third), Some(seq));
    cell.clean();
}

struct ReadClock {
    log: Log,
    from: usize,
    now_us: u64,
    read_us: u64,
}

fn reads_in(events: &[Event]) -> u64 {
    let reads = events
        .iter()
        .filter(|event| matches!(event, Event::Read(_)));
    reads.count() as u64
}

impl Elapsed for ReadClock {
    fn elapsed_us(&mut self) -> Option<u64> {
        let reads = reads_in(&self.log.borrow()[self.from..]);
        Some(self.now_us + reads * self.read_us)
    }
}

/// With `ahead`, a peer ends the owner's entry behind the survey, so the loop's end writes the shard's record alone.
#[test]
fn an_owner_s_end_whose_own_reads_outlast_its_tick_or_its_nomination_writes_nothing() {
    let end = |age_us: u64, read_us: u64, ahead: bool| {
        let (mut cell, owner, standby) = cell();
        let entry = nomination(&cell, Some(age_us));
        let survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        if ahead {
            plant_volume(&cell, 1, |held| {
                let entry = held.events.iter_mut().rfind(|entry| entry.host == owner);
                let entry = entry.unwrap();
                (entry.kind, entry.instance) = (EventKind::Ended, Some(instance(owner.get())));
            });
        }
        let from = cell.fixture.world.events().len();
        let clock = ReadClock {
            log: cell.fixture.world.log.clone(),
            from,
            now_us: cell.now_us,
            read_us,
        };
        let (gate, world) = (StandbyGate::qualified(), &mut cell.fixture.world);
        let outcomes = cell.zone.actuate(&gate, &survey, clock, world).unwrap();
        let events = &cell.fixture.world.events()[from..];
        let written = |event: &Event| matches!(event, Event::Write(_));
        let write = events.iter().position(written);
        let first = write.map(|at| events[at]);
        let key = match ahead {
            true => Key::Shard(shard(1)),
            false => Key::Volume(volume(1)),
        };
        assert!(
            [None, Some(Event::Write(key))].contains(&first),
            "{first:?}"
        );
        let reads = write.map(|at| reads_in(&events[..at]));
        (verdict_of_end(&outcomes, owner), reads)
    };
    let left = 5 * S;
    for ahead in [false, true] {
        for (age_us, limit_us, reason) in [
            (WINDOW, TICK, Reason::Overrun),
            (60 * S - left, left + 1, Reason::Moved),
        ] {
            let row = format!("{reason:?}, ended ahead {ahead}");
            let (verdict, reads) = end(age_us, 0, ahead);
            let reads = reads.expect("a write");
            assert_eq!(verdict, Verdict::Advance, "{row}");
            let inside = end(age_us, (limit_us - 1) / reads, ahead);
            assert_eq!(inside, (Verdict::Advance, Some(reads)), "{row}");
            let past = end(age_us, limit_us.div_ceil(reads), ahead);
            assert_eq!(past, (Verdict::Wait(reason), None), "{row}");
        }
    }
}

fn ended_at(
    (cell, owner, standby): (&mut Cell, Host, Host),
    ticks: usize,
    ahead: impl Fn(&mut Cell, usize),
) -> Option<usize> {
    for tick in 0..ticks {
        ahead(cell, tick);
        let (survey, outcomes) = nominated_tick(cell, standby, Some(WINDOW));
        let ends = plans_end(&survey, owner);
        assert_eq!(
            outcomes.iter().any(advanced_end(owner)),
            ends,
            "tick {tick}"
        );
        if ends {
            return Some(tick);
        }
    }
    None
}

#[test]
fn an_owner_first_read_serving_beside_a_nomination_keeps_its_attach_where_the_next_report_ends_it()
{
    for returned in [false, true] {
        let (mut cell, owner, standby) = cell();
        let seq = cell.volume(1).live(owner).unwrap();
        if returned {
            raise(&cell);
            cell.tick();
            cell.fixture.owners_serve = false;
            cell.tick();
            cell.fixture.owners_serve = true;
        }
        raise(&cell);
        for tick in 0..8 {
            let row = format!("returned {returned}, tick {tick}");
            let age_us = (tick == 0).then_some(WINDOW);
            let (survey, outcomes) = nominated_tick(&mut cell, standby, age_us);
            assert_eq!(verdict_of(&survey, standby), HostEvidence::Live, "{row}");
            assert!(!plans_end(&survey, owner), "{row}: an End");
            assert!(!outcomes.iter().any(owner_step(owner)), "{row}");
        }
        assert_eq!(cell.volume(1).live(owner), Some(seq));
        cell.clean();
    }
}

#[test]
fn a_nomination_that_stands_in_the_next_report_ends_an_owner_first_read_serving_beside_it() {
    for quiet in 0..3 {
        let (mut cell, owner, standby) = cell();
        raise(&cell);
        let (survey, _) = nominated_tick(&mut cell, standby, Some(WINDOW));
        assert!(!plans_end(&survey, owner));
        cell.silent.push(standby.get());
        for tick in 0..quiet {
            let (survey, _) = cell.tick();
            assert!(!plans_end(&survey, owner), "quiet tick {tick} of {quiet}");
        }
        cell.silent.clear();
        let nominated = (&mut cell, owner, standby);
        let ended = ended_at(nominated, 3, |_, _| {});
        let unmeasured = usize::from(quiet > 1);
        assert_eq!(ended, Some(unmeasured), "behind {quiet} quiet ticks");
        cell.clean();
    }
}

#[test]
fn an_owner_that_served_through_one_report_of_the_standby_is_ended_on_the_nomination_s_tick() {
    for served in 1..4 {
        let (mut cell, owner, standby) = cell();
        raise(&cell);
        for _ in 0..served {
            cell.tick();
        }
        let ended = ended_at((&mut cell, owner, standby), 3, |_, _| {});
        assert_eq!(ended, Some(0), "served for {served} ticks");
        cell.clean();
    }
}

#[test]
fn an_owner_that_starts_a_tenure_in_every_report_is_ended_on_the_second_nomination() {
    let (mut cell, owner, standby) = cell();
    let ended = ended_at((&mut cell, owner, standby), 8, |cell, _| raise(cell));
    assert_eq!(ended, Some(1));
    let marks = |_| {
        nominated_tick(&mut cell, standby, None);
        marked(&cell.volume(1), owner)
    };
    assert!((0..TICKS).any(marks), "no mark behind the End");
    cell.clean();
}

#[test]
fn a_new_loop_ends_a_serving_owner_on_the_first_tick_behind_its_warm_up() {
    let (mut cell, owner, standby) = cell();
    cell.restart();
    let ticks: Vec<(bool, bool)> = (0..4)
        .map(|_| {
            let (survey, _) = nominated_tick(&mut cell, standby, Some(WINDOW));
            (survey.status().holds.warm_up, plans_end(&survey, owner))
        })
        .collect();
    let warms = (true, false);
    assert_eq!(ticks, [warms, warms, warms, (false, true)]);
    cell.clean();
}

#[derive(Debug, Clone, Copy)]
enum Between {
    Nothing,
    AReportBesideTheRecord,
    AReportBesideNoRecord,
}

fn second_tenure_ended_at(held_back: bool, between: Between) -> Option<usize> {
    let (mut cell, owner, standby) = cell();
    let row = format!("an End held back {held_back}, {between:?}");
    raise(&cell);
    let (survey, _) = match held_back {
        true => nominated_tick(&mut cell, standby, Some(WINDOW)),
        false => cell.tick(),
    };
    assert!(!plans_end(&survey, owner), "{row}: the first tenure");
    let unread = matches!(between, Between::AReportBesideNoRecord);
    if !matches!(between, Between::Nothing) {
        let key = Key::Shard(cell.shard(1).shard);
        cell.faults.borrow_mut().unread = unread.then_some(key);
        let (survey, _) = cell.tick();
        cell.faults.borrow_mut().unread = None;
        let state = survey.plan().shards[0].state;
        assert_eq!(matches!(state, ShardState::Unobserved(_)), unread, "{row}");
        assert!(!plans_end(&survey, owner), "{row}: between the tenures");
    }
    raise(&cell);
    let ended = ended_at((&mut cell, owner, standby), 3, |_, _| {});
    cell.clean();
    ended
}

#[test]
fn a_second_tenure_takes_the_first_one_s_wait_only_behind_the_report_whose_end_that_wait_held_back()
{
    let rows = [
        (false, Between::Nothing, Some(1)),
        (false, Between::AReportBesideTheRecord, Some(1)),
        (false, Between::AReportBesideNoRecord, Some(1)),
        (true, Between::Nothing, Some(0)),
        (true, Between::AReportBesideTheRecord, Some(1)),
        (true, Between::AReportBesideNoRecord, Some(1)),
    ];
    let ended = rows.map(|(held_back, between, _)| second_tenure_ended_at(held_back, between));
    assert_eq!(ended, rows.map(|(_, _, ended)| ended));
}

fn second_tenure_ended_under_a_successor() -> Option<usize> {
    let (mut cell, owner, standby) = cell();
    let refusals = [AttachFault::Refuse; 512];
    cell.fixture.world.faults.attach.extend(refusals);
    let active = cell.shard(1).active;
    cell.fixture.world.detach(active, instance(standby.get()));
    let slot_host = |cell: &Cell| {
        let census = census_of(cell.store()).expect("a census");
        census.slot(shard(1)).map(|slot| slot.host)
    };
    let stuck = cell.bounds.config().attach_stuck_us / TICK;
    for _ in 0..stuck + 20 {
        if slot_host(&cell) != Some(standby) {
            break;
        }
        cell.tick();
    }
    let successor = slot_host(&cell).expect("the shard's slot");
    assert!(successor != standby && successor != owner, "{successor:?}");
    cell.fixture.world.faults.attach.clear();
    raise(&cell);
    cell.fixture.owners_serve = false;
    for _ in 0..8 {
        if cell.volume(1).enrolled(successor).is_some() {
            break;
        }
        cell.tick();
    }
    assert!(cell.volume(1).enrolled(successor).is_some());
    assert_eq!(cell.shard(1).standby, Some(standby));
    cell.fixture.owners_serve = true;
    let (survey, _) = nominated_tick(&mut cell, standby, Some(WINDOW));
    assert!(!plans_end(&survey, owner), "the first tenure");
    assert_eq!(cell.shard(1).standby, Some(successor), "the designation");
    raise(&cell);
    let ended = ended_at((&mut cell, owner, successor), 3, |_, _| {});
    cell.clean();
    ended
}

#[test]
fn a_second_tenure_takes_the_first_one_s_wait_only_under_the_standby_whose_nomination_it_held_back()
{
    let kept = second_tenure_ended_at(true, Between::Nothing);
    let replaced = second_tenure_ended_under_a_successor();
    assert_eq!([kept, replaced], [Some(0), Some(1)]);
}

fn new_loop_ended_at(silent: bool) -> (usize, Option<usize>) {
    let (mut cell, owner, standby) = cell();
    if silent {
        cell.silent.push(owner.get());
    }
    cell.restart();
    let key = Key::Shard(cell.shard(1).shard);
    let ticks = (0..6).map(|tick| {
        cell.faults.borrow_mut().unread = (tick < 3).then_some(key);
        let (survey, _) = nominated_tick(&mut cell, standby, Some(WINDOW));
        (survey.status().holds.warm_up, plans_end(&survey, owner))
    });
    let ticks: Vec<(bool, bool)> = ticks.collect();
    cell.clean();
    let warm = ticks.iter().filter(|(warm_up, _)| *warm_up).count();
    (warm, ticks.iter().position(|(_, ends)| *ends))
}

#[test]
fn a_new_loop_dates_a_silent_owner_s_service_by_its_report_and_a_reporting_owner_s_by_the_survey() {
    let ended = [true, false].map(new_loop_ended_at);
    assert_eq!(ended, [(3, Some(3)), (3, Some(4))]);
}
