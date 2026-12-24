//! C's suffix blocks above its certified end contain a fill, the REMOVE for an acknowledged INVALIDATE, and a
//! REPLACE. Those blocks fail validation when D loads.

use super::readmitted::{
    Hits, Tenured, fill_as, firsts, hold_to, loaded, read_sweep, relabelled, restart_of, rule_of,
    told,
};
use super::*;
use crate::failover::records::CoveragePage;
use crate::storage::warm_sim::block_unit;
use crate::storage::{DELTA_REPLAY_PLANT, DeltaReplayPlant};

/// `Later` selects the recovery sequence after D serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Later {
    OwnerRestartTwice,
    StandbyTakeoverThenRestart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reread {
    Whole,
    Failing,
    LastFailing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Successor {
    RecordsSuffix,
    RecordsNone,
}

#[derive(Clone, Copy, Debug)]
struct Plan {
    later: Later,
    fenced: bool,
    invalidated: u8,
    covered_to: u64,
    reread: Reread,
    successor: Successor,
    replaces_fill: bool,
}

const FILLED: u8 = 9;
const IN_CHECKPOINT: u8 = 2;
const BELOW_THE_END: u8 = 5;
const REPLACED: u8 = 1;
const REPLACEMENT_VERSION: u64 = 1;

const BASE: Plan = Plan {
    later: Later::OwnerRestartTwice,
    fenced: true,
    invalidated: IN_CHECKPOINT,
    covered_to: 0,
    reread: Reread::Whole,
    successor: Successor::RecordsSuffix,
    replaces_fill: false,
};

#[derive(Debug)]
struct Shown {
    failed_lsns: std::ops::Range<u64>,
    d: Tenured,
    later: Vec<Tenured>,
    late: Vec<bool>,
    opens: Vec<Result<bool, String>>,
    unrecorded: bool,
    judged: Result<usize, String>,
}

fn durable(serving: &Serving<'_>) -> u64 {
    let durable = serving.storage.with_suffix(|log| log.durable());
    durable.expect("premise: the capture mutex is free")
}

fn late_fill(world: &mut World, serving: &mut Serving<'_>, plan: Plan) -> bool {
    let label = relabelled(plan.invalidated, plan.covered_to);
    fill_as(world, serving, plan.invalidated, plan.covered_to, label)
}

fn run(plan: Plan) -> Shown {
    let mut world = World::new(4, false);
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("premise: C's takeover");
    let owner = |world: &mut World, c: &mut Serving<'_>, outcome: MetadataOutcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        let ends = c.owner.certified().unwrap_or_default();
        let bounds = crate::storage::checkpoint::SuffixBounds {
            step: if plan.replaces_fill { 4 } else { 2 },
            ..suffix_bounds()
        };
        let opened = c.open_suffix_over(&world.records, bounds, &ends);
        assert!(opened, "premise: C's suffix opens");
        assert!(c.fill(world, BELOW_THE_END), "premise: C publishes fill 5");
        c.capture_pass();
        c.run_until_quiet();
        assert!(
            world.join_fill(c, BELOW_THE_END),
            "premise: fill 5 is resident"
        );
        let served = c.read_all(world);
        assert_eq!(
            served,
            [1, 2, 3, 4, 5],
            "premise: C serves the cut and its fill"
        );
        let from = durable(c);
        assert!(c.fill(world, FILLED), "premise: C publishes the fill");
        let held = hold_to(c, plan.invalidated, plan.covered_to);
        assert_eq!(held, Ok(true), "premise: C holds the INVALIDATE");
        let mut client = store_client(&world.records);
        let acknowledged = publish(world, c, plan.invalidated, &mut client);
        assert!(acknowledged, "premise: C acknowledges the INVALIDATE");
        let label = relabelled(REPLACED, REPLACEMENT_VERSION);
        let replaced = fill_as(world, c, REPLACED, REPLACEMENT_VERSION, label);
        assert!(replaced, "premise: C publishes the replacement");
        c.capture_pass();
        c.run_until_quiet();
        let last = durable(c);
        if plan.replaces_fill {
            let label = relabelled(FILLED, REPLACEMENT_VERSION);
            let replaced = fill_as(world, c, FILLED, REPLACEMENT_VERSION, label);
            assert!(replaced, "premise: C replaces its fill");
            c.capture_pass();
            c.run_until_quiet();
        }
        (from..durable(c), last)
    };
    let (failed_lsns, last) = serve(&mut world, taken, Source::Named, owner);
    assert!(
        !failed_lsns.is_empty() && failed_lsns.start < last,
        "premise: C's three changes landed in blocks {failed_lsns:?}"
    );
    assert_eq!(
        plan.replaces_fill,
        last < failed_lsns.end,
        "premise: the replacement of C's fill landed in blocks of its own, from {last} in {failed_lsns:?}"
    );
    for lsn in failed_lsns.clone() {
        world.flip(block_unit(lsn));
    }
    if !plan.fenced {
        let mut client = store_client(&world.records);
        let page = (client.read::<CoveragePage>(world.page_key(plan.invalidated)))
            .expect("premise: the coverage page reads");
        let cleared = CoveragePage {
            saturated: false,
            entries: Vec::new(),
            ..page.value().clone()
        };
        (client.replace(&page, cleared)).expect("premise: the cleared page commits");
    }

    world.designate_fresh();
    let (taken, _) = world.takeover(d_host());
    let taken = taken.expect("premise: D's takeover");
    let successor = |world: &mut World, d: &mut Serving<'_>, outcome: MetadataOutcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: D loads warm");
        let mut tenured = loaded(d, outcome);
        if plan.successor == Successor::RecordsNone {
            read_sweep(world, d, &mut tenured);
            return (tenured, false);
        }
        let opened = d.open_certifying(&world.records, &tenured.ends);
        assert!(opened, "premise: D's suffix opens");
        read_sweep(world, d, &mut tenured);
        let late = late_fill(world, d, plan);
        assert!(d.fill(world, 6), "premise: D publishes fill 6");
        d.capture_pass();
        d.run_until_quiet();
        assert!(world.join_fill(d, 6), "premise: D's fill is resident");
        read_sweep(world, d, &mut tenured);
        (tenured, late)
    };
    let ahead = restart_tests::shard_now(&world.records).ancestry;
    let (d, late) = serve(&mut world, taken, Source::Named, successor);
    let behind = restart_tests::shard_now(&world.records).ancestry;
    let unrecorded = ahead == behind;
    let whole = match plan.reread {
        Reread::Whole => failed_lsns.clone(),
        Reread::Failing => failed_lsns.start..failed_lsns.start,
        Reread::LastFailing => failed_lsns.start..last,
    };
    for lsn in whole {
        world.flip(block_unit(lsn));
    }
    let mut shown = later_starts(world, plan, (failed_lsns, d, late));
    shown.unrecorded = unrecorded;
    shown
}

fn later_starts(
    mut world: World,
    plan: Plan,
    (failed_lsns, d, late): (std::ops::Range<u64>, Tenured, bool),
) -> Shown {
    let (mut starts, mut opens) = (Vec::new(), Vec::new());
    let mut late = vec![late];
    for round in 0..2 {
        let started = if plan.later == Later::StandbyTakeoverThenRestart && round == 0 {
            let third = restart_tests::host();
            crate::failover::takeover::tests::designate(&world.records, Some(third));
            let (taken, _) = world.takeover(third);
            taken.map_err(|refused| format!("{refused:?}"))
        } else {
            let host = match plan.later {
                Later::OwnerRestartTwice => d_host(),
                Later::StandbyTakeoverThenRestart => restart_tests::host(),
            };
            let (restarted, _) = restart_of(&world, host);
            restarted.map_err(|refused| format!("{refused:?}"))
        };
        let started =
            started.unwrap_or_else(|refused| panic!("premise: the start behind D: {refused}"));
        let tenure = |world: &mut World, serving: &mut Serving<'_>, outcome: MetadataOutcome| {
            let mut tenured = loaded(serving, outcome);
            let (mut admitted, mut opened) = (false, Ok(false));
            if outcome == MetadataOutcome::Open {
                read_sweep(world, serving, &mut tenured);
                let ends = &tenured.ends;
                opened = serving.open_suffix_refusal(&world.records, suffix_bounds(), ends);
                if opened == Ok(true) {
                    admitted = late_fill(world, serving, plan);
                    read_sweep(world, serving, &mut tenured);
                }
            }
            (
                tenured,
                admitted,
                opened.map_err(|refused| format!("{refused:?}")),
            )
        };
        let (tenured, admitted, opened) = serve(&mut world, started, Source::Named, tenure);
        starts.push(tenured);
        late.push(admitted);
        opens.push(opened);
    }
    let judged = rule_of(world.judged()).map(|accounts| accounts.len());
    Shown {
        failed_lsns,
        d,
        later: starts,
        late,
        opens,
        unrecorded: false,
        judged,
    }
}

fn seen(plan: Plan) -> (String, Shown) {
    let shown = run(plan);
    let starts: Vec<String> = shown.later.iter().map(told).collect();
    let name = format!(
        "failed-tail: {plan:?}: failed {:?} | D: {} | later: {} | late fills {:?} | opens {:?} | judged {:?}",
        shown.failed_lsns,
        told(&shown.d),
        starts.join(" || "),
        shown.late,
        shown.opens,
        shown.judged
    );
    println!("{name}");
    for tenured in std::iter::once(&shown.d).chain(&shown.later) {
        for sweep in &tenured.sweeps {
            assert!(
                sweep.inexact.is_empty(),
                "every hit returns its label's exact bytes: {name}"
            );
        }
    }
    (name, shown)
}

fn last_sweep<'a>(name: &str, tenured: &'a Tenured) -> (&'a Hits, &'a Vec<u8>) {
    let last = tenured.sweeps.last();
    let last = last.unwrap_or_else(|| panic!("premise: the tenure serves: {name}"));
    (&last.hits, &last.missed)
}

fn stops(shown: &Shown) -> Vec<(u32, u32)> {
    let counts = shown.later.iter().map(|tenured| {
        let warm = tenured.report.warm;
        (warm.suffix_tails, warm.suffix_closed)
    });
    counts.collect()
}

const LATERS: [Later; 2] = [Later::OwnerRestartTwice, Later::StandbyTakeoverThenRestart];

#[test]
fn no_tenure_behind_a_failed_last_block_serves_a_version_its_acknowledged_invalidate_covers() {
    let mut plans = Vec::new();
    for later in LATERS {
        for invalidated in [IN_CHECKPOINT, BELOW_THE_END] {
            for covered_to in [0, 1] {
                for reread in [Reread::Whole, Reread::Failing] {
                    plans.push(Plan {
                        later,
                        invalidated,
                        covered_to,
                        reread,
                        ..BASE
                    });
                }
            }
        }
    }
    for plan in plans {
        let (name, shown) = seen(plan);
        let warm = shown.d.report.warm;
        assert_eq!(
            (warm.suffix_tails, warm.suffix_damage, warm.omitted),
            (1, 0, 1),
            "D's load takes the failed blocks for the tail and omits the covered entry: {name}"
        );
        let certified: Vec<u64> = shown.d.ends.iter().map(|end| end.1).collect();
        assert_eq!(
            certified,
            [shown.failed_lsns.start],
            "D certifies C's suffix to the first failed block: {name}"
        );
        let cut = [REPLACED, IN_CHECKPOINT, 3, 4, BELOW_THE_END];
        let kept: Vec<u8> = (cut.into_iter())
            .filter(|n| *n != plan.invalidated)
            .collect();
        let lost = vec![plan.invalidated, FILLED];
        assert_eq!(
            (&shown.d.sweeps[0].hits, &shown.d.sweeps[0].missed),
            (&firsts(&kept), &lost),
            "D answers the invalidated object and C's fill missing and the replaced object by its first \
             publication: {name}"
        );
        let mut served = firsts(&kept);
        served.extend(firsts(&[6]));
        for tenured in std::iter::once(&shown.d).chain(&shown.later) {
            assert_eq!(
                (tenured.outcome, last_sweep(&name, tenured)),
                (MetadataOutcome::Open, (&served, &lost)),
                "each tenure behind the failed blocks serves what D served, D's own fill with it, and the \
                 invalidated object misses: {name}"
            );
        }
        assert_eq!(
            stops(&shown),
            [(1, 1), (1, 2)],
            "each later load counts one tail, its last suffix's, and each closed suffix apart from it: {name}"
        );
        assert_eq!(
            shown.opens,
            [Ok(true), Ok(true)],
            "each later tenure certifies the ends of its load and records its suffix: {name}"
        );
        assert_eq!(
            shown.late, [false; 3],
            "D and each later tenure refuse a FILL of the invalidated object at the last covered version: {name}"
        );
        assert_eq!(
            shown.judged,
            Ok(4),
            "the history's rules hold over the four tenures: {name}"
        );
    }
}

#[test]
fn control_with_the_coverage_page_cleared_the_successor_serves_the_covered_version() {
    for invalidated in [IN_CHECKPOINT, BELOW_THE_END] {
        let (name, shown) = seen(Plan {
            fenced: false,
            invalidated,
            ..BASE
        });
        assert!(
            (shown.d.sweeps[0].hits).contains(&(invalidated, u64::from(invalidated))),
            "with the page cleared D serves the version C's acknowledged INVALIDATE covers: {name}"
        );
        assert!(
            shown.late[0],
            "with the page cleared D publishes a FILL of the invalidated object at the covered version: {name}"
        );
        assert_eq!(
            shown.judged,
            Err("a recorded restore of a covered version".to_string()),
            "the history's rule for a covered version fails: {name}"
        );
    }
}

#[test]
fn with_no_suffix_of_the_successor_recorded_a_later_start_applies_the_blocks_that_read_whole() {
    for later in LATERS {
        let (name, shown) = seen(Plan {
            later,
            successor: Successor::RecordsNone,
            ..BASE
        });
        let warm = shown.d.report.warm;
        assert_eq!(
            (warm.suffix_tails, warm.suffix_damage, warm.omitted),
            (1, 0, 1),
            "premise: D's load takes the failed blocks for the tail and omits the covered entry: {name}"
        );
        let offered: Vec<u64> = shown.d.ends.iter().map(|end| end.1).collect();
        assert_eq!(
            offered,
            [shown.failed_lsns.start],
            "premise: D's load offers C's end at the first failed block: {name}"
        );
        assert!(
            shown.unrecorded,
            "premise: D's tenure leaves the stored ancestry as it found it, C's certified end with it: {name}"
        );
        assert_eq!(
            (&shown.d.sweeps[0].hits, &shown.d.sweeps[0].missed),
            (
                &firsts(&[REPLACED, 3, 4, BELOW_THE_END]),
                &vec![IN_CHECKPOINT, FILLED]
            ),
            "premise: D answers C's fill missing and the replaced object by its first publication: {name}"
        );
        let replacement = relabelled(REPLACED, REPLACEMENT_VERSION).0;
        let mut served = vec![(REPLACED, replacement)];
        served.extend(firsts(&[3, 4, BELOW_THE_END, FILLED]));
        let lost = vec![IN_CHECKPOINT];
        for tenured in &shown.later {
            assert_eq!(
                (tenured.outcome, last_sweep(&name, tenured)),
                (MetadataOutcome::Open, (&served, &lost)),
                "each later start applies C's fill, REMOVE and REPLACE: {name}"
            );
        }
        let first = shown.later[0].report.warm;
        assert_eq!(
            (first.suffix_closed, first.omitted),
            (0, 0),
            "the first later load closes no suffix, and the REMOVE it applies leaves the coverage no entry to \
             omit: {name}"
        );
        assert_eq!(
            shown.judged,
            Err("a recovery restored an entry its cut never captured".to_string()),
            "the history joins C's fill to no captured cut, so its rules read the restore of that fill as one \
             no cut captured: {name}"
        );
    }
}

fn replaced_in_the_last_block(later: Later) -> Plan {
    Plan {
        later,
        reread: Reread::LastFailing,
        replaces_fill: true,
        ..BASE
    }
}

#[test]
fn a_later_start_applies_no_block_of_a_closed_suffix_whose_first_blocks_read_whole_again() {
    for later in LATERS {
        let (name, shown) = seen(replaced_in_the_last_block(later));
        let d = last_sweep(&name, &shown.d);
        assert!(
            d.1.contains(&FILLED),
            "premise: D answers C's fill missing: {name}"
        );
        for tenured in &shown.later {
            assert_eq!(
                (tenured.outcome, last_sweep(&name, tenured)),
                (MetadataOutcome::Open, d),
                "each later start serves what D served: {name}"
            );
        }
        assert_eq!(
            shown.opens,
            [Ok(true), Ok(true)],
            "each later tenure certifies the ends of its load and records its suffix: {name}"
        );
        assert_eq!(
            shown.judged,
            Ok(4),
            "the history's rules hold over the four tenures: {name}"
        );
    }
}

#[test]
fn control_with_the_closed_suffix_read_on_a_later_start_serves_a_fill_its_writer_replaced() {
    DELTA_REPLAY_PLANT.with(|plant| plant.set(Some(DeltaReplayPlant::OpenTail)));
    let (name, shown) = seen(replaced_in_the_last_block(Later::OwnerRestartTwice));
    DELTA_REPLAY_PLANT.with(|plant| plant.set(None));
    let first = (FILLED, u64::from(FILLED));
    assert!(
        last_sweep(&name, &shown.later[0]).0.contains(&first),
        "the later start serves the first publication of C's fill, whose acknowledged REPLACE stands in the \
         block that still fails (Plant::OpenTail fails here): {name}"
    );
    assert_eq!(
        shown.opens[0],
        Err("Store(Successor(Ancestry))".to_string()),
        "the record refuses the certified end that the planted load raised behind D's suffix: {name}"
    );
}
