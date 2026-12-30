//! The index's best fit, asked through `index_best_fit` and through `reserve`, over lists of free runs
//! the tests write.
//!
//! `index_best_fit(n)` gives the smallest indexed key at least `(n, 0)` for `n >= 1`, or `None`. Below
//! 256 units the tree mask in the root record picks the tree and its first leaf, one visit, holds the
//! key; at 256 or more a descent of tree 0 finds it, walking to the next leaf when the descent's leaf
//! holds only smaller keys.
//!
//! Each request builds a fresh `ExtentAllocator` over its own tables whose free runs are a list the test
//! writes: the run lengths in address order, each followed by one held unit, so the runs cannot join and
//! the volume holds nothing else. The premises are that the bitmap's free set and the index both equal
//! that list and the index has dropped no run. The request then asks `index_best_fit(n)` for its key and
//! its visits, reserves `n` units, and reads the free set the reservation leaves. The key's run and the
//! reservation's start are compared with a run named from the list, and the free set with the list after
//! that run gave up its first `n` units.
//!
//! The named cases: two or more nonempty exact trees at or above `n` inside one 64-length band, with the
//! shortest length present twice so the lowest start decides; exact trees in different bands; no exact
//! tree at or above `n`, where the first key of tree 0 is taken; and requests of 256 units or more that
//! pass tree 0's shorter runs. A sweep over every request length of a larger list, whose tree 0 spans
//! several leaves, compares each request with the list's shortest fitting run. The last test is a list
//! with one fitting run, where the lowest tree is the only tree.
//!
//! The cases on groups build the same lists on a volume of one part that places in groups
//! (`place_in_groups`) and name each record's start from the rule: a record of at most 8 units takes the
//! units behind the grouped record before it, or opens a group of 32 units at the low end of the best fit
//! of 8 units, and opens none in a run that holds the caller's kept run and would lose it.

use super::super::budget::WorkBudget;
use super::index::{index_nodes, key_run};
use super::{
    ExtentAllocator, ExtentRefusal, ExtentRoot, HeldPhase, RunNode, index_capacity, space_words,
};

/// Metadata units the ledger records beside the payload; the fit rule does not read them.
const METADATA_UNITS: u64 = 3;
/// The full-extent charge; the fit rule does not read it.
const CHARGE: u64 = 63;
/// Slots the index is sized for: an eighth of them is its capacity, above every list's run count.
const SLOTS: usize = 4096;

/// The free runs `lens` lays out, as `(start, len)` in address order: each run is followed by one held unit.
fn runs_of(lens: &[u32]) -> Vec<(u64, u64)> {
    let mut start = 0;
    lens.iter()
        .map(|&len| {
            let run = (start, u64::from(len));
            start += u64::from(len) + 1;
            run
        })
        .collect()
}

/// The shortest run of `runs` that holds `n` units, the lowest-starting one among equals: the smallest `(len, start)` at least `(n, 0)`.
fn shortest_fit(runs: &[(u64, u64)], n: u32) -> Option<(u64, u64)> {
    runs.iter()
        .copied()
        .filter(|run| run.1 >= u64::from(n))
        .min_by_key(|run| (run.1, run.0))
}

/// `runs` after a reservation of `n` units at the start of `taken`: that run keeps its units past the first `n`, or leaves the list when none remain.
fn after(runs: &[(u64, u64)], taken: Option<(u64, u64)>, n: u32) -> Vec<(u64, u64)> {
    let n = u64::from(n);
    runs.iter()
        .copied()
        .filter_map(|run| match taken {
            Some(taken) if taken == run => (run.1 > n).then_some((run.0 + n, run.1 - n)),
            _ => Some(run),
        })
        .collect()
}

/// What one request observed, as plain values.
#[derive(Debug, PartialEq, Eq)]
struct Taken {
    /// The run `index_best_fit(n)` named, as `(start, len)`, or `None`.
    found: Option<(u64, u64)>,
    /// The visits that lookup counted.
    visits: usize,
    /// The start of the extent `reserve` placed, or `None` for a `NoFit` refusal.
    reserved: Option<u64>,
    /// The free set the reservation left.
    free: Vec<(u64, u64)>,
}

/// Reserves `units` units under the allocator's own bound for them.
fn reserve(
    allocator: &mut ExtentAllocator<'_>,
    units: u32,
) -> Result<super::ExtentLocator, ExtentRefusal> {
    let limit = allocator.bound_for(u64::from(units));
    let mut budget = WorkBudget::new(limit);
    allocator.reserve(units, 0, limit, &mut budget)
}

/// Builds the allocator whose free runs are `runs_of(lens)` and hands it to `then` with those runs.
fn over<R>(lens: &[u32], then: impl FnOnce(&mut ExtentAllocator<'_>, &[(u64, u64)]) -> R) -> R {
    let runs = runs_of(lens);
    let units = runs.last().map_or(0, |run| run.0 + run.1 + 1);
    let capacity = index_capacity(SLOTS);
    assert!(
        runs.len() <= capacity,
        "premise: the index has room for every run"
    );
    let mut root = ExtentRoot::default();
    let mut space = vec![u64::MAX; space_words(units)];
    let mut nodes = vec![RunNode::default(); index_nodes(capacity)];
    let mut allocator = ExtentAllocator::init(
        units,
        METADATA_UNITS,
        capacity,
        CHARGE,
        &mut root,
        &mut space,
        &mut nodes,
    )
    .expect("premise: the tables are valid");

    // While one free run remains, every reservation starts where the last one ended, so the pieces tile the volume in address order; the runs are returned once every unit is held.
    let mut held = Vec::new();
    for &(start, len) in &runs {
        let run = reserve(&mut allocator, len as u32).expect("premise: the run's units are free");
        let gap = reserve(&mut allocator, 1).expect("premise: the unit after the run is free");
        assert_eq!(
            (run.start_unit(), gap.start_unit()),
            (start, start + len),
            "premise: the layout's pieces tile the volume in address order"
        );
        held.push(run);
    }
    assert_eq!(
        allocator.free_set(),
        [],
        "premise: the pieces fill the volume"
    );
    for run in held {
        allocator
            .release(run, HeldPhase::Reserved, 0)
            .expect("premise: the run's extent is held");
    }
    assert_eq!(
        allocator.free_set(),
        runs,
        "premise: the free set is the list"
    );
    assert_eq!(
        allocator.indexed_runs(),
        runs,
        "premise: the index holds every run of the list"
    );
    assert_eq!(allocator.drops(), 0, "premise: the index dropped no run");
    allocator.check(METADATA_UNITS);
    then(&mut allocator, &runs)
}

/// Builds the allocator whose free runs are `runs_of(lens)`, asks the index for the best fit of `n` units, and reserves `n` units.
fn take(lens: &[u32], n: u32) -> Taken {
    over(lens, |allocator, _| {
        allocator.work = 0;
        let found = allocator
            .index_best_fit(u64::from(n))
            .map(|found| key_run(found.key));
        let visits = allocator.work;
        let reserved = match reserve(allocator, n) {
            Ok(extent) => {
                assert_eq!(
                    extent.len_units(),
                    n,
                    "premise: the extent holds the request"
                );
                Some(extent.start_unit())
            }
            Err(ExtentRefusal::NoFit { .. }) => None,
            Err(refusal) => {
                panic!("premise: a reservation places or finds no fit, got {refusal:?}")
            }
        };
        let free = allocator.free_set();
        allocator.check(METADATA_UNITS);
        Taken {
            found,
            visits,
            reserved,
            free,
        }
    })
}

/// The starts of records of `records` units each, claimed in that order over the list `lens`, on a volume that
/// groups them where `groups`, under a kept run of `keep` units, and the free set they leave.
fn rows(lens: &[u32], (groups, keep): (bool, u64), records: &[u32]) -> (Vec<u64>, Vec<(u64, u64)>) {
    over(lens, |allocator, _| {
        if groups {
            allocator.place_in_groups();
        }
        allocator.keep_run(keep);
        let starts = records
            .iter()
            .map(|&units| {
                let record = reserve(allocator, units).expect("premise: the units are free");
                record.start_unit()
            })
            .collect();
        allocator.check(METADATA_UNITS);
        (starts, allocator.free_set())
    })
}

/// Three holes of one unit, a run of 40 units from unit 6 and a fourth hole at unit 47.
const HOLES: [u32; 5] = [1, 1, 1, 40, 1];

/// Rejects a grouping volume that keeps the best fit of one unit: four records in a row then take the four holes,
/// units 0, 2, 4 and 47, no two of which adjoin, as the volume without groups does here.
#[test]
fn one_unit_records_in_a_row_lie_side_by_side_in_the_best_fit_of_a_group_s_run() {
    let apart = rows(&HOLES, (false, 0), &[1; 4]);
    assert_eq!(
        apart,
        (vec![0, 2, 4, 47], vec![(6, 40)]),
        "premise: the best fit of one unit takes each hole"
    );
    let grouped = rows(&HOLES, (true, 0), &[1; 4]);
    assert_eq!(
        grouped,
        (
            vec![6, 7, 8, 9],
            vec![(0, 1), (2, 1), (4, 1), (10, 36), (47, 1)]
        ),
        "the first record opens its group at the low end of the one run of 8 units or more, and the holes stay"
    );
}

/// A run of 100 units from unit 0 and one of 9 from unit 101: the best fit of a group's 8 units is the shorter. Its
/// group ends where the run does, the next opens in the longer run and ends behind 32 units, and the record behind
/// it opens a third where the second left off.
#[test]
fn a_group_ends_with_its_run_or_at_32_units_and_the_next_record_opens_one_in_the_best_fit() {
    let (starts, free) = rows(&[100, 9], (true, 0), &[1; 9 + 32 + 1]);
    let expected: Vec<u64> = (101..110).chain(0..32).chain([32]).collect();
    assert_eq!(starts, expected);
    assert_eq!(free, [(33, 67)]);
}

/// Two holes of 3 units, a run of 40 units from unit 8 and a third hole of 3 units at unit 49: three records of 3
/// units and one of 2 lie side by side in the run, where the best fit of 3 units takes the holes at units 0, 4 and
/// 49. A record of 9 units, above a group's opening run, takes its best fit and joins no group.
#[test]
fn records_of_up_to_a_group_s_opening_run_join_a_group_by_their_units() {
    let lens = [3, 3, 40, 3];
    assert_eq!(
        rows(&lens, (false, 0), &[3, 3, 3]),
        (vec![0, 4, 49], vec![(8, 40)]),
        "premise: the best fit of 3 units takes each hole"
    );
    assert_eq!(
        rows(&lens, (true, 0), &[3, 3, 3, 2]),
        (vec![8, 11, 14, 17], vec![(0, 3), (4, 3), (19, 29), (49, 3)])
    );
    assert_eq!(
        rows(&lens, (true, 0), &[3, 9, 1]).0,
        [8, 11, 20],
        "the record of 9 units takes the low end of the run's rest, so the group's next unit is taken and the \
         last record opens a group behind it"
    );
    // Six records of 5 units fill 30 of a group's 32 units, and the seventh opens the next group.
    assert_eq!(
        rows(&[100], (true, 0), &[5; 7]).0,
        [0, 5, 10, 15, 20, 25, 30]
    );
}

/// A hole, a run of `run` units from unit 2 and a second hole behind it, under a kept run of 63 units.
fn beside_a_kept_run(run: u32) -> Vec<u64> {
    rows(&[1, run, 1], (true, 63), &[1; 3]).0
}

/// Rejects a volume that opens a group in the run its caller keeps: three records then take units 2, 3 and 4 of
/// the run of 64, which holds 61 units behind them, fewer than the 63 of the largest record.
#[test]
fn a_group_opens_in_no_run_that_holds_the_kept_run_and_would_hold_less_with_the_group_out() {
    assert_eq!(
        beside_a_kept_run(64),
        [0, 66 + 1, 2],
        "the two holes go first, and the third record takes the run's low unit with no group"
    );
    assert_eq!(
        beside_a_kept_run(63 + 31),
        [0, 96 + 1, 2],
        "a run one unit short of the kept run and a group"
    );
    assert_eq!(
        beside_a_kept_run(63 + 32),
        [2, 3, 4],
        "a run that holds the kept run behind a whole group"
    );
    assert_eq!(
        beside_a_kept_run(62),
        [2, 3, 4],
        "a run that holds no kept run"
    );
    assert_eq!(
        rows(&[1, 64, 1], (true, 0), &[1; 3]).0,
        [2, 3, 4],
        "no kept run"
    );
}

/// Rejects a restore that forgets the groups: the two records would take the holes at units 0 and 2.
#[test]
fn a_restored_volume_keeps_its_groups() {
    let starts = over(&HOLES, |allocator, runs| {
        allocator.place_in_groups();
        // The held units are the one unit behind each run of the list.
        let held: Vec<(u64, u64)> = runs
            .iter()
            .map(|run| (run.0 + run.1, run.0 + run.1 + 1))
            .collect();
        let tables = (
            &mut *allocator.root,
            &mut *allocator.space,
            &mut *allocator.nodes,
        );
        assert!(
            ExtentAllocator::restore_runs(tables, held.iter().copied(), (held.len(), 0)),
            "premise: the held units restore"
        );
        assert_eq!(
            allocator.free_set(),
            runs,
            "premise: the restore kept the list"
        );
        [(); 2].map(|()| {
            reserve(allocator, 1)
                .expect("premise: a unit is free")
                .start_unit()
        })
    });
    assert_eq!(starts, [6, 7]);
}

/// Requests `n` units of the list `lens` and checks that the lookup and the reservation both take the run at `expected` of the list, `None` for no fit, and leave every other run free.
fn judge(lens: &[u32], n: u32, expected: Option<usize>) {
    let runs = runs_of(lens);
    let expected = expected.map(|at| runs[at]);
    assert_eq!(
        expected,
        shortest_fit(&runs, n),
        "premise: the case names the list's shortest run that holds {n} units"
    );
    let taken = take(lens, n);
    assert_eq!(
        taken.found, expected,
        "the best fit of {n} units in {runs:?} is the smallest key at least ({n}, 0)"
    );
    assert_eq!(
        taken.reserved,
        expected.map(|run| run.0),
        "a reservation of {n} units in {runs:?} starts at the lowest start of the shortest run that holds it"
    );
    assert_eq!(
        taken.free,
        after(&runs, expected, n),
        "a reservation of {n} units in {runs:?} leaves every other run free"
    );
    if n < 256 && expected.is_some() {
        assert_eq!(
            taken.visits, 1,
            "below 256 units the tree's first leaf, one visit, holds the key"
        );
    }
}

/// Lengths 120, 70, 100, 70 and 90 share the band 64..=127, and the shortest length is there twice.
const ONE_BAND: [u32; 5] = [120, 70, 100, 70, 90];

/// With five exact trees' worth of runs in one band at or above the request, the lowest tree's first key is taken: the lower-starting of the two 70-unit runs, past the 120-unit run that starts the volume.
#[test]
fn exact_trees_in_one_band_give_the_lowest_start_of_the_shortest_run() {
    judge(&ONE_BAND, 66, Some(1));
    judge(&ONE_BAND, 70, Some(1));
}

/// A request above the band's lowest tree takes the next nonempty tree at or above it, not a higher one of the same band.
#[test]
fn a_request_above_the_lowest_tree_takes_the_next_tree_of_the_band() {
    judge(&ONE_BAND, 71, Some(4));
    judge(&ONE_BAND, 91, Some(2));
    judge(&ONE_BAND, 101, Some(0));
}

/// Lengths 200, 5, 40, 130 and 70 lie in four different bands; the 5-unit run shares the lowest band with requests it cannot hold.
const FOUR_BANDS: [u32; 5] = [200, 5, 40, 130, 70];

/// With the exact trees at or above the request in different bands, the lowest of them is taken, past shorter runs of the request's own band.
#[test]
fn exact_trees_in_different_bands_give_the_shortest_run() {
    judge(&FOUR_BANDS, 6, Some(2));
    judge(&FOUR_BANDS, 33, Some(2));
    judge(&FOUR_BANDS, 41, Some(4));
    judge(&FOUR_BANDS, 71, Some(3));
    judge(&FOUR_BANDS, 131, Some(0));
}

/// Two bands hold two lengths each, and the request's band holds none at or above it: the next band's lowest tree is taken.
#[test]
fn the_next_bands_lowest_tree_is_taken_when_the_requests_band_holds_none() {
    let lens = [250, 50, 200, 60, 130, 20, 180];
    judge(&lens, 61, Some(4));
    judge(&lens, 21, Some(1));
    judge(&lens, 131, Some(6));
    judge(&lens, 201, Some(0));
}

/// Long runs of 600, 300, 300 and 1000 units around one short run of 20: the shortest long run starts after a longer one, and is there twice.
const LONG: [u32; 5] = [600, 20, 300, 300, 1000];

/// With no exact tree at or above a request below 256 units, the first key of tree 0 is taken: the lower-starting 300-unit run.
#[test]
fn no_exact_tree_at_or_above_gives_the_first_key_of_tree_0() {
    judge(&LONG, 21, Some(2));
    judge(&LONG, 250, Some(2));
    judge(&LONG, 255, Some(2));
}

/// A request of 256 units or more takes the shortest long run that holds it, and the shorter long runs stay free.
#[test]
fn a_long_request_passes_the_shorter_runs_of_tree_0() {
    judge(&LONG, 256, Some(2));
    judge(&LONG, 300, Some(2));
    judge(&LONG, 301, Some(0));
    judge(&LONG, 400, Some(0));
    judge(&LONG, 601, Some(4));
    judge(&LONG, 1001, None);
}

/// Short runs in every band with several lengths per band, then 48 long runs of 40 lengths in an order that is neither by address nor by length, so tree 0 spans several leaves.
fn mixed() -> Vec<u32> {
    let short = [
        3, 100, 64, 255, 65, 190, 127, 128, 9, 100, 191, 3, 33, 254, 70, 129,
    ];
    let long = (0..48u32).map(|i| 256 + (i * 7 % 40) * 9);
    short.into_iter().chain(long).collect()
}

/// Over the mixed list, every request length from 1 unit to one past the longest run takes the list's shortest fitting run at its lowest start, or finds no fit past the longest.
#[test]
fn every_request_length_takes_the_lists_shortest_fit() {
    let lens = mixed();
    let runs = runs_of(&lens);
    let longest = *lens.iter().max().expect("the list holds runs");
    let mut wrong = Vec::new();
    for n in 1..=longest + 1 {
        let expected = shortest_fit(&runs, n);
        let taken = take(&lens, n);
        let one_visit = n >= 256 || expected.is_none() || taken.visits == 1;
        if taken.found != expected
            || taken.reserved != expected.map(|run| run.0)
            || taken.free != after(&runs, expected, n)
            || !one_visit
        {
            wrong.push((n, expected, taken.found, taken.reserved, taken.visits));
        }
    }
    assert!(
        wrong.is_empty(),
        "(request, the list's shortest fit, the index's best fit, the reservation's start, the lookup's visits) of each request that took another run: {:?}",
        &wrong[..wrong.len().min(8)]
    );
    assert_eq!(
        shortest_fit(&runs, longest + 1),
        None,
        "premise: the sweep ends past the longest run"
    );
}

/// One run holds the request, so the lowest nonempty tree at or above it is the only one, and the same steps take that run.
#[test]
fn sibling_a_single_fitting_run_is_taken() {
    judge(&[20, 70], 66, Some(1));
    judge(&[20, 600], 400, Some(1));
}
