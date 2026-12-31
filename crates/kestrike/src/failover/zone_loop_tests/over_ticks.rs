//! These tests vary survey spacing to check when `ZoneLoop` reads a takeover nomination or selects a successor for
//! a silent or lost standby.

use std::collections::BTreeMap;

use crate::failover::records::Host;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::observe::{HostView, ObservationId};
use crate::failover::zone_loop::plan::{Step, Survey};

use super::actuate::Cell;
use super::observe::S;
use super::survey::state_of;
use super::takeover_fence::{
    FRESH_US, advanced_end, end_alarmed, fenced_cell, marked, nominated_tick, nomination,
    plans_end, requested,
};

const MS: u64 = 1_000;
const WARM: usize = 12;
const TICK: u64 = 10 * S;
/// One report period and one tick period of the default configuration.
const PERIOD: u64 = 2 * TICK;
const SILENT: u64 = 60 * S;
const AGE: u64 = 4 * S;
/// `LONG` models a tick that exceeds one report period and one tick period.
const LONG: u64 = 21_007 * MS;

fn round<T>(
    cell: &mut Cell,
    (length_us, rest_us): (u64, u64),
    run: impl FnOnce(&mut Cell) -> T,
) -> T {
    let started_us = cell.now_us;
    let seen = run(cell);
    let ended_us = started_us + length_us;
    let latest = observed(cell);
    cell.zone.ended(&latest, ended_us);
    cell.now_us = ended_us + rest_us;
    seen
}

fn observed(cell: &Cell) -> ObservationId {
    cell.zone.latest.clone().expect("an observe call")
}

fn surveyed(cell: &Cell) -> u64 {
    cell.zone.survey.times().map_or(0, |(tick, ..)| tick)
}

fn spaced<T>(cell: &mut Cell, spacing_us: u64, run: impl FnOnce(&mut Cell) -> T) -> T {
    round(cell, (spacing_us, 0), run)
}

pub(super) fn view_of(survey: &Survey, host: Host) -> &HostView {
    let zone = survey.observation().zone.as_ref().ok().unwrap();
    let view = zone.hosts.iter().find(|view| view.entry.host == host);
    view.unwrap()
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
    fences: usize,
    fenced: Option<usize>,
    overdue: usize,
    rows: BTreeMap<String, usize>,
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
        let nominate = |cell: &mut Cell| nominated_tick(cell, standby, FRESH_US);
        let (survey, outcomes) = spaced(&mut cell, spacing_us, nominate);
        let view = view_of(&survey, standby);
        seen.surveys = at;
        seen.measured += usize::from(view.gap_us.is_some());
        seen.live += usize::from(view.verdict == HostEvidence::Live);
        let alarmed = |outcome: &&Outcome| matches!(outcome.verdict, Verdict::Alarm(_));
        seen.alarms += outcomes.iter().filter(alarmed).count();
        for outcome in outcomes.iter().filter(alarmed) {
            let fence = Verdict::Alarm(Reason::Fence);
            assert_eq!(outcome.verdict, fence, "survey {at}: {:?}", outcome.step);
        }
        let fence = end_alarmed(owner, Reason::Fence);
        seen.fences += outcomes.iter().filter(|outcome| fence(outcome)).count();
        note(&mut seen.fenced, at, outcomes.iter().any(&fence));
        let row = survey.status().shards[0];
        seen.overdue += usize::from(row.overdue);
        let label = format!("{:?}", state_of(survey.plan(), 1));
        *seen.rows.entry(label).or_default() += 1;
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

const OWNERS: [Owner; 3] = [Owner::Lost, Owner::Live, Owner::Retired];

type Steps = [Option<usize>; 4];

fn steps(seen: &Fence) -> Steps {
    [seen.planned, seen.ended, seen.detached, seen.marked]
}

/// Survey 3, the first survey after the detach, starts the settling period.
fn fenced(spacing_us: u64) -> Steps {
    let settled = (300 * S).div_ceil(spacing_us) as usize;
    let first_listing = 3 + settled;
    let dated = first_listing + 1;
    [Some(1), Some(1), Some(2), Some(dated + settled)]
}

#[test]
fn a_nomination_is_read_where_surveys_start_at_most_two_tick_periods_apart() {
    for owner in OWNERS {
        for (spacing_us, mark) in [(10 * S, 64), (15 * S, 44), (20 * S, 34)] {
            let seen = fence(spacing_us, &[spacing_us], owner, 90);
            let row = format!("{owner:?} at {spacing_us}");
            assert_eq!(fenced(spacing_us)[3], Some(mark), "{row}");
            assert_eq!(steps(&seen), fenced(spacing_us), "{row}");
            assert_eq!((seen.measured, seen.live), (mark, mark), "{row}");
            assert_eq!((seen.alarms, seen.overdue), (0, 0), "{row}");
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
fn ticks_that_ran_over_fence_at_the_first_survey_up_to_the_age_bound_and_never_past_it() {
    let last = SILENT + PERIOD - FRESH_US.unwrap();
    assert_eq!(last, 79 * S);
    for owner in OWNERS {
        for spacing_us in [20 * S + 1, 21 * S, LONG, 30 * S, 60 * S, last] {
            let seen = fence(spacing_us, &[spacing_us], owner, 90);
            let row = format!("{owner:?} at {spacing_us}");
            assert_eq!(steps(&seen), fenced(spacing_us), "{row}");
            assert_eq!(seen.measured, seen.surveys, "{row}");
            assert_eq!((seen.alarms, seen.overdue), (0, 0), "{row}");
        }
        let protected = BTreeMap::from([("(Protected, None)".to_owned(), 90)]);
        for spacing_us in [last + 1, 80 * S, 120 * S] {
            let seen = fence(spacing_us, &[spacing_us], owner, 90);
            let row = format!("{owner:?} at {spacing_us}");
            assert_eq!(steps(&seen), [None; 4], "{row}");
            assert_eq!((seen.measured, seen.live), (90, 90), "{row}");
            // The standing nomination's wait alarms once it reaches the fence's bound of 900 s.
            let waited = (900 * S).div_ceil(spacing_us) as usize;
            assert_eq!((seen.alarms, seen.overdue), (90 - waited, 0), "{row}");
            let fenced = (90 - waited, Some(waited + 1));
            assert_eq!((seen.fences, seen.fenced), fenced, "{row}");
            assert_eq!(seen.rows, protected, "{row}");
        }
    }
}

#[test]
fn a_zone_whose_ticks_start_past_the_age_bound_reads_late_on_one_of_each_two_statuses() {
    use crate::failover::report::alarm_tests::controls::Step as Sealed;
    use crate::failover::report::alarm_tests::{catalog, firing_times, part, row};
    let late = row(&catalog(), "status-late");
    let window_us = late["window"]["us"].as_u64().unwrap();
    let bounds = super::config::config_of(8).validate().unwrap();
    let config = bounds.config();
    let bound_us = bounds.silent_us() + config.report_period_us + config.tick_us;
    assert_eq!((window_us, bound_us), (2 * TICK, SILENT + PERIOD));
    let spacing_us = bound_us + TICK;
    let seen = fence(spacing_us, &[spacing_us], Owner::Lost, 12);
    assert_eq!(steps(&seen), [None; 4], "the zone reads no nomination");
    assert_eq!(seen.rows.get("(Protected, None)"), Some(&12));
    // Each tick publishes one status at or after its start and before the next tick starts.
    let instants = spacing_us / TICK;
    for delays in [[0, 0], [8, 0], [0, 8], [4, 8]] {
        let mut history = Vec::new();
        let mut published = Vec::new();
        for tick in 0..12 {
            let delay = delays[tick % 2];
            for instant in 0..instants {
                if instant == delay {
                    published.push(history.len());
                    history.push(Sealed::Status(vec![part(1, tick as u64 + 1)]));
                } else {
                    history.push(Sealed::Tick);
                }
            }
        }
        let (fired, at) = firing_times(&late, &history);
        for pair in published.windows(3) {
            let (first, third) = (at[pair[0]], at[pair[2]]);
            let between = fired.iter().any(|on| first < *on && *on <= third);
            assert!(between, "{delays:?}: no firing in ({first}, {third}]");
        }
    }
}

#[test]
fn a_zone_whose_tick_length_moves_around_two_tick_periods_fences_at_its_first_survey() {
    let patterns = [
        (LONG, vec![LONG, LONG, LONG, 10 * S]),
        (25 * S, vec![25 * S, 15 * S]),
        (30 * S, vec![30 * S, 20 * S + 1]),
        (LONG, vec![10 * S, LONG]),
    ];
    for (warm_us, pattern) in patterns {
        let seen = fence(warm_us, &pattern, Owner::Lost, 120);
        assert_eq!(steps(&seen)[..3], fenced(warm_us)[..3], "{pattern:?}");
        assert!(seen.marked.is_some(), "{pattern:?}: {seen:?}");
        assert_eq!(seen.alarms, 0, "{pattern:?}");
    }
}

/// Withholding the End preserves the owner's attach across surveys, so each survey's plan shows whether the
/// nomination stands.
fn planning(warm_us: u64) -> (Cell, Host, Host) {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    cell.ends = false;
    for _ in 0..WARM {
        spaced(&mut cell, warm_us, Cell::tick);
    }
    (cell, owner, standby)
}

fn reading(survey: &Survey, owner: Host, standby: Host) -> (Option<u64>, bool) {
    (view_of(survey, standby).gap_us, plans_end(survey, owner))
}

#[test]
fn a_gap_above_one_report_period_and_one_tick_counts_as_age_of_the_nomination() {
    let rows = [
        (PERIOD, AGE, true),
        (LONG, AGE, true),
        (PERIOD + SILENT - AGE, AGE, true),
        (PERIOD + SILENT - AGE + 1, AGE, false),
        (PERIOD + SILENT - S, S, true),
        (PERIOD + SILENT - S, S + 1, false),
    ];
    for (spacing_us, age_us, ends) in rows {
        let (mut cell, owner, standby) = planning(spacing_us);
        for at in 0..3 {
            let nominate = |cell: &mut Cell| nominated_tick(cell, standby, Some(age_us)).0;
            let survey = spaced(&mut cell, spacing_us, nominate);
            let row = format!("ticks of {spacing_us}, age {age_us}, survey {at}");
            assert_eq!(
                reading(&survey, owner, standby),
                (Some(spacing_us), ends),
                "{row}"
            );
        }
        cell.clean();
    }
}

#[test]
fn an_end_behind_a_long_gap_goes_out_within_the_budget_the_gap_leaves_and_waits_past_it() {
    for late in [false, true] {
        let (mut cell, owner, standby) = planning(75 * S);
        cell.ends = true;
        let entry = nomination(&cell, Some(2 * S));
        let survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        assert!(plans_end(&survey, owner), "late {late}");
        let budget_us = SILENT - 2 * S - (75 * S - PERIOD);
        assert_eq!(budget_us, 3 * S);
        cell.now_us += budget_us + u64::from(late);
        let outcomes = cell.actuate(&survey);
        let ended = outcomes.iter().any(advanced_end(owner));
        assert_eq!(ended, !late, "late {late}: {outcomes:?}");
        assert_eq!(cell.volume(1).live(owner).is_some(), late, "late {late}");
        cell.clean();
    }
}

#[test]
fn a_report_that_skips_a_read_under_ticks_that_ran_over_nominates_nothing_until_the_next_advance() {
    let (mut cell, owner, standby) = planning(LONG);
    let nominate = |cell: &mut Cell| nominated_tick(cell, standby, FRESH_US).0;
    let first = spaced(&mut cell, LONG, nominate);
    let measured = (Some(LONG), true);
    assert_eq!(reading(&first, owner, standby), measured, "a new report");
    cell.silent.push(standby.get());
    let held = spaced(&mut cell, LONG, nominate);
    assert_eq!(reading(&held, owner, standby), measured, "the held report");
    cell.silent.clear();
    let late = spaced(&mut cell, LONG, nominate);
    let unread = (Some(2 * LONG), false);
    assert_eq!(reading(&late, owner, standby), unread, "the late advance");
    let next = spaced(&mut cell, LONG, nominate);
    assert_eq!(reading(&next, owner, standby), measured, "the next advance");
    cell.clean();
}

#[test]
fn a_report_that_skips_reads_at_short_ticks_behind_one_long_tick_nominates_nothing() {
    let (mut cell, owner, standby) = planning(TICK);
    let nominate = |cell: &mut Cell| nominated_tick(cell, standby, FRESH_US).0;
    spaced(&mut cell, LONG, nominate);
    let behind = spaced(&mut cell, TICK, nominate);
    let measured = (Some(LONG), true);
    assert_eq!(reading(&behind, owner, standby), measured, "the long tick");
    cell.silent.push(standby.get());
    for _ in 0..2 {
        spaced(&mut cell, TICK, nominate);
    }
    cell.silent.clear();
    let late = spaced(&mut cell, TICK, nominate);
    let unread = (Some(3 * TICK), false);
    assert_eq!(reading(&late, owner, standby), unread, "the late advance");
    cell.clean();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    Repeated,
    Absent,
    Unusable,
}

#[test]
fn a_held_nomination_ends_at_a_read_with_no_report_and_at_a_report_that_fails_its_check() {
    for spacing_us in [TICK, LONG] {
        let mut views = Vec::new();
        for read in [Read::Repeated, Read::Absent, Read::Unusable] {
            let row = format!("ticks of {spacing_us}, {read:?}");
            let (mut cell, owner, standby) = planning(spacing_us);
            let nominate = |cell: &mut Cell| nominated_tick(cell, standby, FRESH_US).0;
            let first = spaced(&mut cell, spacing_us, nominate);
            let measured = (Some(spacing_us), true);
            assert_eq!(reading(&first, owner, standby), measured, "{row}");
            cell.silent.push(standby.get());
            let reports = &mut cell.fixture.world.reports;
            let kept = match read {
                Read::Repeated => None,
                Read::Absent => reports.remove(&standby),
                Read::Unusable => reports.insert(standby, vec![7; 64]),
            };
            let held = spaced(&mut cell, spacing_us, |cell| cell.tick().0);
            let stands = read == Read::Repeated;
            let expected = (stands.then_some(spacing_us), stands);
            assert_eq!(reading(&held, owner, standby), expected, "{row}");
            let view = view_of(&held, standby);
            assert_eq!(view.verdict, HostEvidence::Live, "{row}");
            assert!(view.answered, "{row}");
            let answered_us = cell.zone.reports.answered_us(standby, cell.now_us);
            views.push((view.held_us, view.advanced_us, view.down, answered_us));
            cell.fixture
                .world
                .reports
                .extend(kept.map(|kept| (standby, kept)));
            let again = spaced(&mut cell, spacing_us, |cell| cell.tick().0);
            let live = view_of(&again, standby).verdict == HostEvidence::Live;
            assert_eq!(live, spacing_us == TICK, "{row}: again");
            let expected = (expected.0, stands && live);
            assert_eq!(reading(&again, owner, standby), expected, "{row}: again");
            cell.silent.clear();
            spaced(&mut cell, spacing_us, nominate);
            let next = spaced(&mut cell, spacing_us, nominate);
            assert_eq!(reading(&next, owner, standby), measured, "{row}: next");
            cell.clean();
        }
        assert_eq!(views[0], views[1], "ticks of {spacing_us}: no report");
        assert_eq!(views[0], views[2], "ticks of {spacing_us}: a bad report");
    }
}

#[test]
fn a_pause_behind_a_reported_overrun_reads_as_a_loop_that_stood_still() {
    let length_us = 25 * S;
    let rows = [
        (TICK, Some(length_us + TICK)),
        (TICK + 1, None),
        (40 * S, None),
    ];
    for (rest_us, gap_us) in rows {
        let (mut cell, owner, standby) = planning(TICK);
        let nominate = |cell: &mut Cell| nominated_tick(cell, standby, FRESH_US).0;
        let over = round(&mut cell, (length_us, rest_us), nominate);
        let measured = (Some(TICK), true);
        assert_eq!(reading(&over, owner, standby), measured, "rest {rest_us}");
        let behind = spaced(&mut cell, TICK, nominate);
        let read = (gap_us, gap_us.is_some());
        assert_eq!(reading(&behind, owner, standby), read, "rest {rest_us}");
        let next = spaced(&mut cell, TICK, nominate);
        assert_eq!(reading(&next, owner, standby), measured, "rest {rest_us}");
        cell.clean();
    }
}

/// A row names its case, the ends reported as `(ticks back, end)` and the gap the next call reads.
type Ends = (&'static str, &'static [(u64, u64)], Option<u64>);

#[test]
fn only_the_first_end_reported_for_the_tick_of_the_last_call_widens_the_bound_on_the_gap() {
    const FAR: u64 = 65 * S;
    let rows: [Ends; 5] = [
        ("the tick's one end", &[(0, FAR)], Some(FAR)),
        ("a second end", &[(0, 25 * S), (0, FAR)], None),
        ("an end for the tick before", &[(1, FAR)], None),
        ("an end above the next call", &[(0, FAR + 1)], None),
        ("no end", &[], None),
    ];
    for (name, ends, gap_us) in rows {
        let (mut cell, owner, standby) = planning(TICK);
        let started_us = cell.now_us;
        let before = observed(&cell);
        nominated_tick(&mut cell, standby, FRESH_US);
        let calls = [observed(&cell), before];
        for &(back, ended_us) in ends {
            let call = &calls[back as usize];
            cell.zone.ended(call, started_us + ended_us);
        }
        cell.now_us = started_us + FAR;
        let (behind, _) = nominated_tick(&mut cell, standby, FRESH_US);
        let read = (gap_us, gap_us.is_some());
        assert_eq!(reading(&behind, owner, standby), read, "{name}");
        cell.clean();
    }
}

#[test]
fn an_end_reported_behind_the_next_call_widens_nothing() {
    let (mut cell, owner, standby) = planning(TICK);
    let nominate = |cell: &mut Cell| nominated_tick(cell, standby, FRESH_US).0;
    let started_us = cell.now_us;
    nominate(&mut cell);
    let first = observed(&cell);
    cell.now_us = started_us + 65 * S;
    let behind = nominate(&mut cell);
    let unmeasured = (None, false);
    assert_eq!(reading(&behind, owner, standby), unmeasured, "no end");
    cell.zone.ended(&first, started_us + 85 * S);
    cell.now_us = started_us + 90 * S;
    let next = nominate(&mut cell);
    assert_eq!(reading(&next, owner, standby), unmeasured, "a late end");
    cell.clean();
}

#[test]
fn an_end_under_its_survey_s_number_counts_behind_a_survey_repeated_inside_half_a_tick() {
    let (mut cell, owner, standby) = planning(LONG);
    let nominate = |cell: &mut Cell| nominated_tick(cell, standby, FRESH_US).0;
    let started_us = cell.now_us;
    nominate(&mut cell);
    let counted = cell.zone.ticks;
    cell.now_us = started_us + S;
    nominate(&mut cell);
    assert_eq!(cell.zone.ticks, counted, "one numbered tick");
    assert_eq!(surveyed(&cell), counted + 1, "two surveys");
    let repeat = observed(&cell);
    cell.zone.ended(&repeat, started_us + LONG);
    cell.now_us = started_us + LONG;
    let behind = spaced(&mut cell, LONG, nominate);
    let measured = (Some(LONG - S), true);
    assert_eq!(
        reading(&behind, owner, standby),
        measured,
        "the repeat's end"
    );
    let next = spaced(&mut cell, LONG, nominate);
    assert_eq!(
        reading(&next, owner, standby),
        (Some(LONG), true),
        "its next"
    );
    cell.clean();
}

#[test]
fn an_end_under_the_number_of_a_survey_that_a_repeat_followed_widens_nothing() {
    let (mut cell, owner, standby) = planning(TICK);
    let nominate = |cell: &mut Cell| nominated_tick(cell, standby, FRESH_US).0;
    let started_us = cell.now_us;
    nominate(&mut cell);
    let (first, counted) = (observed(&cell), cell.zone.ticks);
    cell.zone.ended(&first, started_us + S);
    cell.now_us = started_us + 2 * S;
    nominate(&mut cell);
    assert_eq!(cell.zone.ticks, counted, "one numbered tick");
    cell.zone.ended(&first, started_us + 25 * S);
    cell.now_us = started_us + 25 * S;
    let behind = nominate(&mut cell);
    assert_eq!(reading(&behind, owner, standby), (None, false));
    cell.clean();
}

#[test]
fn a_new_loop_behind_one_that_stopped_inside_its_tick_takes_its_first_report_as_a_baseline() {
    let (mut cell, owner, standby) = planning(LONG);
    let nominate = |cell: &mut Cell| nominated_tick(cell, standby, FRESH_US).0;
    let before = spaced(&mut cell, LONG, nominate);
    let measured = (Some(LONG), true);
    assert_eq!(reading(&before, owner, standby), measured, "the first loop");
    let started_us = cell.now_us;
    nominate(&mut cell);
    cell.now_us = started_us + 25 * S;
    cell.restart();
    let first = spaced(&mut cell, LONG, nominate);
    let view = view_of(&first, standby);
    let baseline = (view.gap_us, view.over_us, view.advanced_us);
    assert_eq!(baseline, (None, 0, None), "the new loop's first report");
    assert!(!plans_end(&first, owner), "the new loop's first report");
    let second = spaced(&mut cell, LONG, nominate);
    let view = view_of(&second, standby);
    let advance = (view.gap_us, view.over_us);
    assert_eq!(advance, (Some(LONG), LONG - TICK), "its first advance");
    assert!(!plans_end(&second, owner), "the new loop's warm-up");
    let third = spaced(&mut cell, LONG, nominate);
    assert_eq!(
        reading(&third, owner, standby),
        measured,
        "past the warm-up"
    );
    cell.clean();
}

#[test]
fn a_medium_that_serves_each_report_three_ticks_behind_its_seal_keeps_the_gap_and_hides_the_delay()
{
    let (mut cell, owner, standby) = planning(TICK);
    cell.silent.push(standby.get());
    let mut sealed = std::collections::VecDeque::new();
    let mut read = Vec::new();
    let mut times = Vec::new();
    for at in 0..8 {
        times.push(cell.now_us);
        let entry = nomination(&cell, Some(AGE));
        let entries = if at == 2 { vec![entry] } else { Vec::new() };
        sealed.push_back(cell.fixture.sealed(standby.get(), &entries));
        if sealed.len() > 3 {
            let served = sealed.pop_front().unwrap();
            cell.fixture.world.reports.insert(standby, served);
        }
        let (survey, _) = cell.tick();
        read.push(reading(&survey, owner, standby));
    }
    let delay_us = times[5] - times[2];
    assert_eq!(delay_us, 3 * TICK, "from the seal to the read");
    assert!(delay_us > PERIOD, "the seal's age past the gap's bound");
    assert_eq!(read[5], (Some(TICK), true), "the nomination's report");
    for at in [3, 4, 6, 7] {
        assert!(!read[at].1, "survey {at}: {:?}", read[at]);
    }
    cell.clean();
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
    for spacing_us in [20 * S + 1, 21 * S, LONG, 25 * S, 30 * S, 40 * S, 60 * S] {
        let (first, last, seen) = succeeded(spacing_us, Standby::Lost);
        assert_eq!((first, last, seen.steps), (None, None, 0), "{spacing_us}");
        assert_eq!(seen.labels, unknown, "{spacing_us}");
        let (first, last, _) = succeeded(spacing_us, Standby::Retired);
        assert_eq!((first, last), (Some(1), Some(4)), "retired, {spacing_us}");
    }
}

fn cell_at(tick_us: u64, report_period_us: u64) -> (Cell, Host) {
    let mut config = super::config::config_of(8);
    config.tick_us = tick_us;
    config.report_period_us = report_period_us;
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
fn the_bound_follows_the_configured_tick_and_report_period() {
    for tick_us in [10 * S, 15 * S, 30 * S] {
        let last = 6 * tick_us + 2 * tick_us - FRESH_US.unwrap();
        for spacing_us in [tick_us, 2 * tick_us, 2 * tick_us + 1, last] {
            let (cell, owner) = cell_at(tick_us, tick_us);
            let seen = fence_in(cell, owner, spacing_us, &[spacing_us], Owner::Lost, 90);
            let row = format!("a tick period of {tick_us}, ticks of {spacing_us}");
            assert_eq!(steps(&seen), fenced(spacing_us), "{row}");
        }
        let (cell, owner) = cell_at(tick_us, tick_us);
        let seen = fence_in(cell, owner, last + 1, &[last + 1], Owner::Lost, 90);
        let row = format!("a tick period of {tick_us}, ticks of {}", last + 1);
        assert_eq!(steps(&seen), [None; 4], "{row}");
        assert_eq!((seen.measured, seen.live), (90, 90), "{row}");
    }
}

#[test]
fn the_gap_s_excess_counts_above_one_report_period_and_one_tick_where_the_two_differ() {
    for report_period_us in [30 * S, 50 * S] {
        let (mut cell, owner) = cell_at(TICK, report_period_us);
        let standby = cell.shard(1).standby.unwrap();
        let silent_us = cell.bounds.silent_us();
        assert_eq!(silent_us, 6 * report_period_us);
        cell.ends = false;
        let last = report_period_us + TICK + silent_us - FRESH_US.unwrap();
        for (spacing_us, ends) in [(last, true), (last + 1, false)] {
            for _ in 0..3 {
                spaced(&mut cell, spacing_us, Cell::tick);
            }
            let nominate = |cell: &mut Cell| nominated_tick(cell, standby, FRESH_US).0;
            let survey = spaced(&mut cell, spacing_us, nominate);
            let row = format!("a report period of {report_period_us}, ticks of {spacing_us}");
            let expected = (Some(spacing_us), ends);
            assert_eq!(reading(&survey, owner, standby), expected, "{row}");
        }
        cell.clean();
    }
}
