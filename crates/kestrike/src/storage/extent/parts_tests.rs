//! These tests check placement on a volume of several parts against an independent unit-by-unit model.
//!
//! `Model` treats each maximal stretch of free units within a part as one run. Its fit for `n` units below 256 is
//! the shortest run of `n` to 255 units at the lowest start, else the longest run of at least 256 units at the
//! highest start; for 256 units or more it is that longest run when it holds `n` units.

use super::super::budget::WorkBudget;
use super::super::device::IO_UNIT;
use super::super::seeded::SplitMix64;
use super::{
    ExtentAllocator, ExtentLocator, ExtentRefusal, ExtentRoot, HeldPhase, HoldFloor, RunNode,
    empty_placeable, index_capacity, index_table_nodes, parts_for, space_words,
};

const METADATA_UNITS: u64 = 3;
const CHARGE: u64 = 59;

struct Tables {
    units: u64,
    slots: usize,
    root: ExtentRoot,
    space: Vec<u64>,
    nodes: Vec<RunNode>,
}

impl Tables {
    fn new(units: u64, slots: usize) -> Self {
        Self {
            units,
            slots,
            root: ExtentRoot::default(),
            space: vec![u64::MAX; space_words(units)],
            nodes: vec![RunNode::default(); index_table_nodes(slots)],
        }
    }

    fn of_parts(&mut self, parts: u64) -> ExtentAllocator<'_> {
        let mut allocator = ExtentAllocator::init(
            self.units,
            METADATA_UNITS,
            index_capacity(self.slots),
            CHARGE,
            &mut self.root,
            &mut self.space,
            &mut self.nodes,
        )
        .expect("valid tables");
        allocator.place_in_parts(parts);
        allocator
    }

    fn restored(&mut self, held: &[(u64, u64)]) -> ExtentAllocator<'_> {
        let units: u64 = held.iter().map(|(start, end)| end - start).sum();
        let tables = (&mut self.root, &mut self.space[..], &mut self.nodes[..]);
        let restored =
            ExtentAllocator::restore_runs(tables, held.iter().copied(), (units as usize, 0));
        assert!(restored, "the held runs are valid");
        ExtentAllocator::attach(&mut self.root, &mut self.space, &mut self.nodes)
    }
}

struct Model {
    free: Vec<bool>,
    parts: u64,
}

impl Model {
    fn new(units: u64, parts: u64) -> Self {
        Self {
            free: vec![true; units as usize],
            parts,
        }
    }

    fn part(&self, unit: u64) -> u64 {
        (unit / (self.free.len() as u64 / self.parts)).min(self.parts - 1)
    }

    fn runs(&self) -> Vec<(u64, u64)> {
        let mut runs: Vec<(u64, u64)> = Vec::new();
        for unit in 0..self.free.len() as u64 {
            if !self.free[unit as usize] {
                continue;
            }
            match runs.last_mut() {
                Some((start, len))
                    if *start + *len == unit && self.part(*start) == self.part(unit) =>
                {
                    *len += 1
                }
                _ => runs.push((unit, 1)),
            }
        }
        runs
    }

    fn fit(&self, n: u64) -> Option<u64> {
        let runs = self.runs();
        let short = (runs.iter()).filter(|run| run.1 >= n && run.1 < 256);
        if let Some(&(start, _)) = short.min_by_key(|run| (run.1, run.0)) {
            return Some(start);
        }
        let long = runs.iter().filter(|run| run.1 >= 256);
        let &(start, len) = long.max_by_key(|run| (run.1, run.0))?;
        (len >= n).then_some(start)
    }

    fn placeable(&self) -> u64 {
        self.runs().iter().map(|run| run.1 / CHARGE * CHARGE).sum()
    }

    fn mark(&mut self, start: u64, n: u64, free: bool) {
        for unit in start..start + n {
            assert_ne!(self.free[unit as usize], free, "unit {unit} changes state");
            self.free[unit as usize] = free;
        }
    }
}

/// The budget holds exactly the derived bound, so a placement that counted more visits fails its debit.
fn reserve(allocator: &mut ExtentAllocator<'_>, units: u32) -> Option<u64> {
    let limit = allocator.bound_for(u64::from(units));
    let mut budget = WorkBudget::new(limit);
    match allocator.reserve(units, 0, limit, &mut budget) {
        Ok(locator) => {
            assert!(allocator.visits() <= limit, "a placement within its bound");
            assert_eq!(budget.counters().visits, allocator.visits());
            Some(locator.start_unit())
        }
        Err(ExtentRefusal::NoFit { .. }) => None,
        Err(refusal) => panic!("an unexpected refusal: {refusal:?}"),
    }
}

fn release(allocator: &mut ExtentAllocator<'_>, start: u64, units: u32) {
    let locator = ExtentLocator::new(start, units).expect("inside the limits");
    allocator
        .release(locator, HeldPhase::Reserved, 0)
        .expect("held");
    assert!(allocator.visits() <= allocator.bound_for(u64::from(units)));
}

/// A seeded history of reservations and returns on a volume of `parts` parts whose index holds every run when
/// `exact` holds. Each placement lies in free units of one part, and the placeable count equals the model's; with
/// an exact index each placement or refusal equals the model's.
fn history(units: u64, slots: usize, parts: u64, sizes: &[u32], steps: usize, seed: u64) {
    let exact = index_capacity(slots) as u64 >= units / 2;
    let mut tables = Tables::new(units, slots);
    let mut allocator = tables.of_parts(parts);
    let mut model = Model::new(units, parts);
    let mut rng = SplitMix64::new(seed);
    let mut held: Vec<(u64, u32)> = Vec::new();
    let (mut taken, mut filling) = (0u64, true);
    for step in 0..steps {
        if taken * 10 >= units * 9 {
            filling = false;
        } else if taken * 10 <= units * 7 {
            filling = true;
        }
        let place = held.is_empty() || (filling && rng.below(4) != 0) || rng.below(4) == 0;
        if place {
            let n = sizes[rng.below(sizes.len() as u64) as usize];
            let placed = reserve(&mut allocator, n);
            if exact {
                let expected = model.fit(u64::from(n));
                assert_eq!(placed, expected, "step {step}: {n} units, seed {seed}");
            }
            if let Some(start) = placed {
                let last = start + u64::from(n) - 1;
                assert_eq!(model.part(start), model.part(last), "step {step}");
                model.mark(start, u64::from(n), false);
                held.push((start, n));
                taken += u64::from(n);
            }
        } else {
            let (start, n) = held.swap_remove(rng.below(held.len() as u64) as usize);
            release(&mut allocator, start, n);
            model.mark(start, u64::from(n), true);
            taken -= u64::from(n);
        }
        assert_eq!(allocator.placeable(), model.placeable(), "step {step}");
        if step % 64 == 0 {
            allocator.check(METADATA_UNITS);
        }
    }
    assert_eq!(exact, allocator.drops() == 0, "premise: the index's drops");
    allocator.check(METADATA_UNITS);
}

#[test]
fn histories_on_volumes_of_several_parts_place_where_the_unit_scan_places() {
    let sizes = [2, 3, 4, 59];
    for seed in 1..=3 {
        history(500, 4096, 2, &sizes, 3000, seed);
        history(4096, 32_768, 8, &sizes, 6000, seed);
        history(4100, 32_768, 64, &sizes, 6000, seed);
        history(40_000, 160_000, 64, &[1, 7, 59, 600], 4000, seed);
    }
}

#[test]
fn histories_whose_index_drops_runs_keep_each_placement_in_one_part_and_the_placeable_count() {
    for seed in 1..=3 {
        history(4100, 64, 64, &[2, 3, 4, 59], 6000, seed);
        history(40_000, 8, 64, &[1, 7, 59, 600], 4000, seed);
    }
}

/// Four parts of 1,000 units hold one free run each. The longest run at the highest start takes each placement,
/// so ten-unit placements go to parts 3, 2, 1 and 0 and then again in that order.
#[test]
fn new_placements_go_round_the_parts() {
    let mut tables = Tables::new(4000, 4096);
    let mut allocator = tables.of_parts(4);
    let starts: Vec<_> = (0..8).map(|_| reserve(&mut allocator, 10)).collect();
    let expected = [3000, 2000, 1000, 0, 3010, 2010, 1010, 10];
    assert_eq!(starts, expected.map(Some));
    allocator.check(METADATA_UNITS);
}

/// Units 900..1100 are free across the edge at unit 1000. The bitmap holds them as one run and the ledger counts
/// 200 free units. The index holds a run of 100 units on each side, so the placeable count is two charges where
/// one run of 200 units holds three, the longest run reads 100 units, and 150 units find no fit.
#[test]
fn free_units_on_both_sides_of_an_edge_stay_two_runs_and_no_unit_leaves_the_ledger() {
    let mut tables = Tables::new(4000, 4096);
    drop(tables.of_parts(4));
    let mut allocator = tables.restored(&[(0, 900), (1100, 4000)]);
    let read = |allocator: &ExtentAllocator<'_>| {
        (
            allocator.free_set(),
            allocator.indexed_runs(),
            allocator.placeable(),
            allocator.longest_free_run(),
            allocator.ledger().free / IO_UNIT,
        )
    };
    let two_runs = (
        vec![(900, 200)],
        vec![(900, 100), (1000, 100)],
        2 * CHARGE,
        100,
        200,
    );
    assert_eq!(read(&allocator), two_runs);
    assert_eq!(reserve(&mut allocator, 150), None);
    assert_eq!(reserve(&mut allocator, 100), Some(900));
    assert_eq!(reserve(&mut allocator, 100), Some(1000));
    release(&mut allocator, 1000, 100);
    release(&mut allocator, 900, 100);
    assert_eq!(read(&allocator), two_runs);
    allocator.check(METADATA_UNITS);
}

/// The held units leave 20..2000 and 2020..4000 free, and each stretch crosses an edge. The restore keeps four
/// parts and cuts both stretches: runs of 980, 1,000, 980 and 1,000 units. Placements take the longest run at the
/// highest start: 3000, then 1000, then the runs of 990 units at 3010 and 1010.
#[test]
fn a_restore_keeps_the_parts_and_cuts_the_free_runs_at_their_edges() {
    let mut tables = Tables::new(4000, 4096);
    drop(tables.of_parts(4));
    let mut allocator = tables.restored(&[(0, 20), (2000, 2020)]);
    assert_eq!(
        allocator.indexed_runs(),
        vec![(20, 980), (1000, 1000), (2020, 980), (3000, 1000)]
    );
    let starts: Vec<_> = (0..4).map(|_| reserve(&mut allocator, 10)).collect();
    assert_eq!(starts, [3000, 1000, 3010, 1010].map(Some));
    allocator.check(METADATA_UNITS);
}

/// An extent placed before the volume took its parts can cross an edge. The return of units 970..1029 frees 30
/// units below the edge at 1000 and 29 above it: the index takes the longer segment, the other counts one drop,
/// and neither holds a charge. The return of 1029..1059 joins the 29 units into a run of 59 units above the edge.
#[test]
fn the_return_of_an_extent_across_an_edge_frees_a_segment_on_each_side() {
    let mut tables = Tables::new(4000, 4096);
    drop(tables.of_parts(4));
    let mut allocator = tables.restored(&[(0, 4000)]);
    release(&mut allocator, 970, 59);
    assert_eq!(allocator.free_set(), vec![(970, 59)]);
    assert_eq!(allocator.indexed_runs(), vec![(970, 30)]);
    assert_eq!((allocator.drops(), allocator.placeable()), (1, 0));
    release(&mut allocator, 1029, 30);
    assert_eq!(allocator.indexed_runs(), vec![(970, 30), (1000, 59)]);
    assert_eq!(allocator.placeable(), CHARGE);
    assert_eq!(reserve(&mut allocator, 59), Some(1000));
    allocator.check(METADATA_UNITS);
}

/// 64 parts of 1,000 units hold 64 runs of 256 units or more, which fill more than one leaf of 16 keys, so the
/// tree of long runs has one inner level. The lookup of the longest run descends it: two node reads. A volume of
/// one part reads the first leaf of that tree: one node.
#[test]
fn the_lookup_of_the_longest_of_64_runs_reads_two_index_nodes_and_the_best_fit_reads_one() {
    let mut tables = Tables::new(64_000, 4096);
    let mut allocator = tables.of_parts(64);
    allocator.work = 0;
    let found = allocator.index_part_fit(10).expect("a long run");
    assert_eq!(
        (allocator.work, found.key),
        (2, super::plan::run_key(63_000, 1000))
    );
    let mut tables = Tables::new(64_000, 4096);
    let mut allocator = tables.of_parts(1);
    allocator.work = 0;
    allocator.index_best_fit(10).expect("the volume's run");
    assert_eq!(allocator.work, 1);
}

/// A payload takes the asked parts from eight charges a part: 64 parts from 64 x 8 x 59 units. The count doubles
/// where the last part would hold `2^24 - 1` units, the length at which an index key stops holding its run's
/// length.
#[test]
fn a_payload_takes_its_parts_from_eight_charges_a_part_and_doubles_them_at_a_part_of_2_24_units() {
    assert_eq!(parts_for(64 * 8 * 59 - 1, 59, 64), 1);
    assert_eq!(parts_for(64 * 8 * 59, 59, 64), 64);
    assert_eq!(parts_for(1 << 30, 59, 1), 1);
    assert_eq!(parts_for(64 * ((1 << 24) - 2), 59, 64), 64);
    assert_eq!(parts_for(64 * ((1 << 24) - 1), 59, 64), 128);
    assert_eq!(parts_for(1 << 37, 59, 64), 64 << 8);
}

/// A part of 1,000 units holds 16 charges of 59 units, 944 units, and a last part of 1,003 units holds 17. An
/// empty volume's placeable count is the sum over its parts.
#[test]
fn an_empty_volume_s_placeable_units_sum_the_whole_charges_of_each_part() {
    assert_eq!(empty_placeable(4000, CHARGE, 1), 67 * CHARGE);
    assert_eq!(empty_placeable(4000, CHARGE, 4), 4 * 16 * CHARGE);
    assert_eq!(empty_placeable(4003, CHARGE, 4), (3 * 16 + 17) * CHARGE);
    for (units, expected) in [(4000, 4 * 16 * CHARGE), (4003, (3 * 16 + 17) * CHARGE)] {
        let mut tables = Tables::new(units, 4096);
        let allocator = tables.of_parts(4);
        assert_eq!(allocator.placeable(), expected);
        allocator.check(METADATA_UNITS);
    }
}

/// With every other extent returned, a hold of units 990..1010 leaves 990 free units in each of the four parts,
/// 16 charges each: 3,776 placeable units. One run of 990 units and one of 2,990 would hold 3,894.
#[test]
fn a_hold_s_placeable_floor_counts_the_free_units_part_by_part() {
    let floor = |placeable_units| HoldFloor {
        free_units: 0,
        placeable_units,
    };
    let locator = ExtentLocator::new(990, 20).expect("inside the limits");
    let mut tables = Tables::new(4000, 4096);
    drop(tables.of_parts(4));
    let mut allocator = tables.restored(&[(0, 4000)]);
    let held = allocator.hold(locator, HeldPhase::Reserved, 0, floor(4 * 16 * CHARGE + 1));
    assert_eq!(held, Ok(false));
    let held = allocator.hold(locator, HeldPhase::Reserved, 0, floor(4 * 16 * CHARGE));
    assert_eq!(held, Ok(true));
}
