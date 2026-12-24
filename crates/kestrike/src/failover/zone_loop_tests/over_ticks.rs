use std::collections::BTreeMap;

use crate::failover::records::Host;
use crate::failover::zone_loop::actuate::{Outcome, Verdict};
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::observe::HostView;
use crate::failover::zone_loop::plan::{Step, Survey};

use super::actuate::Cell;
use super::observe::S;
use super::survey::state_of;
use super::takeover_fence::{
    FRESH_US, advanced_end, fenced_cell, marked, nominated_tick, requested,
};

const MS: u64 = 1_000;
const WARM: usize = 12;

fn spaced<T>(cell: &mut Cell, spacing_us: u64, round: impl FnOnce(&mut Cell) -> T) -> T {
    let started_us = cell.now_us;
    let seen = round(cell);
    let ended_us = started_us + spacing_us;
    cell.zone.ended(cell.zone.ticks, ended_us);
    cell.now_us = ended_us;
    seen
}

fn view_of(survey: &Survey, host: Host) -> &HostView {
    let zone = survey.observation().zone.as_ref().ok().unwrap();
    let view = zone.hosts.iter().find(|view| view.entry.host == host);
    view.unwrap()
}

fn plans_end(survey: &Survey, owner: Host) -> bool {
    let mut steps = survey.plan().steps.iter();
    steps.any(|step| matches!(*step, Step::End { host, .. } if host == owner))
}

fn note(slot: &mut Option<usize>, survey: usize, hit: bool) {
    if hit && slot.is_none() {
        *slot = Some(survey);
    }
}

fn retire(cell: &mut Cell, host: Host) {
    let mut listing = cell.fixture.listing.clone().unwrap();
    listing.version += 1;
    let at = listing.hosts.iter().position(|entry| entry.host == host);
    listing.hosts[at.unwrap()].state = DirectoryState::Retired;
    cell.fixture.listing = Some(listing);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    Live,
    Lost,
    Retired,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Fence {
    planned: Option<usize>,
    ended: Option<usize>,
    detached: Option<usize>,
    marked: Option<usize>,
    measured: usize,
    live: usize,
    surveys: usize,
    alarms: usize,
    overdue: usize,
    rows: BTreeMap<String, usize>,
    owner: BTreeMap<String, usize>,
}

fn fence(warm_us: u64, pattern: &[u64], owner_is: Owner, surveys: usize) -> Fence {
    let (cell, owner) = fenced_cell();
    fence_in(cell, owner, warm_us, pattern, owner_is, surveys)
}

fn fence_in(
    mut cell: Cell,
    owner: Host,
    warm_us: u64,
    pattern: &[u64],
    owner_is: Owner,
    surveys: usize,
) -> Fence {
    let standby = cell.shard(1).standby.unwrap();
    for at in 0..WARM {
        let (survey, _) = spaced(&mut cell, warm_us, Cell::tick);
        assert!(survey.plan().steps.is_empty(), "warm survey {at}");
    }
    if owner_is != Owner::Live {
        cell.lose(owner.get());
    }
    if owner_is == Owner::Retired {
        retire(&mut cell, owner);
    }
    let mut seen = Fence::default();
    for at in 1..=surveys {
        let spacing_us = pattern[(at - 1) % pattern.len()];
        let round = |cell: &mut Cell| nominated_tick(cell, standby, FRESH_US);
        let (survey, outcomes) = spaced(&mut cell, spacing_us, round);
        let view = view_of(&survey, standby);
        seen.surveys = at;
        seen.measured += usize::from(view.gap_us.is_some());
        seen.live += usize::from(view.verdict == HostEvidence::Live);
        let alarmed = |outcome: &&Outcome| matches!(outcome.verdict, Verdict::Alarm(_));
        seen.alarms += outcomes.iter().filter(alarmed).count();
        let row = survey.status().shards[0];
        seen.overdue += usize::from(row.overdue);
        let label = format!("{:?}", state_of(survey.plan(), 1));
        *seen.rows.entry(label).or_default() += 1;
        let verdict = format!("{:?}", view_of(&survey, owner).verdict);
        *seen.owner.entry(verdict).or_default() += 1;
        note(&mut seen.planned, at, plans_end(&survey, owner));
        note(
            &mut seen.ended,
            at,
            outcomes.iter().any(advanced_end(owner)),
        );
        note(
            &mut seen.detached,
            at,
            outcomes.iter().any(requested(owner)),
        );
        note(&mut seen.marked, at, marked(&cell.volume(1), owner));
        if seen.marked.is_some() {
            break;
        }
    }
    cell.clean();
    seen
}

const LONG: u64 = 21_007 * MS;
const INSIDE: [(u64, usize); 3] = [(10 * S, 63), (15 * S, 43), (20 * S, 33)];
const PAST: [u64; 5] = [20 * S + 1, 21 * S, LONG, 30 * S, 60 * S];
const OWNERS: [Owner; 3] = [Owner::Lost, Owner::Live, Owner::Retired];

type Steps = [Option<usize>; 4];

fn steps(seen: &Fence) -> Steps {
    [seen.planned, seen.ended, seen.detached, seen.marked]
}

#[test]
fn a_nomination_is_read_where_surveys_start_at_most_two_tick_periods_apart() {
    for owner in OWNERS {
        for (spacing_us, mark) in INSIDE {
            let seen = fence(spacing_us, &[spacing_us], owner, 90);
            println!("   fence {owner:?} spacing_us={spacing_us} {seen:?}");
            let row = format!("{owner:?} at {spacing_us}");
            let fenced = [Some(1), Some(1), Some(2), Some(mark)];
            assert_eq!(steps(&seen), fenced, "{row}");
            assert_eq!((seen.measured, seen.live), (mark, mark), "{row}");
            assert_eq!((seen.alarms, seen.overdue), (0, 0), "{row}");
        }
    }
}

#[test]
fn past_two_tick_periods_no_survey_reads_a_nomination_and_no_owner_is_fenced() {
    let protected = BTreeMap::from([("(Protected, None)".to_owned(), 90)]);
    for owner in OWNERS {
        for spacing_us in PAST {
            let seen = fence(spacing_us, &[spacing_us], owner, 90);
            println!("   fence {owner:?} spacing_us={spacing_us} {seen:?}");
            let row = format!("{owner:?} at {spacing_us}");
            assert_eq!(steps(&seen), [None; 4], "{row}");
            assert_eq!((seen.measured, seen.live), (0, 90), "{row}");
            assert_eq!((seen.alarms, seen.overdue), (0, 0), "{row}");
            assert_eq!(seen.rows, protected, "{row}");
        }
    }
}

#[test]
fn a_lost_owner_s_fence_starts_at_ticks_of_21_s_as_it_does_at_ticks_of_20_s() {
    let inside = fence(20 * S, &[20 * S], Owner::Lost, 90);
    let past = fence(LONG, &[LONG], Owner::Lost, 90);
    assert_eq!(inside.planned, Some(1));
    assert_eq!(
        past.planned, inside.planned,
        "the survey that plans the owner's End at ticks of 21.007 s, of 90: {past:?}"
    );
}

#[test]
fn one_survey_at_most_two_tick_periods_behind_another_starts_the_fence_and_long_ticks_finish_it() {
    let then = |first: &[u64], rest_us: u64| {
        let mut pattern = first.to_vec();
        pattern.extend([rest_us; 400]);
        pattern
    };
    let fenced =
        |at: usize, mark: usize| -> Steps { [Some(at), Some(at), Some(at + 1), Some(mark)] };
    let rows = [
        (
            "three of 21.007 s, one of 10 s",
            LONG,
            vec![LONG, LONG, LONG, 10 * S],
            fenced(5, 41),
        ),
        ("25 s, 15 s", 25 * S, vec![25 * S, 15 * S], fenced(3, 36)),
        ("30 s, 20 s", 30 * S, vec![30 * S, 20 * S], fenced(3, 29)),
        (
            "30 s, 20 s and 1 us",
            30 * S,
            vec![30 * S, 20 * S + 1],
            [None; 4],
        ),
        (
            "29 of 21.007 s, then 10 s",
            LONG,
            then(&[LONG; 29], 10 * S),
            fenced(31, 93),
        ),
        (
            "21.007 s, one of 10 s, then 21.007 s",
            LONG,
            then(&[LONG, 10 * S], LONG),
            fenced(3, 35),
        ),
    ];
    for (name, warm_us, pattern, wanted) in rows {
        let seen = fence(warm_us, &pattern, Owner::Lost, 120);
        println!("   fence Lost, {name}: {seen:?}");
        assert_eq!(steps(&seen), wanted, "{name}");
        assert_eq!(seen.alarms, 0, "{name}");
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Succession {
    reserved: Option<usize>,
    named: Option<usize>,
    steps: usize,
    labels: BTreeMap<String, usize>,
    verdicts: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standby {
    Stopped,
    Lost,
    Retired,
}

fn succession(spacing_us: u64, standby_is: Standby) -> Succession {
    let mut cell = Cell::new(12, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let standby = cell.shard(1).standby.unwrap();
    for at in 0..WARM {
        let (survey, outcomes) = spaced(&mut cell, spacing_us, Cell::tick);
        assert!(survey.plan().steps.is_empty(), "warm survey {at}");
        assert_eq!(outcomes.len(), 0, "warm survey {at}");
        assert_eq!(cell.shard(1).standby, Some(standby), "warm survey {at}");
    }
    match standby_is {
        Standby::Stopped => {
            cell.fixture.stopped.insert((standby.get(), 1));
        }
        Standby::Lost => cell.lose(standby.get()),
        Standby::Retired => {
            cell.lose(standby.get());
            retire(&mut cell, standby);
        }
    }
    let mut seen = Succession::default();
    for at in 1..=60 {
        let (survey, _) = spaced(&mut cell, spacing_us, Cell::tick);
        let reserves = |step: &Step| matches!(*step, Step::Reserve { host, .. } if host != standby);
        let reserved = survey.plan().steps.iter().any(reserves);
        note(&mut seen.reserved, at, reserved);
        note(&mut seen.named, at, cell.shard(1).standby != Some(standby));
        seen.steps += survey.plan().steps.len();
        let label = format!("{:?}", state_of(survey.plan(), 1));
        *seen.labels.entry(label).or_default() += 1;
        let verdict = format!("{:?}", view_of(&survey, standby).verdict);
        *seen.verdicts.entry(verdict).or_default() += 1;
    }
    cell.clean();
    seen
}

fn succeeded(spacing_us: u64, standby: Standby) -> (Option<usize>, Option<usize>, Succession) {
    let seen = succession(spacing_us, standby);
    println!("   successor {standby:?} spacing_us={spacing_us} {seen:?}");
    (seen.reserved, seen.named, seen)
}

#[test]
fn a_standby_with_no_process_gets_a_successor_up_to_the_fresh_window_between_surveys_and_none_past_it()
 {
    let named = [
        (10 * S, 10, 13),
        (15 * S, 7, 10),
        (20 * S, 5, 8),
        (20 * S + 1, 5, 8),
        (LONG, 5, 8),
        (25 * S, 4, 7),
        (30 * S, 4, 7),
    ];
    for (spacing_us, reserved, designated) in named {
        let (first, last, seen) = succeeded(spacing_us, Standby::Stopped);
        assert_eq!(
            (first, last),
            (Some(reserved), Some(designated)),
            "{spacing_us}"
        );
        assert_eq!(seen.verdicts.get("Live"), Some(&60), "{spacing_us}");
    }
    let protected = BTreeMap::from([("(Protected, None)".to_owned(), 60)]);
    for spacing_us in [30 * S + 1, 31 * S, 40 * S, 60 * S] {
        let (first, last, seen) = succeeded(spacing_us, Standby::Stopped);
        assert_eq!((first, last, seen.steps), (None, None, 0), "{spacing_us}");
        assert_eq!(seen.labels, protected, "{spacing_us}");
        assert_eq!(seen.verdicts.get("Live"), Some(&60), "{spacing_us}");
    }
}

#[test]
fn a_lost_standby_gets_a_successor_up_to_two_tick_periods_and_past_them_behind_its_retirement_alone()
 {
    for (spacing_us, reserved, designated) in [(10 * S, 7, 10), (15 * S, 5, 8), (20 * S, 4, 7)] {
        let (first, last, _) = succeeded(spacing_us, Standby::Lost);
        assert_eq!(
            (first, last),
            (Some(reserved), Some(designated)),
            "{spacing_us}"
        );
    }
    let unknown = "(StandbyUnknown, Some(LossUnconfirmed))".to_owned();
    let unknown = BTreeMap::from([(unknown, 60)]);
    for spacing_us in PAST.into_iter().chain([25 * S, 40 * S]) {
        let (first, last, seen) = succeeded(spacing_us, Standby::Lost);
        assert_eq!((first, last, seen.steps), (None, None, 0), "{spacing_us}");
        assert_eq!(seen.labels, unknown, "{spacing_us}");
        let (first, last, _) = succeeded(spacing_us, Standby::Retired);
        assert_eq!((first, last), (Some(1), Some(4)), "retired, {spacing_us}");
    }
}

fn cell_at(tick_us: u64) -> (Cell, Host) {
    let mut config = super::config::config_of(8);
    config.tick_us = tick_us;
    config.report_period_us = tick_us;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.fixture.waiting = true;
    let enrolled = |cell: &Cell| {
        let named = cell.shard(1).standby;
        named.is_some_and(|named| cell.volume(1).enrolled(named).is_some())
    };
    for _ in 0..80 {
        spaced(&mut cell, tick_us, Cell::tick);
        if enrolled(&cell) {
            break;
        }
    }
    assert!(enrolled(&cell), "the bring-up at a tick of {tick_us}");
    let owner = cell.shard(1).owner;
    (cell, owner)
}

#[test]
fn the_bound_stands_at_twice_the_configured_tick_and_report_period() {
    for (tick_us, marks) in [(10 * S, [63, 33]), (15 * S, [43, 23]), (30 * S, [23, 13])] {
        for (spacing_us, mark) in [tick_us, 2 * tick_us].into_iter().zip(marks) {
            let (cell, owner) = cell_at(tick_us);
            let seen = fence_in(cell, owner, spacing_us, &[spacing_us], Owner::Lost, 90);
            println!("   fence tick_us={tick_us} spacing_us={spacing_us} {seen:?}");
            let fenced = [Some(1), Some(1), Some(2), Some(mark)];
            assert_eq!(steps(&seen), fenced, "{tick_us}, {spacing_us}");
        }
        for spacing_us in [2 * tick_us + 1, 3 * tick_us] {
            let (cell, owner) = cell_at(tick_us);
            let seen = fence_in(cell, owner, spacing_us, &[spacing_us], Owner::Lost, 90);
            println!("   fence tick_us={tick_us} spacing_us={spacing_us} {seen:?}");
            assert_eq!(steps(&seen), [None; 4], "{tick_us}, {spacing_us}");
            assert_eq!(
                (seen.measured, seen.live),
                (0, 90),
                "{tick_us}, {spacing_us}"
            );
        }
    }
}
