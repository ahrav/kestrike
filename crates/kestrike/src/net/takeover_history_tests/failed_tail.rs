//! C's suffix blocks above its certified end contain a fill, the REMOVE for an acknowledged INVALIDATE, and a
//! REPLACE. Those blocks fail their header check when D loads and are readable again before D restarts or the
//! standby takes over. The control clears the INVALIDATE's coverage page before D takes over.

use super::readmitted::{
    Tenured, fill_as, firsts, hold_to, loaded, read_sweep, relabelled, restart_of, rule_of, told,
};
use super::*;
use crate::failover::records::CoveragePage;
use crate::storage::warm_sim::block_unit;

/// `Later` selects the recovery sequence after D serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Later {
    OwnerRestartTwice,
    StandbyTakeoverThenRestart,
}

const FILLED: u8 = 9;
const INVALIDATED: u8 = 2;
const REPLACED: u8 = 1;
const REPLACEMENT_VERSION: u64 = 1;

#[derive(Debug)]
struct Shown {
    failed_lsns: std::ops::Range<u64>,
    d: Tenured,
    later: Vec<Tenured>,
    judged: Result<usize, String>,
}

fn durable(serving: &Serving<'_>) -> u64 {
    let durable = serving.storage.with_suffix(|log| log.durable());
    durable.expect("premise: the capture mutex is free")
}

fn run(later: Later, fenced: bool) -> Shown {
    let mut world = World::new(4, false);
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("premise: C's takeover");
    let owner = |world: &mut World, c: &mut Serving<'_>, outcome: MetadataOutcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        let ends = c.owner.certified().unwrap_or_default();
        let opened = c.open_certifying(&world.records, &ends);
        assert!(opened, "premise: C's suffix opens");
        assert!(c.fill(world, 5), "premise: C publishes fill 5");
        c.capture_pass();
        c.run_until_quiet();
        assert!(world.join_fill(c, 5), "premise: fill 5 is resident");
        let served = c.read_all(world);
        assert_eq!(
            served,
            [1, 2, 3, 4, 5],
            "premise: C serves the cut and its fill"
        );
        let from = durable(c);
        assert!(c.fill(world, FILLED), "premise: C publishes the fill");
        let held = hold_to(c, INVALIDATED, 0);
        assert_eq!(held, Ok(true), "premise: C holds the INVALIDATE");
        let mut client = store_client(&world.records);
        let acknowledged = publish(world, c, INVALIDATED, &mut client);
        assert!(acknowledged, "premise: C acknowledges the INVALIDATE");
        let label = relabelled(REPLACED, REPLACEMENT_VERSION);
        let replaced = fill_as(world, c, REPLACED, REPLACEMENT_VERSION, label);
        assert!(replaced, "premise: C publishes the replacement");
        c.capture_pass();
        c.run_until_quiet();
        from..durable(c)
    };
    let failed_lsns = serve(&mut world, taken, Source::Named, owner);
    assert!(
        !failed_lsns.is_empty(),
        "premise: C's three changes landed in blocks {failed_lsns:?}"
    );
    for lsn in failed_lsns.clone() {
        world.flip(block_unit(lsn));
    }
    if !fenced {
        let mut client = store_client(&world.records);
        let page = (client.read::<CoveragePage>(world.page_key(INVALIDATED)))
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
        let opened = d.open_certifying(&world.records, &tenured.ends);
        assert!(opened, "premise: D's suffix opens");
        read_sweep(world, d, &mut tenured);
        assert!(d.fill(world, 6), "premise: D publishes fill 6");
        d.capture_pass();
        d.run_until_quiet();
        assert!(world.join_fill(d, 6), "premise: D's fill is resident");
        read_sweep(world, d, &mut tenured);
        tenured
    };
    let d = serve(&mut world, taken, Source::Named, successor);
    for lsn in failed_lsns.clone() {
        world.flip(block_unit(lsn));
    }

    let mut starts = Vec::new();
    for round in 0..2 {
        let started = if later == Later::StandbyTakeoverThenRestart && round == 0 {
            let third = restart_tests::host();
            crate::failover::takeover::tests::designate(&world.records, Some(third));
            let (taken, _) = world.takeover(third);
            taken.map_err(|refused| format!("{refused:?}"))
        } else {
            let host = match later {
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
            if outcome == MetadataOutcome::Open {
                let opened = serving.open_certifying(&world.records, &tenured.ends);
                assert!(opened, "premise: the tenure's suffix opens");
                read_sweep(world, serving, &mut tenured);
            }
            tenured
        };
        starts.push(serve(&mut world, started, Source::Named, tenure));
    }
    let judged = rule_of(world.judged()).map(|accounts| accounts.len());
    Shown {
        failed_lsns,
        d,
        later: starts,
        judged,
    }
}

fn seen(later: Later, fenced: bool) -> (String, Shown) {
    let shown = run(later, fenced);
    let starts: Vec<String> = shown.later.iter().map(told).collect();
    let name = format!(
        "failed-tail: {later:?} fenced {fenced}: failed {:?} | D: {} | later: {} | judged {:?}",
        shown.failed_lsns,
        told(&shown.d),
        starts.join(" || "),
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

#[test]
fn no_tenure_behind_a_failed_last_block_serves_a_version_its_acknowledged_invalidate_covers() {
    for later in [Later::OwnerRestartTwice, Later::StandbyTakeoverThenRestart] {
        let (name, shown) = seen(later, true);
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
        let kept = firsts(&[REPLACED, 3, 4, 5]);
        let lost = vec![INVALIDATED, FILLED];
        assert_eq!(
            (&shown.d.sweeps[0].hits, &shown.d.sweeps[0].missed),
            (&kept, &lost),
            "D answers the invalidated object and C's fill missing and the replaced object by its first \
             publication: {name}"
        );
        let served = firsts(&[REPLACED, 3, 4, 5, 6]);
        for tenured in std::iter::once(&shown.d).chain(&shown.later) {
            let last = tenured.sweeps.last();
            let last = last.unwrap_or_else(|| panic!("premise: the tenure serves: {name}"));
            assert_eq!(
                (tenured.outcome, &last.hits, &last.missed),
                (MetadataOutcome::Open, &served, &lost),
                "each tenure behind the failed blocks serves what D served, and the invalidated object misses: \
                 {name}"
            );
        }
        let stops: Vec<(u32, u32)> = (shown.later.iter())
            .map(|tenured| {
                let warm = tenured.report.warm;
                (warm.suffix_tails, warm.suffix_closed)
            })
            .collect();
        assert_eq!(
            stops,
            [(1, 1), (1, 2)],
            "each later load counts one tail, its last suffix's, and each closed suffix apart from it: {name}"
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
    let (name, shown) = seen(Later::OwnerRestartTwice, false);
    assert!(
        shown.d.sweeps[0].hits.contains(&(INVALIDATED, 2)),
        "with the page cleared D serves the version C's acknowledged INVALIDATE covers: {name}"
    );
    assert_eq!(
        shown.judged,
        Err("a recorded restore of a covered version".to_string()),
        "the history's rule for a covered version fails: {name}"
    );
}
