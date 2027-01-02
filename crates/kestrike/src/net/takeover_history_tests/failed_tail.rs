//! C's suffix blocks above its certified end contain a fill, the REMOVE for an acknowledged INVALIDATE, and a
//! REPLACE. Those blocks fail validation when D loads.
//! The assertions expect one row failure per failing key group.

use super::held_write::durable;
use super::readmitted::{
    FillEnd, Hits, Tenured, fill_as, filled_as, firsts, hold_to, loaded, read_sweep, relabelled,
    restart_of, rule_of, told,
};
use super::*;
use crate::failover::records::CoveragePage;
use crate::storage::ReceiveError;
use crate::storage::store_tests::plant_page;
use crate::storage::warm_sim::block_unit;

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
    invalidates_fill: bool,
}

const FILLED: u8 = 9;
const IN_CHECKPOINT: u8 = 2;
const BELOW_THE_END: u8 = 5;
const REPLACED: u8 = 1;
const REPLACEMENT_VERSION: u64 = 1;
const UNCAPTURED: &str = "Restart: a recovery restored an entry its cut never captured";

const BASE: Plan = Plan {
    later: Later::OwnerRestartTwice,
    fenced: true,
    invalidated: IN_CHECKPOINT,
    covered_to: 0,
    reread: Reread::Whole,
    successor: Successor::RecordsSuffix,
    replaces_fill: false,
    invalidates_fill: false,
};

#[derive(Debug)]
struct Shown {
    failed_lsns: std::ops::Range<u64>,
    d: Tenured,
    later: Vec<Tenured>,
    /// How the late fill of D and of each later tenure ended, and `None` for a tenure that attempted none.
    late: Vec<Option<Result<(), FillEnd>>>,
    /// Whether each later tenure's reservation recorded its suffix, or the store's refusal of it as text.
    opens: Vec<Result<bool, String>>,
    /// The record's ancestry that each later start read, as `(certified, end)` of each suffix.
    recorded: Vec<Vec<(u64, u64)>>,
    unrecorded: bool,
    judged: Result<usize, String>,
    /// One line for each judgment of the history that failed ([`World::every_judgment`]).
    failed: Vec<String>,
}

fn late_fill(world: &mut World, serving: &mut Serving<'_>, plan: Plan) -> Result<(), FillEnd> {
    let label = relabelled(plan.invalidated, plan.covered_to);
    filled_as(world, serving, plan.invalidated, plan.covered_to, label)
}

fn clear_page(world: &World, n: u8) {
    let key = world.page_key(n);
    let page = store_client(&world.records).read::<CoveragePage>(key);
    let cleared = CoveragePage {
        saturated: false,
        entries: Vec::new(),
        ..page.expect("premise: the coverage page reads").into_value()
    };
    plant_page(&world.records, key, &cleared);
}

fn run(plan: Plan) -> Shown {
    let mut world = World::new(4, false);
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("premise: C's takeover");
    let owner = |world: &mut World, c: &mut Serving<'_>, outcome: MetadataOutcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        let bounds = crate::storage::checkpoint::SuffixBounds {
            step: if plan.replaces_fill { 4 } else { 2 },
            ..suffix_bounds()
        };
        let opened = c.open_suffix_under_refused_bounds(&world.records, bounds);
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
    if !plan.fenced && !plan.invalidates_fill {
        clear_page(&world, plan.invalidated);
    }

    world.designate_fresh();
    let (taken, _) = world.takeover(d_host());
    let taken = taken.expect("premise: D's takeover");
    let successor = |world: &mut World, d: &mut Serving<'_>, outcome: MetadataOutcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: D loads warm");
        let mut tenured = loaded(d, outcome);
        if plan.successor == Successor::RecordsNone {
            read_sweep(world, d, &mut tenured);
            if plan.invalidates_fill {
                let held = hold_to(d, FILLED, 0);
                assert_eq!(
                    held,
                    Ok(false),
                    "premise: D holds an INVALIDATE of C's fill, which D's index does not hold"
                );
                let mut client = store_client(&world.records);
                let acknowledged = publish(world, d, FILLED, &mut client);
                assert!(acknowledged, "premise: D acknowledges the INVALIDATE");
            }
            return (tenured, None);
        }
        let opened = d.open_suffix(&world.records);
        assert!(opened, "premise: D's suffix opens");
        read_sweep(world, d, &mut tenured);
        let late = Some(late_fill(world, d, plan));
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
    if !plan.fenced && plan.invalidates_fill {
        clear_page(&world, FILLED);
    }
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
    (failed_lsns, d, late): (std::ops::Range<u64>, Tenured, Option<Result<(), FillEnd>>),
) -> Shown {
    let (mut starts, mut opens, mut recorded) = (Vec::new(), Vec::new(), Vec::new());
    let mut late = vec![late];
    for round in 0..2 {
        let ancestry = restart_tests::shard_now(&world.records).ancestry;
        let ends = (ancestry.as_slice().iter()).map(|suffix| (suffix.certified, suffix.end));
        recorded.push(ends.collect());
        let started = if plan.later == Later::StandbyTakeoverThenRestart && round == 0 {
            let third = restart_tests::host();
            super::cycles::readmit(&mut world, third);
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
            let (mut admitted, mut opened) = (None, Ok(false));
            if outcome == MetadataOutcome::Open {
                read_sweep(world, serving, &mut tenured);
                opened = serving.open_suffix_refusal(&world.records, suffix_bounds());
                if opened == Ok(true) {
                    admitted = Some(late_fill(world, serving, plan));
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
    let failed = world.every_judgment();
    Shown {
        failed_lsns,
        d,
        later: starts,
        late,
        opens,
        recorded,
        unrecorded: false,
        judged,
        failed,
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
        each_tenure_serves_what_d_served(plan);
    }
}

/// The history of `plan`, whose successor records a suffix. D's load takes the failed blocks for the tail and
/// certifies C's suffix to the first of them, D and each later tenure open and serve what D served with D's own
/// fill, each refuses a FILL of the invalidated object at the last covered version, and the history's rules hold.
fn each_tenure_serves_what_d_served(plan: Plan) {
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
        shown.late,
        [Some(Err(FillEnd::Unready(Some(ReceiveError::Revoked)))); 3],
        "D and each later tenure reserve a FILL of the invalidated object at the last covered version and \
         refuse its bytes at the receive as revoked: {name}"
    );
    assert_eq!(
        shown.judged,
        Ok(4),
        "the history's rules hold over the four tenures: {name}"
    );
}

#[test]
fn control_with_the_coverage_page_cleared_the_successor_serves_the_covered_version() {
    let mut plans = Vec::new();
    for later in LATERS {
        for invalidated in [IN_CHECKPOINT, BELOW_THE_END] {
            for covered_to in [0, 1] {
                plans.push(Plan {
                    later,
                    fenced: false,
                    invalidated,
                    covered_to,
                    ..BASE
                });
            }
        }
    }
    for plan in plans {
        let (name, shown) = seen(plan);
        assert!(
            (shown.d.sweeps[0].hits).contains(&(plan.invalidated, u64::from(plan.invalidated))),
            "with the page cleared D serves the version C's acknowledged INVALIDATE covers: {name}"
        );
        assert_eq!(
            shown.late,
            [Some(Ok(())); 3],
            "with the page cleared D and each later tenure publish a FILL of the invalidated object at the \
             last covered version: {name}"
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
            shown.opens,
            [Ok(true), Ok(true)],
            "each later tenure certifies the ends of its load and records its suffix: {name}"
        );
        let end = shown.failed_lsns.end;
        assert_eq!(
            shown.recorded[1],
            [(end, end), (end, end + SUFFIX_STEP)],
            "the second later start reads C's suffix certified to the end of its last block, which the first \
             later load applied, and behind it the first later tenure's suffix with no block certified: {name}"
        );
        assert_eq!(
            shown.judged,
            Err("a recovery restored an entry its cut never captured".to_string()),
            "the history joins C's replacement and C's fill to no captured cut, so its rules read the restore \
             of each as one no cut captured: {name}"
        );
        assert_eq!(
            shown.failed,
            [
                format!("the rows of objects [3, {REPLACED}]: {UNCAPTURED}"),
                format!("the rows of objects [{BELOW_THE_END}, {FILLED}]: {UNCAPTURED}"),
            ],
            "that rule fails in the key group of C's replacement and in the key group of C's fill, and the \
             client judgment, the third key group, the ownership monitor, the loads' reports and the write \
             guard pass: {name}"
        );
    }
}

fn invalidated_with_no_suffix_recorded(later: Later, fenced: bool) -> (String, Shown) {
    let (name, shown) = seen(Plan {
        later,
        fenced,
        successor: Successor::RecordsNone,
        invalidates_fill: true,
        ..BASE
    });
    assert!(
        shown.unrecorded,
        "premise: D's tenure leaves the stored ancestry as it found it: {name}"
    );
    assert_eq!(
        (&shown.d.sweeps[0].hits, &shown.d.sweeps[0].missed),
        (
            &firsts(&[REPLACED, 3, 4, BELOW_THE_END]),
            &vec![IN_CHECKPOINT, FILLED]
        ),
        "premise: D answers C's fill missing, so the failed blocks alone insert it: {name}"
    );
    (name, shown)
}

#[test]
fn a_later_start_serves_no_version_that_a_successor_with_no_recorded_suffix_invalidated() {
    for later in LATERS {
        let (name, shown) = invalidated_with_no_suffix_recorded(later, true);
        let replacement = relabelled(REPLACED, REPLACEMENT_VERSION).0;
        let mut served = vec![(REPLACED, replacement)];
        served.extend(firsts(&[3, 4, BELOW_THE_END]));
        let lost = vec![IN_CHECKPOINT, FILLED];
        for tenured in &shown.later {
            assert_eq!(
                (tenured.outcome, last_sweep(&name, tenured)),
                (MetadataOutcome::Open, (&served, &lost)),
                "each later start applies C's REMOVE and REPLACE and answers C's fill missing: {name}"
            );
        }
        let first = shown.later[0].report.warm;
        assert_eq!(
            (first.suffix_closed, first.omitted),
            (0, 1),
            "the first later load closes no suffix, reads the block that inserts C's fill, and omits that \
             entry for the coverage of D's INVALIDATE: {name}"
        );
        assert_eq!(
            shown.opens,
            [Ok(true), Ok(true)],
            "each later tenure certifies the ends of its load and records its suffix: {name}"
        );
        assert_eq!(
            shown.failed,
            [format!("the rows of objects [3, {REPLACED}]: {UNCAPTURED}")],
            "the history records no capture of C's replacement, the newest version of that object ever \
             published, so its restore names no captured cut, and every other key group and every other \
             judgment passes: {name}"
        );
    }
}

#[test]
fn control_with_the_coverage_page_cleared_a_later_start_serves_the_fill_an_unrecorded_successor_invalidated()
 {
    for later in LATERS {
        let (name, shown) = invalidated_with_no_suffix_recorded(later, false);
        for tenured in &shown.later {
            let (hits, _) = last_sweep(&name, tenured);
            assert!(
                hits.contains(&firsts(&[FILLED])[0]),
                "with the page cleared behind D a later start serves the version D's acknowledged INVALIDATE \
                 covers: {name}"
            );
        }
        assert_eq!(
            shown.later[0].report.warm.omitted, 0,
            "with the page cleared the first later load omits no entry: {name}"
        );
        let covered = "History: a recorded restore of a covered version";
        let twice = "History: a publication label was published twice";
        assert_eq!(
            shown.failed,
            [
                format!("the rows of objects [3, {REPLACED}]: {UNCAPTURED}"),
                format!("the rows of objects [{IN_CHECKPOINT}, 4]: {twice}"),
                format!("the rows of objects [{BELOW_THE_END}, {FILLED}]: {covered}"),
            ],
            "the control's purpose is the third line, the restore of C's fill, which D's INVALIDATE covers; \
             the first stands as without the plant, for C's replacement, of which the history records no \
             capture; the second stands since the harness gives the late fills of both later tenures, which \
             the cleared page admits, one label, the one later label the oracle's bound leaves an object; \
             every other judgment passes: {name}"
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

/// The history of [`replaced_in_the_last_block`] under the recovery sequence `later`: D answers C's fill missing,
/// each later start opens and serves what D's last sweep served, ahead of its reservation and behind it, each
/// records its suffix, and the history's rules hold over the four tenures.
fn later_starts_serve_what_d_served(later: Later) {
    let (name, shown) = seen(replaced_in_the_last_block(later));
    let d = last_sweep(&name, &shown.d);
    assert!(
        d.1.contains(&FILLED),
        "premise: D answers C's fill missing: {name}"
    );
    for (start, tenured) in shown.later.iter().enumerate() {
        assert!(
            !tenured.sweeps.is_empty(),
            "premise: the tenure serves: {name}"
        );
        for (sweep, swept) in tenured.sweeps.iter().enumerate() {
            assert_eq!(
                (tenured.outcome, (&swept.hits, &swept.missed)),
                (MetadataOutcome::Open, d),
                "each later start serves what D served (Plant::OpenTail fails here): start {start} sweep \
                 {sweep}: {name}"
            );
        }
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

#[test]
fn a_later_start_applies_no_block_of_a_closed_suffix_whose_first_blocks_read_whole_again() {
    for later in LATERS {
        later_starts_serve_what_d_served(later);
    }
}

/// The two sides of a failed comparison of a later start's last sweep with D's, as the assertion prints them.
fn sides(later: (&Hits, &[u8]), d: (&Hits, &[u8])) -> String {
    let open = MetadataOutcome::Open;
    format!("\n  left: {:?}\n right: {:?}", (open, later), (open, d))
}

#[test]
fn control_with_the_closed_suffix_read_a_later_start_serves_a_replacement_from_the_blocks_that_read_whole_again()
 {
    let _never = crate::storage::warm_sim::caller_never_maintains(
        "the reading under the planted replay holds while no retired slot returns",
    );
    later_starts_serve_what_d_served(Later::OwnerRestartTwice);
    let failed = failure_under(DeltaReplayPlant::OpenTail, || {
        later_starts_serve_what_d_served(Later::OwnerRestartTwice);
    });
    assert!(
        failed.contains(
            "each later start serves what D served (Plant::OpenTail fails here): start 0 sweep 0: "
        ),
        "the first later start fails the witness's comparison with what D served on its first sweep, the \
         one ahead of its reservation: {failed}"
    );
    let replacement = (REPLACED, relabelled(REPLACED, REPLACEMENT_VERSION).0);
    let mut applied = vec![replacement];
    applied.extend(firsts(&[3, 4, BELOW_THE_END, 6]));
    let d = firsts(&[REPLACED, 3, 4, BELOW_THE_END, 6]);
    let lost = [IN_CHECKPOINT, FILLED];
    let read = sides((&applied, &lost), (&d, &lost));
    assert!(
        failed.contains(&read),
        "D answers the replaced object by its first publication, and the later start serves the replacement \
         that a block that reads whole again holds; both answer C's fill missing: {read}: {failed}"
    );
    assert!(
        failed.contains("| opens [Err(\"Store(Successor(Ancestry))\"), "),
        "the record refuses the certified end that the planted load raised behind D's suffix: {failed}"
    );
}

/// The history in which every failed block reads whole again behind D, run once under the replay's planted
/// `OpenTail`: the first later start applies C's fill and C's REPLACE, and the history fails at its assertion of
/// what each tenure behind the failed blocks serves.
#[test]
fn control_with_the_closed_suffix_read_a_later_start_applies_the_failed_blocks_that_read_whole_again()
 {
    let failed = failure_under(DeltaReplayPlant::OpenTail, || {
        each_tenure_serves_what_d_served(BASE);
    });
    let replacement = (REPLACED, relabelled(REPLACED, REPLACEMENT_VERSION).0);
    let mut applied = vec![replacement];
    applied.extend(firsts(&[3, 4, BELOW_THE_END, 6]));
    let d = firsts(&[REPLACED, 3, 4, BELOW_THE_END, 6]);
    let lost = [IN_CHECKPOINT, FILLED];
    let read = sides((&applied, &lost), (&d, &lost));
    assert!(
        failed.contains("each tenure behind the failed blocks serves what D served")
            && failed.contains(&read),
        "the first later start serves C's replacement, which D answered by its first publication, and both \
         answer C's fill missing: {read}: {failed}"
    );
    assert!(
        failed.contains("| opens [Err(\"Store(Successor(Ancestry))\"), "),
        "the record refuses the certified end that the planted load raised behind D's suffix: {failed}"
    );
}
