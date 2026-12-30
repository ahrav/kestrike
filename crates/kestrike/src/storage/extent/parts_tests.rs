//! These tests check placement on a volume of several parts against an independent model.
//!
//! `Model` treats each maximal free stretch within a part as one run. For a request of `n` units, a short run has length `n..256` and a long one 256 units or more. `fits` names the runs a placement may take, the volume's shortest short run first, which the lookup takes where its visits end. The parts are asked in cyclic order from `next`: the first that holds a run gives its shortest short run, or its longest long run where it holds no short one. A part whose long run is not among the volume's eight longest, which the leaf that the lookup reads always holds, can be passed. Ties break by lowest start, and among long runs by highest. If the volume has no short run that fits, `fits` admits the longest run of at least `max(n, 256)` units, breaking ties by highest start.
//!
//! A payload of 48 GiB behind the fixture's prefix of three units takes eight parts. A share is 6 GiB, three periods of 2 GiB, so the stride is one step of 256 MiB more, 1,638,400 units, and part `b` starts at `b * STRIDE - 3`. Part 0 holds 1,638,397 units, parts 1 to 6 hold 1,638,400 each and part 7 the remaining 1,114,115.

use std::collections::BTreeMap;

use super::super::budget::WorkBudget;
use super::super::device::IO_UNIT;
use super::super::seeded::SplitMix64;
use super::allocator_tests::snapshot;
use super::ordered_tests::{CHARGE, METADATA_UNITS, Tables, release, reserve};
use super::parts::{PERIOD_UNITS, part_around, part_begin, part_count};
use super::plan::SATURATED;
use super::{
    ExtentAllocator, ExtentLocator, ExtentRefusal, ExtentRoot, HeldPhase, HoldFloor, RunNode,
    empty_placeable, index_capacity,
};

const GIB: u64 = (1 << 30) / IO_UNIT as u64;
const UNITS: u64 = 48 * GIB;
/// A payload that eight does not divide, five units past eight shares of 1,763,037 units; a share is no whole
/// number of steps, and the stride is 27 steps, 1,769,472 units.
const UNEVEN_UNITS: u64 = 14_104_301;
const _: () = assert!(UNEVEN_UNITS % 8 == 5 && UNEVEN_UNITS / 8 == 1_763_037);
/// Units from one part's begin to the next on the payload of 48 GiB: a share of 6 GiB and one step of 256 MiB.
const STRIDE: u64 = 1_638_400;
/// The first unit of part 1.
const EDGE: u64 = STRIDE - 3;

impl Tables {
    /// A fresh volume whose configuration asks for `asked` parts.
    fn parted(&mut self, asked: u64) -> ExtentAllocator<'_> {
        let count = part_count(self.units, asked);
        let mut allocator = self.best_fit();
        if count > 1 {
            allocator.place_in_parts(count);
        }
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

/// The first units of the parts of a payload of `units` units that asks for `asked` parts.
fn begins(units: u64, asked: u64) -> Vec<u64> {
    let count = part_count(units, asked);
    (0..count)
        .map(|part| part_begin(units, METADATA_UNITS, count, part))
        .collect()
}

struct Model {
    units: u64,
    begins: Vec<u64>,
    /// Each taken extent's length by its first unit.
    taken: BTreeMap<u64, u64>,
    next: usize,
    group: (u64, u64),
}

impl Model {
    fn new(units: u64, asked: u64) -> Self {
        Self {
            units,
            begins: begins(units, asked),
            taken: BTreeMap::new(),
            next: 0,
            group: (0, 0),
        }
    }

    fn free(&self, unit: u64) -> bool {
        let below = self.taken.range(..=unit).next_back();
        unit < self.units && below.is_none_or(|(&at, &len)| at + len <= unit)
    }

    fn take(&mut self, start: u64, n: u64) {
        if n == 1 && self.begins.len() > 1 {
            let (next, left) = self.group;
            let part_end = self.begins.get(self.part(start) + 1);
            let room = part_end.unwrap_or(&self.units) - start;
            self.group = match left > 0 && start == next {
                true => (next + 1, left - 1),
                false => (start + 1, room.min(32) - 1),
            };
        }
        self.taken.insert(start, n);
        self.next = (self.part(start) + 1) % self.begins.len();
    }

    fn part(&self, unit: u64) -> usize {
        self.begins
            .iter()
            .rposition(|&begin| begin <= unit)
            .unwrap()
    }

    fn runs(&self) -> Vec<(u64, u64)> {
        let mut runs = Vec::new();
        let mut free = 0;
        let taken = self.taken.iter().map(|(&start, &len)| (start, len));
        for (start, len) in taken.chain([(self.units, 0)]) {
            while free < start {
                let edge = self.begins.get(self.part(free) + 1).copied();
                let end = start.min(edge.unwrap_or(self.units));
                runs.push((free, end - free));
                free = end;
            }
            free = start + len;
        }
        runs
    }

    fn fits(&self, n: u64) -> Vec<u64> {
        let (next, left) = self.group;
        if n == 1 && left > 0 && self.free(next) && !self.free(next - 1) {
            return vec![next];
        }
        let runs = self.runs();
        let longest = runs.iter().map(|run| run.1).max().unwrap_or(0);
        let n = match n == 1 && self.begins.len() > 1 {
            true => longest.clamp(1, 8),
            false => n,
        };
        let best = |part: Option<usize>| {
            let short = runs.iter().filter(|run| run.1 >= n && run.1 < 256);
            let short = short.filter(|run| part.is_none_or(|part| self.part(run.0) == part));
            short.min_by_key(|run| (run.1, run.0)).copied()
        };
        let mut long: Vec<(u64, u64)> = runs.iter().filter(|run| run.1 >= 256).copied().collect();
        let Some(volume) = best(None) else {
            let longest = (long.iter()).max_by_key(|run| (self.counted(**run), run.1, run.0));
            return longest
                .filter(|run| run.1 >= n)
                .map(|run| run.0)
                .into_iter()
                .collect();
        };
        long.sort_unstable_by_key(|run| std::cmp::Reverse((run.1, run.0)));
        let mut fits = vec![volume.0];
        for step in 0..self.begins.len() {
            let part = (self.next + step) % self.begins.len();
            if let Some(short) = best(Some(part)) {
                fits.push(short.0);
                break;
            }
            let own = long.iter().position(|run| self.part(run.0) == part);
            fits.extend(own.map(|at| long[at].0));
            if own.is_some_and(|at| at < 8) {
                break;
            }
        }
        fits
    }

    /// The units a long run counts for the choice: its length, and for the run that ends at the payload's end
    /// the units from its start to the last part's even end, one stride past that part's first unit.
    fn counted(&self, (start, len): (u64, u64)) -> u64 {
        let count = self.begins.len() as u64;
        if count == 1 || start + len != self.units {
            return len;
        }
        part_begin(self.units, METADATA_UNITS, count, count).saturating_sub(start)
    }

    fn placeable(&self) -> u64 {
        self.runs().iter().map(|run| run.1 / CHARGE * CHARGE).sum()
    }

    fn short_units(&self, below: u64) -> u64 {
        let runs = self.runs();
        let short = runs.iter().filter(|run| run.1 < below);
        short.map(|run| run.1).sum()
    }
}

/// A seeded history of reservations and returns that keeps 300 to 600 extents on a volume that asks for `asked`
/// parts. Each placement lies in free units of one part, and the placeable count equals the model's. With `exact`,
/// the index holds every run and each placement equals the model's. With `counted`, one step in four counts a
/// record out or in at a drawn unit, so the placements follow the counts and only the invariants are held.
fn history(units: u64, asked: u64, slots: usize, sizes: &[u32], steps: usize, seed: u64) {
    counted_history(units, asked, slots, sizes, (steps, seed), false);
}

fn counted_history(
    units: u64,
    asked: u64,
    slots: usize,
    sizes: &[u32],
    (steps, seed): (usize, u64),
    counted: bool,
) {
    let exact = index_capacity(slots) >= 1024 && !counted;
    let mut tables = Tables::new(units, slots);
    let mut allocator = tables.parted(asked);
    let mut model = Model::new(units, asked);
    let mut rng = SplitMix64::new(seed);
    let mut held: Vec<(u64, u32)> = Vec::new();
    let mut filling = true;
    let mut turned = 0;
    for step in 0..steps {
        if held.len() >= 600 {
            filling = false;
        } else if held.len() <= 300 {
            filling = true;
        }
        if counted && rng.below(4) == 0 {
            let unit = rng.below(units);
            match rng.below(3) {
                0 => allocator.record_in(unit),
                _ => allocator.record_out(unit),
            }
        }
        let place = held.is_empty() || (filling && rng.below(4) != 0) || rng.below(4) == 0;
        if place {
            let n = sizes[rng.below(sizes.len() as u64) as usize];
            let placed = reserve(&mut allocator, n);
            if exact {
                let fits = model.fits(u64::from(n));
                let admitted = placed.is_some_and(|start| fits.contains(&start));
                assert!(
                    admitted || (placed.is_none() && fits.is_empty()),
                    "step {step}: {n} units at {placed:?}, the model's {fits:?}, seed {seed}"
                );
                turned += usize::from(placed != fits.first().copied());
            }
            let start = placed.expect("a volume that is nearly empty holds the extent");
            let last = start + u64::from(n) - 1;
            assert_eq!(model.part(start), model.part(last), "step {step}");
            let below = model.taken.range(..=last).next_back();
            let clear = below.is_none_or(|(&at, &len)| at + len <= start);
            assert!(clear, "step {step}: the placement takes free units");
            model.take(start, u64::from(n));
            held.push((start, n));
        } else {
            let (start, n) = held.swap_remove(rng.below(held.len() as u64) as usize);
            release(&mut allocator, start, n);
            model.taken.remove(&start);
        }
        assert_eq!(allocator.placeable(), model.placeable(), "step {step}");
        for below in [2, 5, 59, 63] {
            assert_eq!(
                allocator.short_units(below),
                model.short_units(below),
                "step {step}: the free units in runs under {below} units"
            );
        }
        if step % 512 == 0 {
            allocator.check(METADATA_UNITS);
        }
    }
    assert!(
        !exact || turned > steps / 100,
        "premise: {turned} placements took a run that the volume's lowest run of the shortest length is not"
    );
    let dropped = index_capacity(slots) < 1024;
    assert_eq!(
        dropped,
        allocator.drops() != 0,
        "premise: the index's drops"
    );
    allocator.check(METADATA_UNITS);
}

/// The count is a choice alone: with counts raised and lowered at drawn units through a history, each placement
/// still lies in free units of one part within its bound, and the placeable count and the tables' invariants
/// hold, on an index that holds every run and on one that drops runs.
#[test]
fn histories_with_drawn_counts_keep_every_invariant() {
    for seed in 1..=3 {
        counted_history(UNITS, 8, 8192, &[2, 3, 4, 59], (6000, seed), true);
        counted_history(UNEVEN_UNITS, 8, 64, &[2, 3, 4, 59], (6000, seed), true);
        counted_history(1024 * GIB, 8, 8192, &[1, 7, 59, 600], (2000, seed), true);
    }
}

/// The first leaf contains only part 0 runs, so selecting part 2 requires looking beyond it. The second
/// reservation selects part 2 regardless of whether the allocator counts the first record out.
#[test]
fn two_records_in_a_row_take_two_parts_where_the_first_leaf_holds_one_part_s_runs() {
    let runs = |part: u64, count: u64| (0..count).map(move |run| (part * STRIDE + 100 * run, 59));
    let free: Vec<(u64, u64)> = runs(0, 20).chain(runs(2, 3)).collect();
    for counted in [true, false] {
        let mut tables = Tables::new(UNITS, 4096);
        tables.parted(8);
        let mut allocator = tables.restored(&held_around(UNITS, &free));
        assert_eq!(reserve(&mut allocator, 59), Some(0));
        if counted {
            allocator.record_out(0);
        }
        assert_eq!(reserve(&mut allocator, 59), Some(2 * STRIDE));
        allocator.check(METADATA_UNITS);
        let mut taken = vec![0, 2 * STRIDE];
        for _ in 2..free.len() {
            taken.push(reserve(&mut allocator, 59).expect("a free run of 59 units"));
            allocator.check(METADATA_UNITS);
        }
        taken.sort_unstable();
        let starts: Vec<u64> = free.iter().map(|run| run.0).collect();
        assert_eq!(taken, starts, "each run is taken once");
        assert_eq!(reserve(&mut allocator, 59), None);
    }
}

#[test]
fn a_window_s_turn_names_a_part_on_several_parts_whose_runs_are_short() {
    let mut tables = Tables::new(UNITS, 4096);
    assert_eq!(tables.parted(1).turn_part(0), None, "one part by best fit");
    let mut ordered = tables.parted(1);
    ordered.place_in_order(1);
    assert_eq!(ordered.turn_part(0), None, "one part in address order");
    assert_eq!(tables.parted(8).turn_part(0), None, "runs of 256 units");
    let free = [
        (100, 59),
        (EDGE + 100, 30),
        (EDGE + 300, 45),
        (EDGE + 500, 45),
        (2 * STRIDE, 1),
    ];
    tables.parted(8);
    let mut allocator = tables.restored(&held_around(UNITS, &free));
    let turns = [0, 1, 7, 9].map(|from| allocator.turn_part(from));
    assert_eq!(turns, [Some(0), Some(1), Some(7), Some(1)]);
    allocator.record_out(EDGE);
    assert_eq!(allocator.turn_part(1), Some(2), "part 1 has a record out");
    let range = |part: u64| {
        (
            part_begin(UNITS, METADATA_UNITS, 8, part),
            part_begin(UNITS, METADATA_UNITS, 8, part + 1),
        )
    };
    assert_eq!(allocator.part_longest(0), (range(0), Some((100, 59))));
    assert_eq!(
        allocator.part_longest(1),
        (range(1), Some((EDGE + 300, 45)))
    );
    assert_eq!(allocator.part_longest(2), (range(2), Some((2 * STRIDE, 1))));
    assert_eq!(allocator.part_longest(3), (range(3), None));
    allocator.check(METADATA_UNITS);
}

#[test]
fn a_lookup_whose_work_ends_takes_the_run_of_the_first_leaf() {
    let free = [(100, 10), (200, 11), (300, 12), (EDGE + 100, 13)];
    for (slots, start) in [(4096, EDGE + 100), (256, 100)] {
        let mut tables = Tables::new(UNITS, slots);
        tables.parted(8);
        let mut allocator = tables.restored(&held_around(UNITS, &free));
        allocator.record_out(0);
        assert_eq!(reserve(&mut allocator, 10), Some(start), "{slots} slots");
        allocator.check(METADATA_UNITS);
    }
}

#[test]
fn histories_on_volumes_of_eight_parts_place_where_the_model_places() {
    for seed in 1..=3 {
        history(UNITS, 8, 8192, &[2, 3, 4, 59], 6000, seed);
        history(384 * GIB, 8, 8192, &[1, 7, 59, 600], 4000, seed);
        history(UNEVEN_UNITS, 8, 8192, &[2, 3, 4, 59], 6000, seed);
    }
}

/// 40 GiB take four parts and 13 GiB two.
#[test]
fn histories_on_volumes_of_four_and_of_two_parts_place_where_the_model_places() {
    for (units, parts) in [(40 * GIB, 4), (13 * GIB + 5, 2)] {
        assert_eq!(begins(units, 8).len(), parts, "premise");
        for seed in 1..=3 {
            history(units, 8, 8192, &[2, 3, 4, 59], 6000, seed);
            history(units, 8, 64, &[1, 7, 59, 600], 4000, seed);
            counted_history(units, 8, 8192, &[2, 3, 4, 59], (6000, seed), true);
        }
    }
}

#[test]
fn histories_whose_index_drops_runs_keep_each_placement_in_one_part_and_the_placeable_count() {
    for seed in 1..=3 {
        history(UNITS, 8, 64, &[2, 3, 4, 59], 6000, seed);
        history(384 * GIB, 8, 64, &[1, 7, 59, 600], 4000, seed);
    }
}

#[test]
fn new_placements_go_round_the_parts() {
    let mut tables = Tables::new(UNITS, 4096);
    let mut allocator = tables.parted(8);
    let starts: Vec<_> = (0..14).map(|_| reserve(&mut allocator, 10)).collect();
    let round = [6, 5, 4, 3, 2, 1, 7].map(|part| part * STRIDE - 3);
    let expected: Vec<u64> = (round.iter().copied().chain([0]))
        .chain(round.iter().take(6).map(|start| start + 10))
        .collect();
    assert_eq!(starts, expected.into_iter().map(Some).collect::<Vec<_>>());
    allocator.check(METADATA_UNITS);
}

/// 200 units are free across the edge between parts 0 and 1. The bitmap holds them as one run of 200 units and the
/// ledger counts 200 free units. The index holds a run of 100 units on each side, so the placeable count is two
/// charges where one run of 200 units holds three, the longest run of a part reads 100 units, and 150 units find
/// no fit.
#[test]
fn free_units_on_both_sides_of_an_edge_stay_two_runs_and_no_unit_leaves_the_ledger() {
    let mut tables = Tables::new(UNITS, 4096);
    tables.parted(8);
    let mut allocator = tables.restored(&[(0, EDGE - 100), (EDGE + 100, UNITS)]);
    let read = |allocator: &ExtentAllocator<'_>| {
        (
            allocator.free_set(),
            allocator.indexed_runs(),
            allocator.placeable(),
            (allocator.longest_free_run(), allocator.longest_part_run()),
            (allocator.ledger().free / IO_UNIT) as u64,
        )
    };
    let two_runs = (
        vec![(EDGE - 100, 200)],
        vec![(EDGE - 100, 100), (EDGE, 100)],
        2 * CHARGE,
        (200, 100),
        200,
    );
    assert_eq!(read(&allocator), two_runs);
    let before = snapshot(&allocator);
    assert_eq!(reserve(&mut allocator, 150), None);
    assert!(
        snapshot(&allocator) == before,
        "a refused request changes nothing"
    );
    assert_eq!(reserve(&mut allocator, 100), Some(EDGE - 100));
    assert_eq!(reserve(&mut allocator, 100), Some(EDGE));
    release(&mut allocator, EDGE, 100);
    release(&mut allocator, EDGE - 100, 100);
    assert_eq!(read(&allocator), two_runs);
    allocator.check(METADATA_UNITS);
}

#[test]
fn a_paced_fill_gives_each_half_of_a_period_half_of_its_records() {
    let units = 49 * GIB;
    let mut tables = Tables::new(units, 4096);
    let mut allocator = tables.parted(8);
    let even = part_begin(units, METADATA_UNITS, 8, 8);
    assert_eq!(even - units, PERIOD_UNITS / 2 - 3, "premise: the even end");
    let mut low = 0;
    for record in 1..=(units - 8 * GIB) / 59 {
        let start = reserve(&mut allocator, 59).expect("free units");
        low += u64::from((METADATA_UNITS + start) % PERIOD_UNITS < PERIOD_UNITS / 2);
        if record % 4096 == 0 {
            let level = (2007..=2089).contains(&low);
            assert!(level, "{low} of the 4,096 records to record {record}");
            low = 0;
        }
    }
    allocator.check(METADATA_UNITS);
}

/// The parts of a smaller payload keep the two halves of a period level as well: of each 4,096 records of a fill into
/// an empty volume of 40 GiB, and of one of 13 GiB, each half takes 2,048 and 41 at the most either way. The wrong
/// form, one stream, puts each 4,096 records whole into one half, since they are 944 MiB.
#[test]
fn a_paced_fill_of_four_and_of_two_parts_gives_each_half_of_a_period_half_of_its_records() {
    for units in [40 * GIB, 13 * GIB] {
        let mut tables = Tables::new(units, 4096);
        let mut allocator = tables.parted(8);
        let mut low = 0;
        for record in 1..=(units - 6 * GIB) / 59 {
            let start = reserve(&mut allocator, 59).expect("free units");
            low += u64::from((METADATA_UNITS + start) % PERIOD_UNITS < PERIOD_UNITS / 2);
            if record % 4096 == 0 {
                let level = (2007..=2089).contains(&low);
                assert!(
                    level,
                    "{units} units: {low} of the 4,096 records to record {record}"
                );
                low = 0;
            }
        }
        allocator.check(METADATA_UNITS);
    }
}

/// The held units are the first 20 of the payload and the first 20 of part 2, so the free units below part 2 cross
/// one edge and those above it five. The restore keeps eight parts and cuts both stretches: part 0 keeps
/// 1,638,377 free units, part 2 keeps 1,638,380, and parts 1, 3, 4, 5 and 6 are whole. Placements take the whole
/// parts from the highest start down.
#[test]
fn a_restore_keeps_the_parts_and_cuts_the_free_runs_at_their_edges() {
    let mut tables = Tables::new(UNITS, 4096);
    tables.parted(8);
    let second = 2 * STRIDE - 3;
    let mut allocator = tables.restored(&[(0, 20), (second, second + 20)]);
    let whole = |part: u64| (part * STRIDE - 3, STRIDE);
    let runs = vec![
        (20, EDGE - 20),
        whole(1),
        (second + 20, STRIDE - 20),
        whole(3),
        whole(4),
        whole(5),
        whole(6),
        (7 * STRIDE - 3, 1_114_115),
    ];
    assert_eq!(allocator.indexed_runs(), runs);
    let starts: Vec<_> = (0..5).map(|_| reserve(&mut allocator, 10)).collect();
    assert_eq!(starts, [6, 5, 4, 3, 1].map(|part| Some(whole(part).0)));
    allocator.check(METADATA_UNITS);
}

/// An index of two entries restores four free runs: 300 units on each side of the edge between parts 0 and 1, and
/// runs of 500 and 400 units in part 2. It keeps the two largest runs of the parts, 500 and 400 units, and counts
/// the two of 300 as drops. Ranked as one run of 600 units across the edge, the stretch would take an entry ahead
/// of the run of 400.
#[test]
fn a_restore_ranks_the_runs_of_the_parts_for_a_full_index() {
    let mut tables = Tables::new(UNITS, 16);
    tables.parted(8);
    let (b, c) = (2 * STRIDE + 1000, 2 * STRIDE + 2000);
    let held = [
        (0, EDGE - 300),
        (EDGE + 300, b),
        (b + 500, c),
        (c + 400, UNITS),
    ];
    let allocator = tables.restored(&held);
    assert_eq!(allocator.indexed_runs(), vec![(b, 500), (c, 400)]);
    assert_eq!(allocator.drops(), 2);
    assert_eq!(allocator.placeable(), (5 + 5 + 8 + 6) * CHARGE);
    allocator.check(METADATA_UNITS);
    // An index of one entry: 30 units on each side of the edge and 59 units further up. The run of 59 is the
    // longest of a part, the one charge of the 119 free units, and a request of 59 units takes it.
    let mut tables = Tables::new(UNITS, 8);
    tables.parted(8);
    let free = [(EDGE - 30, 60), (EDGE + 1000, 59)];
    let mut allocator = tables.restored(&held_around(UNITS, &free));
    assert_eq!(allocator.indexed_runs(), vec![(EDGE + 1000, 59)]);
    assert_eq!((allocator.drops(), allocator.placeable()), (2, CHARGE));
    assert_eq!(allocator.ledger().free / IO_UNIT, 119);
    assert_eq!(reserve(&mut allocator, 59), Some(EDGE + 1000));
    allocator.check(METADATA_UNITS);
}

/// An extent placed before the volume took its parts can cross an edge. The return of 59 units around the edge
/// frees 29 units below it and 30 above: the index takes both segments within the return's bound, and neither
/// holds a charge. The return of the 30 units below them joins a run of 59 units that ends at the edge.
#[test]
fn the_return_of_an_extent_across_an_edge_frees_a_segment_on_each_side() {
    let mut tables = Tables::new(UNITS, 4096);
    tables.parted(8);
    let mut allocator = tables.restored(&[(0, UNITS)]);
    release(&mut allocator, EDGE - 29, 59);
    assert_eq!(allocator.free_set(), vec![(EDGE - 29, 59)]);
    assert_eq!(allocator.indexed_runs(), vec![(EDGE - 29, 29), (EDGE, 30)]);
    assert_eq!((allocator.drops(), allocator.placeable()), (0, 0));
    release(&mut allocator, EDGE - 59, 30);
    assert_eq!(allocator.indexed_runs(), vec![(EDGE - 59, 59), (EDGE, 30)]);
    assert_eq!(allocator.placeable(), CHARGE);
    assert_eq!(reserve(&mut allocator, 59), Some(EDGE - 59));
    allocator.check(METADATA_UNITS);
}

/// Twenty free runs of 300 units and more stand in eight parts' index: more than one leaf of 16 keys, so the tree
/// of long runs has one inner level. The lookup of the longest run, the run of 400 units, reads the root and one
/// leaf. On one part the best fit for the same request reads the first leaf alone.
#[test]
fn the_lookup_of_the_longest_of_twenty_runs_reads_two_index_nodes_and_the_best_fit_reads_one() {
    let mut free: Vec<(u64, u64)> = (0..20).map(|run| (1000 * run, 300)).collect();
    free[7].1 = 400;
    let mut tables = Tables::new(UNITS, 4096);
    tables.parted(8);
    let mut allocator = tables.restored(&held_around(UNITS, &free));
    allocator.work = 0;
    let found = allocator.index_part_fit(10).expect("a long run");
    let longest = super::plan::run_key(7000, 400);
    assert_eq!((allocator.work, found.key), (2, longest));
    let mut tables = Tables::new(UNITS, 4096);
    tables.parted(1);
    let mut allocator = tables.restored(&held_around(UNITS, &free));
    allocator.work = 0;
    allocator.index_best_fit(10).expect("a run");
    assert_eq!(allocator.work, 1);
}

/// An index of one entry on a payload of eight parts drops every run but its largest. With the largest run taken
/// whole the index is empty, and the longest run of a part reads the units that the bitmap's longest stretch
/// holds in its first part, here the run of 40 units, where the bitmap's longest run is 40 as well. A placement
/// of 40 units then finds that run behind the index miss.
#[test]
fn an_empty_index_reads_the_longest_run_of_a_part_from_the_bitmap() {
    let mut tables = Tables::new(UNITS, 8);
    tables.parted(8);
    let mut allocator = tables.restored(&[(0, 100), (140, 1000), (1059, UNITS)]);
    assert_eq!(allocator.indexed_runs(), vec![(1000, 59)]);
    assert_eq!(allocator.drops(), 1);
    assert_eq!(reserve(&mut allocator, 59), Some(1000));
    assert!(allocator.indexed_runs().is_empty());
    assert_eq!(allocator.longest_run_at(), Some((100, 40)));
    assert_eq!(
        (allocator.longest_free_run(), allocator.longest_part_run()),
        (40, 40)
    );
    assert_eq!(allocator.run_bound(), 40, "behind a drop, the bitmap's run");
    assert_eq!(reserve(&mut allocator, 40), Some(100));
    assert_eq!(allocator.longest_run_at(), None);
    allocator.check(METADATA_UNITS);
}

/// The held ranges that leave exactly the runs `free`, which stand in address order, free on `units` units.
fn held_around(units: u64, free: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let ends = free.iter().map(|&(start, len)| start + len);
    let starts = free.iter().map(|run| run.0).chain([units]);
    let held = [0].into_iter().chain(ends).zip(starts);
    held.filter(|(start, end)| start < end).collect()
}

/// An index of one entry keeps the run of 70 units in part 2 and drops three: 40 units on each side of the edge
/// between parts 0 and 1, one stretch of 80 in the bitmap, and 59 units further up in part 1. With the run of 70
/// taken, a request of 59 units misses the index, reads the stretch of 80, whose two segments hold 40 units each,
/// and goes on to the run of 59. A request of 41 units then passes the stretch and finds no further one, and
/// each segment takes a request of 40.
#[test]
fn an_index_miss_passes_a_stretch_across_an_edge_whose_segments_are_short() {
    let long = 2 * STRIDE - 3 + 500;
    let free = [(EDGE - 40, 80), (EDGE + 1000, 59), (long, 70)];
    let mut tables = Tables::new(UNITS, 8);
    tables.parted(8);
    let mut allocator = tables.restored(&held_around(UNITS, &free));
    assert_eq!(allocator.indexed_runs(), vec![(long, 70)]);
    assert_eq!(allocator.drops(), 3);
    assert_eq!(reserve(&mut allocator, 70), Some(long));
    assert_eq!(reserve(&mut allocator, 59), Some(EDGE + 1000));
    assert_eq!(reserve(&mut allocator, 41), None);
    assert_eq!(allocator.free_set(), vec![(EDGE - 40, 80)]);
    assert_eq!(reserve(&mut allocator, 40), Some(EDGE - 40));
    assert_eq!(reserve(&mut allocator, 40), Some(EDGE));
    allocator.check(METADATA_UNITS);
}

/// On 384 GiB in eight parts, a stretch of 80 free units lies across each of the seven edges, 40 on each side,
/// and a run of 59 units stands behind the last. A request of 59 units that misses the index of one entry reads
/// the stretches in address order. The bound of 236 leaves its searches 119 visits behind an offer of 5 and the
/// summary update of 112, and the searches from one edge to the next, 48 GiB on, pass them ahead of the run.
/// So the request is refused and nothing changes. The search ends with the first stretch behind its share: at
/// most 98 visits of one further search, at six summary levels of eight children over chunks of eight words,
/// and 50 of its run-end read, 267 in all.
#[test]
fn an_index_miss_past_many_edge_stretches_ends_inside_the_work_bound() {
    let units = 384 * GIB;
    let edges = begins(units, 8);
    let last = edges[7];
    let mut free: Vec<(u64, u64)> = edges[1..].iter().map(|edge| (edge - 40, 80)).collect();
    free.extend([(last + 1000, 59), (last + 2000, 70)]);
    let mut tables = Tables::new(units, 8);
    tables.parted(8);
    let mut allocator = tables.restored(&held_around(units, &free));
    assert_eq!(allocator.bound_for(59), 236, "premise: the bound");
    assert_eq!(reserve(&mut allocator, 70), Some(last + 2000));
    assert_eq!(allocator.free_set(), free[..8]);
    let before = snapshot(&allocator);
    assert_eq!(reserve(&mut allocator, 59), None);
    assert!(allocator.visits() <= 267, "{} visits", allocator.visits());
    assert!(
        snapshot(&allocator) == before,
        "a refused request changes nothing"
    );
    allocator.check(METADATA_UNITS);
}

/// A payload of 512 GiB that asks for eight parts has a share of 64 GiB, `2^24` units, and a stride one step of
/// 256 MiB longer. Parts 0 to 6 hold a free run longer than the `2^24 - 1` units an index key's length field
/// counts, so their seven keys hold one length and the runs take turns by part; part 7 holds the remaining
/// 16,318,467 units. The free units hold 2,274,876 charges of 59 units, 4 past a multiple of 8, so the turn
/// begins at part 4 and steps one part down with each record of 59 units: parts 4 down to 0.
#[test]
fn runs_of_2_24_units_and_more_take_turns_by_part() {
    let stride = (1 << 24) + 65_536;
    let mut tables = Tables::new(512 * GIB, 4096);
    let mut allocator = tables.parted(8);
    assert_eq!(allocator.part_of(512 * GIB - 1).0, 7 * stride - 3);
    let starts: Vec<_> = (0..14).map(|_| reserve(&mut allocator, 59)).collect();
    let b = |part: u64| part * stride - 3;
    let expected = [
        b(4),
        b(3),
        b(2),
        b(1),
        0,
        b(7),
        b(6),
        b(5),
        b(4) + 59,
        b(3) + 59,
        b(2) + 59,
        b(1) + 59,
        59,
        b(7) + 59,
    ];
    assert_eq!(starts, expected.map(Some));
    allocator.check(METADATA_UNITS);
}

/// On the same fresh volume the turn stands at part 4. With a record out in part 4 the turn goes to part 5, the
/// first part at or after it with no record out.
#[test]
fn a_part_with_a_record_out_gives_its_turn_to_the_next_part() {
    let stride = (1 << 24) + 65_536;
    let mut tables = Tables::new(512 * GIB, 4096);
    let mut allocator = tables.parted(8);
    allocator.record_out(4 * stride);
    assert_eq!(reserve(&mut allocator, 59), Some(5 * stride - 3));
    allocator.check(METADATA_UNITS);
}

/// On 2 TiB in eight parts, parts 0 to 5 hold three free runs of `2^24 + 100` units each: 18 keys of one
/// length, more than one leaf of 16. The free units hold 5,118,503 charges of 59 units, 7 past a multiple of 8.
/// The turns of parts 7 and 6, which hold no such run, take the largest key, the third run of part 5; the turns
/// of parts 5 down to 0 take each part's lowest run, also where its key stands in the tree's first leaf.
#[test]
fn the_turn_reaches_a_part_whose_long_runs_stand_in_an_earlier_leaf() {
    let (units, len) = (2048 * GIB, (1 << 24) + 100);
    let stride = (1 << 26) + 65_536;
    let b = |part: u64| (part * stride).saturating_sub(3);
    let free: Vec<(u64, u64)> = (0..6)
        .flat_map(|part| (0..3).map(move |run| (b(part) + run * (len + 1000), len)))
        .collect();
    let mut tables = Tables::new(units, 4096);
    tables.parted(8);
    let mut allocator = tables.restored(&held_around(units, &free));
    assert_eq!(allocator.part_of(b(5)), (b(5), b(6)), "premise: the parts");
    let starts: Vec<_> = (0..8).map(|_| reserve(&mut allocator, 59)).collect();
    let third = b(5) + 2 * (len + 1000);
    let expected = [third, third + 59, b(5), b(4), b(3), b(2), b(1), 0];
    assert_eq!(starts, expected.map(Some));
    allocator.check(METADATA_UNITS);
}

/// Eight parts of a fresh volume hold one run each: parts 1 to 6 a stride, part 0 three units less, part 7 the
/// rest. With a record out in parts 6 and 5, a new record goes to part 3, the longest run among the parts with
/// zero records out across their half of the period; with one record out in each of parts 0 through 6, the allocator selects part 7,
/// the shortest. With two out in parts 0 to
/// 6 and one in part 7 it goes to part 7 again, and with every part at two it goes to part 6, the most units
/// among equals.
#[test]
fn a_new_record_goes_to_the_part_with_the_fewest_records_out_and_then_the_most_units() {
    let part = |part: u64| (part * STRIDE).saturating_sub(3);
    let mut tables = Tables::new(UNITS, 4096);
    let mut allocator = tables.parted(8);
    allocator.record_out(part(6));
    allocator.record_out(part(5) + 1000);
    assert_eq!(allocator.records_out(), [0, 0, 0, 0, 0, 1, 1, 0]);
    assert_eq!(reserve(&mut allocator, 59), Some(part(3)));
    for index in 0..5 {
        allocator.record_out(part(index));
    }
    assert_eq!(reserve(&mut allocator, 59), Some(part(7)));
    for index in 0..8 {
        allocator.record_out(part(index));
    }
    assert_eq!(allocator.records_out(), [2, 2, 2, 2, 2, 2, 2, 1]);
    assert_eq!(reserve(&mut allocator, 59), Some(part(7) + 59));
    allocator.record_out(part(7));
    assert_eq!(reserve(&mut allocator, 59), Some(part(6)));
    allocator.check(METADATA_UNITS);
}

#[test]
fn a_new_record_goes_to_the_half_with_the_fewer_records_out() {
    let part = |part: u64| (part * STRIDE).saturating_sub(3);
    let mut tables = Tables::new(UNITS, 4096);
    let mut allocator = tables.parted(8);
    allocator.record_out(part(6));
    allocator.record_out(part(6));
    assert_eq!(reserve(&mut allocator, 59), Some(part(3)));
    (0..3).for_each(|_| allocator.record_out(part(0)));
    assert_eq!(reserve(&mut allocator, 59), Some(part(5)));
    allocator.record_out(part(5));
    assert_eq!(reserve(&mut allocator, 59), Some(part(4)));
    for unit in [part(6), part(6), part(0), part(0), part(0), part(5)] {
        allocator.record_in(unit);
    }
    assert_eq!(reserve(&mut allocator, 59), Some(part(6)));
    allocator.check(METADATA_UNITS);
}

/// Free runs of 59 units stand in parts 0, 3 and 5, one leaf of the tree of that length. With no record out a
/// request of 59 units takes the lowest start, as the best fit does. With a record out in part 0 it takes part
/// 3's run, and with one more in part 3 it takes part 5's. With one out in each of the three parts the lowest
/// start is the choice again.
#[test]
fn a_record_that_fits_a_short_run_takes_the_run_of_its_length_in_the_part_with_the_fewest_out() {
    let runs = [100, 3 * STRIDE + 100, 5 * STRIDE + 100];
    let fresh = |out: &[u64]| {
        let mut tables = Tables::new(UNITS, 4096);
        tables.parted(8);
        let free: Vec<(u64, u64)> = runs.iter().map(|&start| (start, 59)).collect();
        let mut allocator = tables.restored(&held_around(UNITS, &free));
        out.iter().for_each(|&unit| allocator.record_out(unit));
        let placed = reserve(&mut allocator, 59);
        allocator.check(METADATA_UNITS);
        placed
    };
    assert_eq!(fresh(&[]), Some(runs[0]));
    assert_eq!(fresh(&[50]), Some(runs[1]));
    assert_eq!(fresh(&[50, 3 * STRIDE]), Some(runs[2]));
    assert_eq!(fresh(&[50, 3 * STRIDE, 5 * STRIDE]), Some(runs[0]));
}

/// A full volume where part 0 holds a free run of 200 units, part 2 one of 100 and one of 1,000, part 3 one of 30 and
/// each other part one of 1,000. Records of 59 units go round the parts that hold a run for one: each takes the
/// part's own short run where it has one and the start of its long run elsewhere, part 2 its long run once 41 units
/// are left of the short one, and part 3 none. With a record out in every such part but part 6 the next goes to part
/// 6, though part 0 still holds a short run.
///
/// A lookup that takes a short run of any part ahead of the long ones gives part 0 the first record and part 2 the
/// second, and then part 0 again.
#[test]
fn records_go_round_the_parts_where_one_part_holds_a_short_run_and_the_others_long_ones() {
    let begins = begins(UNITS, 8);
    let long = |part: usize| begins[part] + 100;
    let short = |part: usize| begins[part] + 5_000;
    let mut free = vec![(short(0), 200), (short(2), 100), (short(3), 30)];
    free.extend([1, 2, 4, 5, 6, 7].map(|part| (long(part), 1_000)));
    free.sort_unstable();
    let mut tables = Tables::new(UNITS, 4096);
    tables.parted(8);
    let mut allocator = tables.restored(&held_around(UNITS, &free));
    let rounds = [
        [
            short(0),
            long(1),
            short(2),
            long(4),
            long(5),
            long(6),
            long(7),
        ],
        [
            short(0) + 59,
            long(1) + 59,
            long(2),
            long(4) + 59,
            long(5) + 59,
            long(6) + 59,
            long(7) + 59,
        ],
    ];
    for (round, starts) in rounds.into_iter().enumerate() {
        for start in starts {
            assert_eq!(reserve(&mut allocator, 59), Some(start), "round {round}");
        }
    }
    for part in [0, 1, 2, 4, 5, 7] {
        allocator.record_out(begins[part]);
    }
    assert_eq!(reserve(&mut allocator, 59), Some(long(6) + 118));
    allocator.check(METADATA_UNITS);
}

/// Part 2 holds a free run of 1,000 units with three records out, and part 4 one of 300 units with none. A
/// request of 400 units takes part 2's run, the one run of the leaf that holds it, and a request longer than
/// both is refused as before. A request of 59 units then takes part 4's run, the shorter one, since its part
/// has no record out.
#[test]
fn a_part_with_records_out_takes_a_record_where_it_alone_holds_a_run() {
    let (busy, idle) = (2 * STRIDE + 500, 4 * STRIDE + 500);
    let mut tables = Tables::new(UNITS, 4096);
    tables.parted(8);
    let free = [(busy, 1000), (idle, 300)];
    let mut allocator = tables.restored(&held_around(UNITS, &free));
    (0..3).for_each(|_| allocator.record_out(busy));
    assert_eq!(reserve(&mut allocator, 2000), None);
    assert_eq!(reserve(&mut allocator, 400), Some(busy));
    assert_eq!(reserve(&mut allocator, 59), Some(idle));
    assert_eq!(allocator.records_out(), [0, 0, 3, 0, 0, 0, 0, 0]);
    allocator.check(METADATA_UNITS);
}

/// Two free runs of 59 units stand in one leaf, at unit 100 of part 0 and at part 1's first unit, and a record
/// is out in part 0. Under the bound of an extent of 59 units the request takes part 1's run, whose units lie
/// in two chunks of the bitmap. Under a limit of 48 visits, which funds the take at unit 100 and not the other,
/// the leaf's own order stands and the request takes unit 100 inside its limit.
#[test]
fn a_limit_below_the_span_s_bound_keeps_the_leaf_s_own_order() {
    for (funded, start) in [(true, EDGE), (false, 100)] {
        let mut tables = Tables::new(UNITS, 4096);
        tables.parted(8);
        let free = [(100, 59), (EDGE, 59)];
        let mut allocator = tables.restored(&held_around(UNITS, &free));
        allocator.record_out(50);
        let limit = if funded { allocator.bound_for(59) } else { 48 };
        let mut budget = WorkBudget::new(limit);
        let placed = allocator.reserve(59, 0, limit, &mut budget);
        assert_eq!(placed.map(|locator| locator.start_unit()), Ok(start));
        assert!(allocator.visits() <= limit, "{} visits", allocator.visits());
        assert_eq!(budget.counters().visits, allocator.visits());
        allocator.check(METADATA_UNITS);
    }
}

/// A part's count stops at 255 and at zero, and no reservation, return or hold moves it. A volume of one part
/// counts nothing, by best fit and in address order, where the root's word stays the search's cursor.
#[test]
fn the_count_of_records_out_stops_at_255_and_at_zero_and_one_part_counts_nothing() {
    let mut tables = Tables::new(UNITS, 4096);
    let mut allocator = tables.parted(8);
    (0..300).for_each(|_| allocator.record_out(EDGE));
    assert_eq!(allocator.records_out(), [0, 255, 0, 0, 0, 0, 0, 0]);
    let placed = reserve(&mut allocator, 59).expect("a fresh volume");
    release(&mut allocator, placed, 59);
    assert_eq!(allocator.records_out(), [0, 255, 0, 0, 0, 0, 0, 0]);
    (0..300).for_each(|_| allocator.record_in(EDGE + 7));
    allocator.record_in(0);
    assert_eq!(allocator.records_out(), [0; 8]);
    allocator.record_out(EDGE);
    let restored = tables.restored(&[(0, 100)]);
    assert_eq!(restored.records_out(), [0; 8], "a restart counts from zero");
    for ordered in [false, true] {
        let mut tables = Tables::new(UNITS, 4096);
        let mut allocator = tables.best_fit();
        if ordered {
            allocator.place_in_order(1);
        }
        let before = snapshot(&allocator);
        allocator.record_out(EDGE);
        assert!(
            snapshot(&allocator) == before,
            "one part counts no record out"
        );
        allocator.record_in(0);
        assert!(
            snapshot(&allocator) == before,
            "one part counts no record in"
        );
        assert_eq!(allocator.records_out(), [0; 8]);
    }
}

/// The panic's text of `call` on a view of `tables`, which leaves the root, the space words and the index nodes
/// as they stood.
fn refused(tables: &mut Tables, call: impl FnOnce(&mut ExtentAllocator<'_>)) -> String {
    let view = |tables: &mut Tables| {
        let (root, space, nodes) = (&mut tables.root, &mut tables.space, &mut tables.nodes);
        snapshot(&ExtentAllocator::attach(root, space, nodes))
    };
    let before = view(tables);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let (root, space, nodes) = (&mut tables.root, &mut tables.space, &mut tables.nodes);
        call(&mut ExtentAllocator::attach(root, space, nodes));
    }));
    assert!(view(tables) == before, "a refused call changed the tables");
    let panic = caught.expect_err("the call is refused");
    let text = panic.downcast_ref::<String>().cloned();
    text.unwrap_or_else(|| (*panic.downcast_ref::<&str>().expect("a panic's text")).to_owned())
}

/// A share of 48 GiB less one unit holds no three periods at eight parts, so the allocator refuses the count
/// ahead of any change, and takes it on a payload of 48 GiB.
#[test]
fn a_part_count_whose_share_holds_no_three_periods_is_refused() {
    let mut tables = Tables::new(UNITS - 1, 4096);
    tables.parted(1);
    let text = refused(&mut tables, |allocator| allocator.place_in_parts(8));
    assert!(text.contains("takes no 8 parts"), "{text}");
    let mut tables = Tables::new(UNITS, 4096);
    tables.parted(1).place_in_parts(8);
    assert_eq!(tables.parted(8).part_of(0), (0, EDGE));
}

/// Address order keeps one cursor over one part, so it refuses a volume that has its parts, and a volume in
/// address order refuses parts, each with the tables unchanged.
#[test]
fn address_order_and_several_parts_refuse_each_other() {
    let mut tables = Tables::new(UNITS, 4096);
    tables.parted(8);
    let text = refused(&mut tables, |allocator| allocator.place_in_order(1));
    assert!(text.contains("one part"), "{text}");
    tables.best_fit().place_in_order(1);
    let text = refused(&mut tables, |allocator| allocator.place_in_parts(8));
    assert!(text.contains("takes its parts once"), "{text}");
}

/// A count that no payload takes is refused as well, with the tables unchanged.
#[test]
fn a_part_count_other_than_one_two_four_and_eight_is_refused() {
    let mut tables = Tables::new(512 * GIB, 4096);
    tables.parted(1);
    for count in [0, 3, 5, 6, 7, 12, 16, 32, 64] {
        let text = refused(&mut tables, |allocator| allocator.place_in_parts(count));
        assert!(text.contains(&format!("takes no {count} parts")), "{text}");
    }
}

/// Free units end at the edge between parts 0 and 1, with two more free above it: one stretch in the bitmap. A
/// reservation of two extents of 59 units with a tail of three stays in part 0. Its run of 100 units holds one
/// extent. Its run of 120 holds both and no tail, since two units stay in the part. With 121 free units below
/// the edge the tail ends at the edge.
#[test]
fn a_run_reservation_and_its_tail_stay_inside_the_part_of_their_run() {
    for (below, taken, tail) in [(100, 1, None), (120, 2, None), (121, 2, Some(EDGE - 3))] {
        let mut tables = Tables::new(UNITS, 4096);
        tables.parted(8);
        let mut allocator = tables.restored(&[(0, EDGE - below), (EDGE + 2, UNITS)]);
        let limit = allocator.bound_for(121) + allocator.bound_for(3);
        let mut budget = WorkBudget::new(limit);
        let run = allocator
            .reserve_run(59, 2, 0, Some((3, 0)), limit, &mut budget)
            .expect("the run of the part holds an extent");
        assert_eq!((run.first.start_unit(), run.taken), (EDGE - below, taken));
        assert_eq!(run.tail.map(|tail| tail.start_unit()), tail);
        assert_eq!(budget.counters().visits, allocator.visits());
        let kept = below - 59 * u64::from(taken) - if tail.is_some() { 3 } else { 0 };
        let mut free = vec![(EDGE, 2)];
        if kept > 0 {
            free.insert(0, (EDGE - kept, kept));
        }
        assert_eq!(allocator.indexed_runs(), free);
        assert_eq!(allocator.ledger().free / IO_UNIT, (kept + 2) as usize);
        allocator.check(METADATA_UNITS);
    }
}

/// A run reservation of three extents of 10 units and a tail of five takes part 4's run of `2^24 - 1` units and
/// more, where the turn of the fresh volume stands for the extents and for the tail alike, and the next
/// placement, 35 units on and inside the same charge of free units, follows them.
#[test]
fn a_run_reservation_and_its_tail_take_one_run_of_2_24_units() {
    let stride = (1 << 24) + 65_536;
    let mut tables = Tables::new(512 * GIB, 4096);
    let mut allocator = tables.parted(8);
    let limit = allocator.bound_for(35) + allocator.bound_for(5);
    let mut budget = WorkBudget::new(limit);
    let run = allocator
        .reserve_run(10, 3, 0, Some((5, 0)), limit, &mut budget)
        .expect("part 4's run");
    assert_eq!((run.first.start_unit(), run.taken), (4 * stride - 3, 3));
    assert_eq!(
        run.tail.map(|tail| tail.start_unit()),
        Some(4 * stride + 27)
    );
    assert_eq!(reserve(&mut allocator, 10), Some(4 * stride + 32));
    allocator.check(METADATA_UNITS);
}

/// On a fresh volume of eight parts, an extent of 63 units and its tail of 59 take part 6's run together, the
/// fit of each ahead of the take, and a reservation of 59 units behind them takes part 5.
#[test]
fn a_record_s_tail_stays_in_the_part_of_its_extents() {
    let part = |part: u64| part * STRIDE - 3;
    let mut tables = Tables::new(UNITS, 4096);
    let mut allocator = tables.parted(8);
    let limit = allocator.bound_for(122) + allocator.bound_for(59);
    let mut budget = WorkBudget::new(limit);
    let run = allocator
        .reserve_run(63, 1, 0, Some((59, 0)), limit, &mut budget)
        .expect("a fresh volume");
    let tail = run.tail.map(|tail| tail.start_unit());
    assert_eq!(
        (run.first.start_unit(), tail),
        (part(6), Some(part(6) + 63))
    );
    assert_eq!(reserve(&mut allocator, 59), Some(part(5)));
}

/// 300 units are free below the edge and 280 above it: one stretch of 580 units in the bitmap and two runs of
/// the index, which has dropped none, so the run bound is 300. A request of 400 units reads the root summary and
/// the index's one leaf, finds the longest run short and is refused with no read behind the edge.
#[test]
fn a_request_longer_than_the_longest_run_of_a_part_is_refused_in_two_visits() {
    let mut tables = Tables::new(UNITS, 4096);
    tables.parted(8);
    let mut allocator = tables.restored(&held_around(UNITS, &[(EDGE - 300, 580)]));
    assert_eq!(
        allocator.indexed_runs(),
        vec![(EDGE - 300, 300), (EDGE, 280)]
    );
    assert_eq!(
        (allocator.longest_free_run(), allocator.run_bound()),
        (580, 300)
    );
    assert_eq!(reserve(&mut allocator, 400), None);
    assert_eq!(allocator.visits(), 2);
}

/// An index of one entry holds the run of 70 units and drops the two segments of a stretch of 80 across the
/// edge. With the run of 70 taken, a request of 45 units misses the index and takes the 45 lowest units of the
/// segment of 50: at the edge where 30 units of the stretch lie below it, and 50 units below the edge where 30
/// lie above it. The five units left enter the index inside their part.
#[test]
fn an_index_miss_takes_the_segment_that_holds_the_request_on_either_side_of_an_edge() {
    let long = 2 * STRIDE - 3 + 500;
    for (below, start, rest) in [(30, EDGE, EDGE + 45), (50, EDGE - 50, EDGE - 5)] {
        let mut tables = Tables::new(UNITS, 8);
        tables.parted(8);
        let free = [(EDGE - below, 80), (long, 70)];
        let mut allocator = tables.restored(&held_around(UNITS, &free));
        assert_eq!(reserve(&mut allocator, 70), Some(long));
        assert!(
            allocator.indexed_runs().is_empty(),
            "premise: an index miss"
        );
        assert_eq!(allocator.drops(), 2, "premise: dropped runs");
        assert_eq!(reserve(&mut allocator, 45), Some(start));
        assert_eq!(allocator.indexed_runs(), vec![(rest, 5)]);
        allocator.check(METADATA_UNITS);
    }
}

/// With no run of 256 units or more, the longest run of a part is the first key of the highest exact tree that
/// holds a run. The trees of 200, 70 and 10 units lie in three words of the tree mask.
#[test]
fn the_longest_run_of_a_part_comes_from_the_highest_exact_tree_that_holds_a_run() {
    let free = [(100, 10), (1000, 200), (2000, 70), (3000, 200)];
    let mut tables = Tables::new(UNITS, 4096);
    tables.parted(8);
    let mut allocator = tables.restored(&held_around(UNITS, &free));
    assert_eq!(allocator.longest_run_at(), Some((1000, 200)));
    assert_eq!(reserve(&mut allocator, 200), Some(1000));
    assert_eq!(reserve(&mut allocator, 200), Some(3000));
    assert_eq!(allocator.longest_run_at(), Some((2000, 70)));
    assert_eq!(reserve(&mut allocator, 70), Some(2000));
    assert_eq!(allocator.longest_run_at(), Some((100, 10)));
    assert_eq!(reserve(&mut allocator, 10), Some(100));
    assert_eq!(
        (allocator.longest_run_at(), allocator.run_bound()),
        (None, 0)
    );
}

/// On the payload that eight parts do not divide, a hold of part 1's first 59 units leaves part 1 with 29,990
/// charges, parts 0 and 2 to 6 with 29,991 each and the last part with 29,118: 239,054 charges.
#[test]
fn a_hold_at_a_part_s_first_unit_counts_its_floor_on_a_payload_that_the_parts_do_not_divide() {
    let floor = |charges: u64| HoldFloor {
        free_units: 0,
        placeable_units: charges * CHARGE,
    };
    let locator = ExtentLocator::new(1_769_472 - 3, 59).expect("inside the limits");
    let mut tables = Tables::new(UNEVEN_UNITS, 4096);
    tables.parted(8);
    let mut allocator = tables.restored(&[(0, UNEVEN_UNITS)]);
    let held = allocator.hold(locator, HeldPhase::Reserved, 0, floor(239_055));
    assert_eq!(held, Ok(false));
    let held = allocator.hold(locator, HeldPhase::Reserved, 0, floor(239_054));
    assert_eq!(held, Ok(true));
}

/// Asserts the rule of the begins for `count` parts of a payload. Parts 1 and up start a stride apart, the stride
/// is the least length at or above the share that is an odd number of steps past whole periods, the device
/// address of each start is a whole number of steps, the `count` starts stand at `count` different steps, every
/// part but the first and the last spans the stride, and the last part is longer than one period and passes the
/// stride by fewer than `count` units and the prefix's units past a step. Each part's range, read at its first and its last unit, is the part's own.
fn assert_begins(payload_units: u64, offset_units: u64, count: u64) {
    assert_eq!(part_count(payload_units, 8), count, "{payload_units} units");
    let begins: Vec<u64> = (0..count)
        .map(|part| part_begin(payload_units, offset_units, count, part))
        .collect();
    let (step, share) = (PERIOD_UNITS / count, payload_units / count);
    let stride = begins[1] + offset_units % step;
    assert!(share <= stride && stride - share < 2 * step, "{stride}");
    assert_eq!(stride % PERIOD_UNITS % (2 * step), step, "{stride}");
    assert_eq!(begins[0], 0);
    let mut steps = vec![offset_units % PERIOD_UNITS / step];
    for pair in begins[1..].windows(2) {
        assert_eq!(pair[1] - pair[0], stride);
    }
    for &begin in &begins[1..] {
        let phase = (offset_units + begin) % PERIOD_UNITS;
        assert_eq!(phase % step, 0, "the part at {begin}");
        steps.push(phase / step);
    }
    steps.sort_unstable();
    assert_eq!(steps, (0..count).collect::<Vec<u64>>());
    let last = payload_units - begins[count as usize - 1];
    assert!(
        PERIOD_UNITS < last && last < stride + count + offset_units % step,
        "{last}"
    );
    let ends = begins.iter().skip(1).chain([&payload_units]);
    for (&begin, &end) in begins.iter().zip(ends) {
        for unit in [begin, begin + 1, end - 1] {
            let around = part_around(payload_units, offset_units, count, unit);
            assert_eq!(around, (begin, end), "unit {unit}");
        }
    }
}

/// Three volume sizes: a payload of 384 GiB behind a prefix of 16 units, a drive of 59 GB behind a prefix of
/// 300,000 units, whose first unit stands past the middle of a period, and a drive of 7.5 TB behind a prefix
/// that ends one unit short of a period. The count divides neither drive's units.
#[test]
fn each_part_begins_at_its_own_step_of_2_gib_on_three_volume_sizes() {
    assert_begins(384 * GIB, 16, 8);
    assert_begins(59_000_000_000 / IO_UNIT as u64 - 300_000, 300_000, 8);
    assert_begins(7_500_000_000_000 / IO_UNIT as u64, PERIOD_UNITS - 1, 8);
    // A share of 27 steps on a payload that eight parts do not divide, behind a prefix of one step: each part
    // begins exactly at its share.
    assert_begins(8 * 1_769_472 + 5, 65_536, 8);
    assert_eq!(part_begin(8 * 1_769_472 + 5, 65_536, 8, 3), 3 * 1_769_472);
    // Worked by hand for the first size: a share is 48 GiB, 24 whole periods, so the stride is one step of
    // 256 MiB more, and part `b` starts 16 units below `b` strides, where its device address is `b` strides.
    for part in 1..8 {
        let begin = part * (48 * GIB + GIB / 4) - 16;
        assert_eq!(part_begin(384 * GIB, 16, 8, part), begin);
    }
    // Worked by hand for the second size, whose share of 1,763,037 units is no whole number of steps of 65,536:
    // the least odd count of steps at or above it is 27, a stride of 1,769,472 units. The prefix of 300,000
    // units ends 37,856 units past a step, and part `b` starts that many units below `b` strides.
    let units = 59_000_000_000 / IO_UNIT as u64 - 300_000;
    for part in 1..8 {
        assert_eq!(
            part_begin(units, 300_000, 8, part),
            part * 1_769_472 - 37_856
        );
    }
}

/// A payload takes the most parts of eight, four and two whose share holds three periods of 2 GiB: eight from 48 GiB,
/// four from 24 GiB, two from 12 GiB, and one part below. A configuration that asks for fewer parts gets no more than
/// it asks for.
///
/// The wrong form gives eight or one, so a payload of 47 GiB takes its new records in one stream.
#[test]
fn a_payload_takes_the_most_parts_of_eight_four_and_two_whose_share_holds_three_periods() {
    for units in [48 * GIB, 384 * GIB, 8192 * GIB] {
        assert_eq!(
            [8, 7, 4, 3, 2, 1].map(|asked| part_count(units, asked)),
            [8, 4, 4, 2, 2, 1]
        );
    }
    let rows = [
        (48 * GIB - 1, 4),
        (40 * GIB, 4),
        (24 * GIB, 4),
        (24 * GIB - 1, 2),
        (12 * GIB, 2),
        (12 * GIB - 1, 1),
        (GIB, 1),
    ];
    for (units, count) in rows {
        assert_eq!(part_count(units, 8), count, "{units} units");
        assert_eq!(part_count(units, 1), 1, "{units} units");
    }
}

/// The rule of the begins on payloads of four and of two parts, at the least size of each, one unit under the next
/// count's, and at sizes that the count does not divide, behind prefixes that end inside a step and past the middle of
/// a period.
#[test]
fn each_part_of_four_and_of_two_begins_at_its_own_step_and_the_last_holds_more_than_a_period() {
    for offset in [3, 16, 300_000, PERIOD_UNITS - 1] {
        for units in [
            24 * GIB,
            24 * GIB + 7,
            40 * GIB,
            41 * GIB + 12_345,
            48 * GIB - 1,
        ] {
            assert_begins(units, offset, 4);
        }
        for units in [12 * GIB, 12 * GIB + 7, 17 * GIB + 12_345, 24 * GIB - 1] {
            assert_begins(units, offset, 2);
        }
    }
    // By hand: a fourth of 40 GiB is 10 GiB, five whole periods, so the stride is one step of 512 MiB more. Half of 12
    // GiB is 6 GiB, three periods, and the stride one step of 1 GiB more, so part 1 begins at 7 GiB and holds 5.
    for part in 1..4 {
        assert_eq!(
            part_begin(40 * GIB, 16, 4, part),
            part * (10 * GIB + GIB / 2) - 16
        );
    }
    assert_eq!(part_begin(12 * GIB, 16, 2, 1), 7 * GIB - 16);
}

/// One part of 12,582,912 units holds 213,269 charges of 59 units. Of the eight parts, the seven of 1,638,397 and
/// 1,638,400 units hold 27,769 charges each and the last 18,883: three charges less. An empty volume's placeable
/// count is the sum over its parts.
#[test]
fn an_empty_volume_s_placeable_units_sum_the_whole_charges_of_each_part() {
    let eight = (7 * 27_769 + 18_883) * CHARGE;
    assert_eq!(empty_placeable(UNITS, 3, CHARGE, 1), 213_269 * CHARGE);
    assert_eq!(empty_placeable(UNITS, 3, CHARGE, 8), eight);
    let mut tables = Tables::new(UNITS, 4096);
    let allocator = tables.parted(8);
    assert_eq!(allocator.placeable(), eight);
    allocator.check(METADATA_UNITS);
}

/// With every other extent returned, a hold of the 20 units below the edge of part 1 leaves part 0 with 1,638,377
/// free units, 27,769 charges, and the seven parts above it whole: 213,266 charges. One run across the edges
/// above the hold would hold 185,500 charges and the count 213,269.
#[test]
fn a_hold_s_placeable_floor_counts_the_free_units_part_by_part() {
    let floor = |charges: u64| HoldFloor {
        free_units: 0,
        placeable_units: charges * CHARGE,
    };
    let locator = ExtentLocator::new(EDGE - 20, 20).expect("inside the limits");
    let mut tables = Tables::new(UNITS, 4096);
    tables.parted(8);
    let mut allocator = tables.restored(&[(0, UNITS)]);
    let before = snapshot(&allocator);
    let held = allocator.hold(locator, HeldPhase::Reserved, 0, floor(213_267));
    assert_eq!(held, Ok(false));
    assert!(
        snapshot(&allocator) == before,
        "a refused hold changes nothing"
    );
    let held = allocator.hold(locator, HeldPhase::Reserved, 0, floor(213_266));
    assert_eq!(held, Ok(true));
}

/// What `laps` counts over its fills behind the first eviction.
#[derive(Debug, Clone, Copy, Default)]
struct Laps {
    fills: u64,
    /// Fills that found the largest charge placeable on arrival.
    placeable: u64,
    evictions: u64,
}

/// Fills a payload of 48 GiB that asks for `asked` parts with records of 2, 3, 4 and 59 units drawn by `seed`, and
/// goes on for `laps` times the payload's units behind the first eviction. Ahead of each fill the oldest records
/// return, in the order of their placement, until 59 units are placeable, as a full volume evicts by its queue.
fn laps(asked: u64, laps: u64, seed: u64) -> Laps {
    const SIZES: [u32; 4] = [2, 3, 4, 59];
    let mut tables = Tables::new(UNITS, (UNITS / 2) as usize);
    let mut allocator = tables.parted(asked);
    let mut rng = SplitMix64::new(seed);
    let mut queue = std::collections::VecDeque::new();
    let (mut counts, mut placed, mut full) = (Laps::default(), 0, false);
    while placed < laps * UNITS {
        let ready = allocator.placeable() >= CHARGE;
        let mut evicted = 0;
        while allocator.placeable() < CHARGE {
            let (start, n) = queue.pop_front().expect("a resident");
            release(&mut allocator, start, n);
            evicted += 1;
        }
        full |= evicted > 0;
        let n = SIZES[rng.below(4) as usize];
        let start = reserve(&mut allocator, n).expect("the largest charge is placeable");
        queue.push_back((start, n));
        if full {
            placed += u64::from(n);
            counts.fills += 1;
            counts.placeable += u64::from(ready);
            counts.evictions += evicted;
        }
    }
    assert_eq!(allocator.drops(), 0, "premise: the index holds every run");
    allocator.check(METADATA_UNITS);
    counts
}

/// One lap of four sizes over the eight parts of 48 GiB behind the first eviction, beside the same fills on one
/// part. In eight parts a fill finds the largest charge placeable at least as often, and the evictions stay
/// within one in a hundred of one part's.
#[test]
fn a_lap_in_eight_parts_keeps_the_largest_charge_placeable_as_often_as_one_part() {
    let (one, many) = (laps(1, 1, 1), laps(8, 1, 1));
    assert!(
        many.placeable * one.fills >= one.placeable * many.fills,
        "the fills that found the charge placeable: one part {one:?}, eight parts {many:?}"
    );
    assert!(
        many.evictions * 100 <= one.evictions * 101,
        "the evictions: one part {one:?}, eight parts {many:?}"
    );
}

/// One seeded trace of 4,000 reservations and returns of 2, 3, 4 and 59 units on a volume of one part, 40,000
/// units and an index of eight entries, seven to nine tenths full. The first word folds each call's unit, the
/// placement's or the return's first unit, or all ones for a refusal; the second sums the calls' visits.
fn trace(ordered: bool) -> (u64, usize) {
    const UNITS: u64 = 40_000;
    const SIZES: [u32; 4] = [2, 3, 4, 59];
    let mut tables = Tables::new(UNITS, 64);
    let mut allocator = tables.parted(1);
    if ordered {
        allocator.place_in_order(1);
    }
    let mut rng = SplitMix64::new(7);
    let mut held: Vec<(u64, u32)> = Vec::new();
    let (mut taken, mut filling) = (0u64, true);
    let (mut digest, mut visits) = (0xcbf2_9ce4_8422_2325u64, 0);
    for _ in 0..4000 {
        if taken * 10 >= UNITS * 9 {
            filling = false;
        } else if taken * 10 <= UNITS * 7 {
            filling = true;
        }
        let place = held.is_empty() || (filling && rng.below(4) != 0) || rng.below(4) == 0;
        let word = if place {
            let n = SIZES[rng.below(4) as usize];
            let placed = reserve(&mut allocator, n);
            if let Some(start) = placed {
                held.push((start, n));
                taken += u64::from(n);
            }
            placed.unwrap_or(u64::MAX)
        } else {
            let (start, n) = held.swap_remove(rng.below(held.len() as u64) as usize);
            release(&mut allocator, start, n);
            taken -= u64::from(n);
            start
        };
        visits += allocator.visits();
        digest = (digest ^ word).wrapping_mul(0x0000_0100_0000_01b3);
    }
    (digest, visits)
}

/// A volume of one part places by best fit, the rule of `ebs`, or in address order, the rule of `hdd`. Each pair
/// is a reference vector: the trace's fold and visits under that rule on an allocator that knows no parts.
#[test]
fn a_volume_of_one_part_places_one_trace_unit_for_unit_by_best_fit_and_in_address_order() {
    assert_eq!(trace(false), (0x7b3d_4bfd_d062_5826, 114_903));
    assert_eq!(trace(true), (0x7bf5_c512_ce9c_5cb2, 145_049));
}

impl Model {
    /// The run the index names its longest, from the model's free runs alone: of the runs of 256 units and more
    /// the one of the greatest length, as a key holds it, at the highest start; where every run is shorter, the
    /// lowest start of the greatest length.
    fn longest(&self) -> Option<(u64, u64)> {
        let runs = self.runs();
        let long = runs.iter().filter(|run| run.1 >= 256);
        let long = long.map(|&(start, len)| (start, len.min(SATURATED)));
        (long.max_by_key(|run| (run.1, run.0))).or_else(|| {
            let short = runs.iter().copied();
            short.max_by_key(|run| (run.1, std::cmp::Reverse(run.0)))
        })
    }
}

/// What a history of [`kept_history`] met: the fills and the evictions that moved the kept run, the steps
/// behind which it was shorter than 256 units and the steps behind which it was longer, and the parts it
/// stood in.
#[derive(Debug, Default, PartialEq, Eq)]
struct Kept {
    by_fill: usize,
    by_eviction: usize,
    short: usize,
    long: usize,
    parts: std::collections::BTreeSet<usize>,
}

/// Holds the kept run behind one step to the run a walk of the trees names. With `exact`, the index holds
/// every free run of the model, and the kept run is also the model's, the bound of a reservation is its
/// length, and the domain's reading is that length.
fn kept_run(
    allocator: &ExtentAllocator<'_>,
    model: &Model,
    exact: bool,
    at: &dyn Fn() -> String,
) -> Option<(u64, u64)> {
    let kept = allocator.index_longest();
    let walked = allocator.longest_walk();
    let walked = (walked != 0).then(|| super::plan::key_run(walked));
    assert_eq!(kept, walked, "{}: the kept run and the walk's", at());
    if exact {
        assert_eq!(kept, model.longest(), "{}: the model's run", at());
        let longest = model.runs().iter().map(|run| run.1).max().unwrap_or(0);
        let read = (allocator.run_bound(), allocator.longest_part_run());
        assert_eq!(read, (longest, longest), "{}: the two readings", at());
    }
    kept
}

/// A seeded history of fills and evictions on a pool of `asked` parts that stays full: each step reserves an
/// extent of one of `sizes` units where one fits and otherwise returns a held extent, so a reservation splits
/// the run it takes and a return joins its free neighbours. The `walls` are ranges that stay held from the
/// first step, and the pool's free units lie between them. [`kept_run`] holds the kept run behind every step.
/// Behind half the steps the tables are restored from the held extents, as a warm load restores them, and the
/// history goes on over the restored tables.
fn kept_history(
    (units, asked, slots): (u64, u64, usize),
    walls: &[(u64, u64)],
    sizes: &[u32],
    (steps, seed): (usize, u64),
) -> Kept {
    let exact = index_capacity(slots) >= 1024;
    let (mut cold, mut warm) = (Tables::new(units, slots), Tables::new(units, slots));
    let mut model = Model::new(units, asked);
    model
        .taken
        .extend(walls.iter().map(|&(start, end)| (start, end - start)));
    let held_ranges = |model: &Model| {
        let mut ranges: Vec<(u64, u64)> = Vec::new();
        for (&start, &len) in &model.taken {
            match ranges.last_mut() {
                Some(last) if last.1 == start => last.1 = start + len,
                _ => ranges.push((start, start + len)),
            }
        }
        ranges
    };
    let mut allocator = match walls.is_empty() {
        true => cold.parted(asked),
        false => {
            cold.parted(asked);
            cold.restored(&held_ranges(&model))
        }
    };
    let mut rng = SplitMix64::new(seed);
    let mut held: Vec<(u64, u32)> = Vec::new();
    let mut seen = Kept::default();
    for step in 0..steps {
        if step == steps / 2 {
            warm.parted(asked);
            allocator = warm.restored(&held_ranges(&model));
        }
        let before = allocator.index_longest();
        let n = sizes[rng.below(sizes.len() as u64) as usize];
        let fills = held.is_empty() || rng.below(3) != 0;
        let placed = fills.then(|| reserve(&mut allocator, n)).flatten();
        if let Some(start) = placed {
            let last = start + u64::from(n) - 1;
            let below = model.taken.range(..=last).next_back();
            let clear = below.is_none_or(|(&at, &len)| at + len <= start);
            assert!(clear, "step {step}: the fill takes free units");
            model.taken.insert(start, u64::from(n));
            held.push((start, n));
        } else if !held.is_empty() {
            let (start, n) = held.swap_remove(rng.below(held.len() as u64) as usize);
            release(&mut allocator, start, n);
            model.taken.remove(&start);
        }
        let at = || format!("step {step} of seed {seed} on {asked} parts");
        let kept = kept_run(&allocator, &model, exact, &at);
        match (kept != before, placed.is_some()) {
            (true, true) => seen.by_fill += 1,
            (true, false) => seen.by_eviction += 1,
            (false, _) => {}
        }
        if let Some((start, len)) = kept {
            *(if len < 256 {
                &mut seen.short
            } else {
                &mut seen.long
            }) += 1;
            seen.parts.insert(model.part(start));
        }
        if step % 512 == 0 {
            allocator.check(METADATA_UNITS);
        }
    }
    allocator.check(METADATA_UNITS);
    assert_eq!(exact, allocator.drops() == 0, "premise: the index's drops");
    seen
}

/// The ranges that leave the first 3,000 units of each of the eight parts of [`UNITS`] free.
fn windows() -> Vec<(u64, u64)> {
    let begins = begins(UNITS, 8);
    let ends = begins.iter().skip(1).copied().chain([UNITS]);
    (begins.iter().zip(ends))
        .map(|(&begin, end)| (begin + 3000, end))
        .collect()
}

/// The index keeps the key of its longest run beside its roots, and each insertion and removal holds it to the
/// run a walk of the trees names. A kept key that only an insertion moves, one that the removal of another
/// run's key moves, and one that a restore leaves where the fill's last long run put it each differ from the
/// walk behind a step of these histories, and from the model's run where the index holds every run.
///
/// Four pools: eight parts whose free units are a window of 3,000 units at the start of each part; eight open
/// parts; one part of 20,000 units; and the eight windows under an index of eight keys, which drops runs. The
/// windows and the one part fill up, so their kept run is first a long run that fills split and then a short
/// run of an exact tree, and it moves by fills and by evictions on both sides of the restore. In the windows
/// it stands in each of the eight parts.
#[test]
fn the_kept_longest_run_is_the_walk_s_and_the_model_s_behind_every_fill_eviction_and_restore() {
    let sizes = [2, 3, 4, 59];
    for seed in 1..=3 {
        let full = kept_history((UNITS, 8, 8192), &windows(), &sizes, (6000, seed));
        let open = kept_history((UNITS, 8, 32768), &[], &[1, 7, 59, 600], (3000, seed));
        let one = kept_history((20_000, 1, 8192), &[], &sizes, (6000, seed));
        let dropping = kept_history((UNITS, 8, 64), &windows(), &sizes, (6000, seed));
        for (pool, seen) in [
            ("windows", &full),
            ("one part", &one),
            ("dropping", &dropping),
        ] {
            assert!(
                seen.by_fill >= 250
                    && seen.by_eviction >= 100
                    && seen.short >= 1000
                    && seen.long >= 1000,
                "premise: in the {pool} pool of seed {seed} fills and evictions moved the kept run, which was \
                 a long run and a short one: {seen:?}"
            );
        }
        assert!(
            open.by_fill >= 500 && open.by_eviction >= 20 && open.long == 3000,
            "premise: in the open pool of seed {seed} fills and evictions moved a long kept run: {open:?}"
        );
        for seen in [&full, &dropping] {
            assert_eq!(
                seen.parts.len(),
                8,
                "premise: the kept run stood in each of the eight parts: {seen:?}"
            );
        }
    }
}

fn stretches(starts: &[u64]) -> Vec<usize> {
    let mut lengths: Vec<usize> = Vec::new();
    for (at, start) in starts.iter().enumerate() {
        match lengths.last_mut() {
            Some(length) if starts[at - 1] + 1 == *start => *length += 1,
            _ => lengths.push(1),
        }
    }
    lengths
}

#[test]
fn records_of_one_unit_take_32_adjoining_units_of_a_part_and_the_next_32_another_part() {
    let mut tables = Tables::new(UNITS, 4096);
    let mut allocator = tables.parted(8);
    let mut place = |n| {
        let start = reserve(&mut allocator, n).expect("a fresh volume");
        allocator.record_out(start);
        start
    };
    let ones: Vec<u64> = (0..256).map(|_| place(1)).collect();
    assert_eq!(stretches(&ones), [32; 8]);
    let part = |start: u64| (start + 3) / STRIDE;
    let mut parts: Vec<u64> = ones.iter().step_by(32).map(|&start| part(start)).collect();
    parts.sort_unstable();
    assert_eq!(parts, [0, 1, 2, 3, 4, 5, 6, 7]);
    let twos: Vec<u64> = (0..8).map(|_| part(place(2))).collect();
    assert!(twos.windows(2).all(|pair| pair[0] != pair[1]), "{twos:?}");
}

#[test]
fn a_group_goes_on_past_a_larger_record_only_where_its_next_unit_is_free_behind_a_taken_one() {
    let mut tables = Tables::new(UNITS, 4096);
    let mut allocator = tables.parted(8);
    let place =
        |allocator: &mut ExtentAllocator<'_>, n| reserve(allocator, n).expect("a volume with room");
    let first = place(&mut allocator, 1);
    assert_ne!(place(&mut allocator, 2), first + 1, "premise: another part");
    assert_eq!(place(&mut allocator, 1), first + 1);

    let taken = (0..8).any(|_| place(&mut allocator, 2) == first + 2);
    assert!(
        taken,
        "premise: a larger record takes the group's next unit"
    );
    let opened = place(&mut allocator, 1);
    assert_ne!(opened, first + 2);
    assert_eq!(place(&mut allocator, 1), opened + 1);

    release(&mut allocator, opened + 1, 1);
    let behind = place(&mut allocator, 1);
    assert_ne!(behind, opened + 2, "the unit below it is free");
    allocator.check(METADATA_UNITS);
}

#[test]
fn a_full_volume_whose_oldest_go_first_gives_each_group_32_adjoining_units_again() {
    const EACH: u64 = 1_024;
    let free: Vec<(u64, u64)> = (begins(UNITS, 8).iter())
        .map(|&begin| (begin + 1_000, EACH))
        .collect();
    let mut tables = Tables::new(UNITS, 16_384);
    tables.parted(8);
    let mut allocator = tables.restored(&held_around(UNITS, &free));
    let mut queue = std::collections::VecDeque::new();
    let mut lap = |allocator: &mut ExtentAllocator<'_>| {
        let starts: Vec<u64> = (0..8 * EACH)
            .map(|_| {
                if queue.len() as u64 > 8 * EACH - 256 {
                    release(allocator, queue.pop_front().expect("a resident"), 1);
                }
                let start = reserve(allocator, 1).expect("256 units are free");
                queue.push_back(start);
                start
            })
            .collect();
        8 * EACH as usize / stretches(&starts).len()
    };
    for turn in 0..4 {
        assert!(lap(&mut allocator) >= 31, "lap {turn}");
    }
    allocator.check(METADATA_UNITS);
}
