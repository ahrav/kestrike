//! These tests check address-ordered placement against an independent unit-by-unit model.
//!
//! `Model` holds one free flag per unit and the cursor. Its fit is a unit-by-unit scan: the lowest run of `n` free
//! units that starts at or after the cursor, else the lowest run of the volume. Its cursor is the unit after the
//! last placement, and after a return it moves down while the unit below it is free.

use super::super::budget::WorkBudget;
use super::super::seeded::SplitMix64;
use super::{
    ExtentAllocator, ExtentLocator, ExtentRefusal, ExtentRoot, HeldPhase, HoldFloor, RunNode,
    index_capacity, index_table_nodes, space_words,
};

pub(super) const METADATA_UNITS: u64 = 3;
/// The full-extent charge of the volume's largest object.
const CHARGE: u64 = 59;

pub(super) struct Tables {
    units: u64,
    slots: usize,
    root: ExtentRoot,
    space: Vec<u64>,
    nodes: Vec<RunNode>,
}

impl Tables {
    pub(super) fn new(units: u64, slots: usize) -> Self {
        Self {
            units,
            slots,
            root: ExtentRoot::default(),
            space: vec![u64::MAX; space_words(units)],
            nodes: vec![RunNode::default(); index_table_nodes(slots)],
        }
    }

    pub(super) fn best_fit(&mut self) -> ExtentAllocator<'_> {
        ExtentAllocator::init(
            self.units,
            METADATA_UNITS,
            index_capacity(self.slots),
            CHARGE,
            &mut self.root,
            &mut self.space,
            &mut self.nodes,
        )
        .expect("valid tables")
    }

    pub(super) fn view(&mut self) -> ExtentAllocator<'_> {
        ExtentAllocator::attach(&mut self.root, &mut self.space, &mut self.nodes)
    }

    pub(super) fn restore(
        &mut self,
        (held, totals): (impl Iterator<Item = (u64, u64)> + Clone, (usize, usize)),
    ) -> bool {
        ExtentAllocator::restore_runs(
            (&mut self.root, &mut self.space, &mut self.nodes),
            held,
            totals,
        )
    }

    fn ordered(&mut self) -> ExtentAllocator<'_> {
        let mut allocator = self.best_fit();
        allocator.place_in_order(1);
        allocator
    }
}

struct Model {
    free: Vec<bool>,
    cursor: u64,
}

impl Model {
    fn new(units: u64) -> Self {
        Self {
            free: vec![true; units as usize],
            cursor: 0,
        }
    }

    fn scan(&self, from: u64, n: u64) -> Option<u64> {
        let mut run = 0;
        for unit in from..self.free.len() as u64 {
            run = if self.free[unit as usize] { run + 1 } else { 0 };
            if run == n {
                return Some(unit + 1 - n);
            }
        }
        None
    }

    fn fit(&self, n: u64) -> Option<u64> {
        self.scan(self.cursor, n).or_else(|| self.scan(0, n))
    }

    fn take(&mut self, start: u64, n: u64) {
        for unit in start..start + n {
            assert!(self.free[unit as usize], "the model placed on a taken unit");
            self.free[unit as usize] = false;
        }
        self.cursor = start + n;
    }

    fn give(&mut self, start: u64, n: u64) {
        for unit in start..start + n {
            self.free[unit as usize] = true;
        }
        while self.cursor > 0 && self.free[self.cursor as usize - 1] {
            self.cursor -= 1;
        }
    }
}

/// The budget holds exactly the derived bound, so a placement that counted more visits fails its debit.
pub(super) fn reserve(allocator: &mut ExtentAllocator<'_>, units: u32) -> Option<u64> {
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

pub(super) fn release(allocator: &mut ExtentAllocator<'_>, start: u64, units: u32) {
    let locator = ExtentLocator::new(start, units).expect("inside the limits");
    allocator
        .release(locator, HeldPhase::Reserved, 0)
        .expect("held");
    assert!(allocator.visits() <= allocator.bound_for(u64::from(units)));
}

/// A seeded history of reservations and returns on an ordered volume. Each call's placement or refusal and the
/// cursor behind it equal the model's. The mix keeps the volume between seven and nine tenths full, so searches
/// cross taken stretches, wrap, and meet runs that the capped index dropped.
fn history(units: u64, slots: usize, sizes: &[u32], steps: usize, seed: u64) {
    let mut tables = Tables::new(units, slots);
    let mut allocator = tables.ordered();
    let mut model = Model::new(units);
    let mut rng = SplitMix64::new(seed);
    let mut held: Vec<(u64, u32)> = Vec::new();
    let mut taken = 0u64;
    let mut filling = true;
    for step in 0..steps {
        if taken * 10 >= units * 9 {
            filling = false;
        } else if taken * 10 <= units * 7 {
            filling = true;
        }
        let place = held.is_empty() || (filling && rng.below(4) != 0) || rng.below(4) == 0;
        if place {
            let n = sizes[rng.below(sizes.len() as u64) as usize];
            let expected = model.fit(u64::from(n));
            let placed = reserve(&mut allocator, n);
            assert_eq!(placed, expected, "step {step}: {n} units, seed {seed}");
            if let Some(start) = placed {
                model.take(start, u64::from(n));
                held.push((start, n));
                taken += u64::from(n);
            }
        } else {
            let (start, mut n) = held.swap_remove(rng.below(held.len() as u64) as usize);
            // One return in two takes the held extent that adjoins this one's end with it, as one run.
            let next = (held.iter()).position(|&(other, _)| other == start + u64::from(n));
            if let Some(next) = next.filter(|_| rng.below(2) == 0) {
                n += held.swap_remove(next).1;
            }
            release(&mut allocator, start, n);
            model.give(start, u64::from(n));
            taken -= u64::from(n);
        }
        assert_eq!(allocator.cursor(), Some(model.cursor), "step {step}");
        assert!(
            model.cursor == 0 || allocator.free_in(model.cursor - 1, 1) == 0,
            "step {step}: the unit below the cursor is taken"
        );
        if step % 64 == 0 {
            allocator.check(METADATA_UNITS);
        }
    }
    allocator.check(METADATA_UNITS);
}

#[test]
fn ordered_histories_place_where_the_unit_scan_places() {
    let sizes = [2, 3, 4, 59];
    for seed in 1..=3 {
        history(500, 8, &sizes, 3000, seed);
        history(4096, 4096, &sizes, 6000, seed);
        history(4100, 64, &sizes, 6000, seed);
        history(40_000, 8, &sizes, 6000, seed);
        history(270_000, 64, &[1, 7, 59, 600], 4000, seed);
    }
}

/// Each placement on a fresh ordered volume starts where the one before it ended. The placement that the last
/// units of the volume cannot hold goes to the lowest free run, and the next one follows it.
#[test]
fn placements_adjoin_and_wrap_to_the_lowest_free_run() {
    let mut tables = Tables::new(200, 64);
    let mut allocator = tables.ordered();
    for start in [0, 59, 118] {
        assert_eq!(reserve(&mut allocator, 59), Some(start));
    }
    // Units 0..177 are taken and 177..200 are free. Units 59..118 return and become the lowest free run.
    release(&mut allocator, 59, 59);
    assert_eq!(allocator.cursor(), Some(177));
    assert_eq!(reserve(&mut allocator, 20), Some(177));
    // Three units stay free at the end, so four units wrap.
    assert_eq!(reserve(&mut allocator, 4), Some(59));
    assert_eq!(reserve(&mut allocator, 4), Some(63));
    assert_eq!(allocator.free_set(), vec![(67, 51), (197, 3)]);
    allocator.check(METADATA_UNITS);
}

/// The largest extent passes a run at the cursor that is too short for it and takes the next run that holds it,
/// here a run of 60 units, and a smaller extent placed afterwards follows it.
#[test]
fn the_largest_extent_passes_a_short_run_at_the_cursor() {
    let mut tables = Tables::new(400, 64);
    let mut allocator = tables.ordered();
    for (start, units) in [
        (0, 100),
        (100, 10),
        (110, 10),
        (120, 60),
        (180, 10),
        (190, 59),
    ] {
        assert_eq!(reserve(&mut allocator, units), Some(start));
    }
    // Units 0..249 are taken. The returns free 100..110, 120..180 and 190..249.
    release(&mut allocator, 100, 10);
    release(&mut allocator, 120, 60);
    release(&mut allocator, 190, 59);
    // The return of 190..249 ended at the cursor and joined 249..400.
    assert_eq!(allocator.cursor(), Some(190));
    for start in [190, 249, 308] {
        assert_eq!(reserve(&mut allocator, 59), Some(start));
    }
    // 367..400 holds 33 units. The largest extent wraps past the run of 10 units at 100.
    assert_eq!(reserve(&mut allocator, 59), Some(120));
    assert_eq!(reserve(&mut allocator, 1), Some(179));
    assert_eq!(reserve(&mut allocator, 2), Some(367));
    allocator.check(METADATA_UNITS);
}

/// A restore keeps the volume's placement rule. On an ordered volume the cursor starts at the first unit of the
/// longest free run, so the first placement goes there, above the lowest and smallest free run at unit 40.
#[test]
fn a_restore_keeps_the_rule_and_starts_at_the_longest_free_run() {
    let held = [(0u64, 40u64), (50, 300), (700, 1000)];
    let totals = (590, 0);
    let mut tables = Tables::new(1000, 64);
    tables.ordered();
    assert!(ExtentAllocator::restore_runs(
        (&mut tables.root, &mut tables.space, &mut tables.nodes),
        held.iter().copied(),
        totals,
    ));
    let mut allocator =
        ExtentAllocator::attach(&mut tables.root, &mut tables.space, &mut tables.nodes);
    assert_eq!(allocator.free_set(), vec![(40, 10), (300, 400)]);
    assert_eq!(allocator.cursor(), Some(300));
    assert_eq!(reserve(&mut allocator, 4), Some(300));
    assert_eq!(reserve(&mut allocator, 4), Some(304));
    allocator.check(METADATA_UNITS);

    let mut tables = Tables::new(1000, 64);
    tables.best_fit();
    assert!(ExtentAllocator::restore_runs(
        (&mut tables.root, &mut tables.space, &mut tables.nodes),
        held.iter().copied(),
        totals,
    ));
    let mut allocator =
        ExtentAllocator::attach(&mut tables.root, &mut tables.space, &mut tables.nodes);
    assert_eq!(allocator.cursor(), None);
    assert_eq!(reserve(&mut allocator, 4), Some(40));
    assert_eq!(allocator.cursor(), None);
}

/// A hold keeps its extent's units taken, as a failed write's extent stays. Placements adjoin up to the held
/// extent, and the extent that the run before it cannot hold continues behind it.
#[test]
fn placements_pass_a_held_extent() {
    let mut tables = Tables::new(400, 64);
    let mut allocator = tables.ordered();
    assert_eq!(reserve(&mut allocator, 100), Some(0));
    assert_eq!(reserve(&mut allocator, 10), Some(100));
    let held = ExtentLocator::new(100, 10).expect("inside the limits");
    assert_eq!(
        allocator.hold(held, HeldPhase::Reserved, 0, HoldFloor::default()),
        Ok(true)
    );
    release(&mut allocator, 0, 100);
    // Units 0..100 and 110..400 are free, 100..110 are held, and the cursor stands at 110.
    for start in [110, 169, 228, 287] {
        assert_eq!(reserve(&mut allocator, 59), Some(start));
    }
    // 346..400 holds 54 units, so the next extent of 59 wraps to unit 0.
    assert_eq!(reserve(&mut allocator, 59), Some(0));
    assert_eq!(reserve(&mut allocator, 30), Some(59));
    // 89..100 holds 11 units ahead of the held extent: 20 units continue behind it.
    assert_eq!(reserve(&mut allocator, 20), Some(346));
    assert_eq!(reserve(&mut allocator, 11), Some(366));
    assert_eq!(allocator.free_set(), vec![(89, 11), (377, 23)]);
    allocator.check(METADATA_UNITS);
}

/// One return of two adjoining extents covers the cursor, which stood between them: the cursor moves to the
/// first unit of the free run, and the next extent starts there.
#[test]
fn a_return_of_adjoining_extents_across_the_cursor_moves_it_to_the_run_s_start() {
    let mut tables = Tables::new(200, 64);
    let mut allocator = tables.ordered();
    for start in [0, 50, 100, 150] {
        assert_eq!(reserve(&mut allocator, 50), Some(start));
    }
    release(&mut allocator, 0, 50);
    // The volume's end holds no unit, so the next extents wrap to unit 0 and fill 0..50.
    assert_eq!(reserve(&mut allocator, 30), Some(0));
    assert_eq!(reserve(&mut allocator, 20), Some(30));
    assert_eq!(allocator.cursor(), Some(50));
    // Units 30..50 and 50..100 are two held extents on either side of the cursor.
    release(&mut allocator, 30, 70);
    assert_eq!(allocator.cursor(), Some(30));
    assert_eq!(reserve(&mut allocator, 10), Some(30));
    assert_eq!(allocator.free_set(), vec![(40, 60)]);
    allocator.check(METADATA_UNITS);
}

/// `fit_from` counts one visit per word and per sibling it reads. All 1,024 units are taken but 600..660, which
/// lie in the words of units 576 and 640 of the second chunk. From unit 0 the search reads the first chunk's
/// eight words, the second chunk's summary, and that chunk's words of units 512, 576 and 640: twelve visits. From
/// unit 700 it reads the six words from unit 640 to the volume's end and finds no run.
#[test]
fn a_search_from_a_unit_counts_its_words_and_siblings() {
    let mut tables = Tables::new(1024, 64);
    let mut allocator = tables.ordered();
    for (start, units) in [(0, 600), (600, 60), (660, 364)] {
        assert_eq!(reserve(&mut allocator, units), Some(start));
    }
    release(&mut allocator, 600, 60);
    allocator.work = 0;
    assert_eq!(allocator.fit_from(0, 59), Some(600));
    assert_eq!(allocator.work, 12);
    allocator.work = 0;
    assert_eq!(allocator.fit_from(700, 59), None);
    assert_eq!(allocator.work, 6);
}

/// A volume of 20,000,000 units has seven summary levels, the two above the fifth of two words a node. Units
/// 0..100 and 10,000,000..19,999,000 are taken and the cursor stands at unit 19,999,000 with 1,000 free units
/// behind it: an extent of 2,000 units finds no run up to the volume's end and wraps to unit 100. With units
/// 2,600..10,000,000 taken as well, the cursor stands on a taken unit at 10,000,000, and an extent of 600 units
/// goes on to the 1,000 units at the volume's end. A run of three extents with a tail takes one extent at the
/// cursor, as a fallback fit does.
#[test]
fn a_search_crosses_the_two_word_levels_and_a_run_takes_one_extent() {
    let mut tables = Tables::new(20_000_000, 64);
    let mut allocator = tables.ordered();
    for (start, units) in [(0, 100), (100, 9_999_900), (10_000_000, 9_999_000)] {
        assert_eq!(reserve(&mut allocator, units), Some(start));
    }
    release(&mut allocator, 100, 9_999_900);
    assert_eq!(allocator.cursor(), Some(19_999_000));
    assert_eq!(reserve(&mut allocator, 2000), Some(100));
    assert_eq!(reserve(&mut allocator, 500), Some(2100));
    assert_eq!(reserve(&mut allocator, 9_997_400), Some(2600));
    assert_eq!(allocator.cursor(), Some(10_000_000));
    assert_eq!(reserve(&mut allocator, 600), Some(19_999_000));
    let limit = allocator.bound_for(150) + allocator.bound_for(10);
    let mut budget = WorkBudget::new(limit);
    let run = allocator
        .reserve_run(50, 3, 0, Some((10, 0)), limit, &mut budget)
        .expect("fits");
    assert_eq!(
        (run.first.start_unit(), run.taken, run.tail.is_some()),
        (19_999_600, 1, false)
    );
    assert_eq!(allocator.cursor(), Some(19_999_650));
    allocator.check(METADATA_UNITS);
}
