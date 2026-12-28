//! These tests check placement on a volume of several parts against an independent model.
//!
//! `Model` holds the taken extents and treats each maximal stretch of free units within a part as one run. Its fit for `n` units below 256 is the shortest run of `n` to 255 units at the lowest start, else the longest run of at least 256 units at the highest start; for 256 units or more it is that longest run when it holds `n` units.
//!
//! A payload of 32 GiB behind the fixture's prefix of three units takes eight parts. A share is 4 GiB, two periods of 2 GiB, so begin `b` stands `b` steps of 256 MiB less three units past share `b`: at `b * STRIDE - 3`. Part 0 holds 1,114,109 units, parts 1 to 6 hold 1,114,112 each and part 7 the remaining 589,827.

use std::collections::BTreeMap;

use super::super::budget::WorkBudget;
use super::super::device::IO_UNIT;
use super::super::seeded::SplitMix64;
use super::parts::{PERIOD_UNITS, part_begin, part_count};
use super::{
    ExtentAllocator, ExtentLocator, ExtentRefusal, ExtentRoot, HeldPhase, HoldFloor, RunNode,
    empty_placeable, index_capacity, index_table_nodes, space_words,
};

const METADATA_UNITS: u64 = 3;
const CHARGE: u64 = 59;
const GIB: u64 = (1 << 30) / IO_UNIT as u64;
const UNITS: u64 = 32 * GIB;
/// Units from one part's begin to the next on the payload of 32 GiB: a share of 4 GiB and one step of 256 MiB.
const STRIDE: u64 = 1_114_112;
/// The first unit of part 1.
const EDGE: u64 = STRIDE - 3;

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

    /// A fresh volume whose configuration asks for `asked` parts.
    fn parted(&mut self, asked: u64) -> ExtentAllocator<'_> {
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
        let count = part_count(self.units, asked);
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
}

impl Model {
    fn new(units: u64, asked: u64) -> Self {
        Self {
            units,
            begins: begins(units, asked),
            taken: BTreeMap::new(),
        }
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

/// A seeded history of reservations and returns that keeps 300 to 600 extents on a volume that asks for `asked`
/// parts. Each placement lies in free units of one part, and the placeable count equals the model's. With `exact`,
/// the index holds every run and each placement equals the model's.
fn history(units: u64, asked: u64, slots: usize, sizes: &[u32], steps: usize, seed: u64) {
    let exact = index_capacity(slots) >= 1024;
    let mut tables = Tables::new(units, slots);
    let mut allocator = tables.parted(asked);
    let mut model = Model::new(units, asked);
    let mut rng = SplitMix64::new(seed);
    let mut held: Vec<(u64, u32)> = Vec::new();
    let mut filling = true;
    for step in 0..steps {
        if held.len() >= 600 {
            filling = false;
        } else if held.len() <= 300 {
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
            let start = placed.expect("a volume that is nearly empty holds the extent");
            let last = start + u64::from(n) - 1;
            assert_eq!(model.part(start), model.part(last), "step {step}");
            let below = model.taken.range(..=last).next_back();
            let clear = below.is_none_or(|(&at, &len)| at + len <= start);
            assert!(clear, "step {step}: the placement takes free units");
            model.taken.insert(start, u64::from(n));
            held.push((start, n));
        } else {
            let (start, n) = held.swap_remove(rng.below(held.len() as u64) as usize);
            release(&mut allocator, start, n);
            model.taken.remove(&start);
        }
        assert_eq!(allocator.placeable(), model.placeable(), "step {step}");
        if step % 512 == 0 {
            allocator.check(METADATA_UNITS);
        }
    }
    assert_eq!(exact, allocator.drops() == 0, "premise: the index's drops");
    allocator.check(METADATA_UNITS);
}

#[test]
fn histories_on_volumes_of_8_and_of_64_parts_place_where_the_model_places() {
    for seed in 1..=3 {
        history(UNITS, 64, 8192, &[2, 3, 4, 59], 6000, seed);
        history(256 * GIB, 64, 8192, &[1, 7, 59, 600], 4000, seed);
    }
}

#[test]
fn histories_whose_index_drops_runs_keep_each_placement_in_one_part_and_the_placeable_count() {
    for seed in 1..=3 {
        history(UNITS, 64, 64, &[2, 3, 4, 59], 6000, seed);
        history(256 * GIB, 64, 64, &[1, 7, 59, 600], 4000, seed);
    }
}

/// Parts 1 to 6 hold the longest runs, so ten-unit placements take them from the highest start down. Part 0 then
/// holds three units fewer than they held and seven more than they hold, so it takes the seventh placement, and
/// the round begins again ten units on. Part 7 is the short one and waits.
#[test]
fn new_placements_go_round_the_parts() {
    let mut tables = Tables::new(UNITS, 4096);
    let mut allocator = tables.parted(64);
    let starts: Vec<_> = (0..14).map(|_| reserve(&mut allocator, 10)).collect();
    let round = [6, 5, 4, 3, 2, 1].map(|part| part * STRIDE - 3);
    let expected: Vec<u64> = (round.iter().copied().chain([0]))
        .chain(round.iter().map(|start| start + 10).chain([10]))
        .collect();
    assert_eq!(starts, expected.into_iter().map(Some).collect::<Vec<_>>());
    allocator.check(METADATA_UNITS);
}

/// 200 units are free across the edge between parts 0 and 1. The bitmap holds them as one run and the ledger
/// counts 200 free units. The index holds a run of 100 units on each side, so the placeable count is two charges
/// where one run of 200 units holds three, the longest run reads 100 units, and 150 units find no fit.
#[test]
fn free_units_on_both_sides_of_an_edge_stay_two_runs_and_no_unit_leaves_the_ledger() {
    let mut tables = Tables::new(UNITS, 4096);
    tables.parted(64);
    let mut allocator = tables.restored(&[(0, EDGE - 100), (EDGE + 100, UNITS)]);
    let read = |allocator: &ExtentAllocator<'_>| {
        (
            allocator.free_set(),
            allocator.indexed_runs(),
            allocator.placeable(),
            allocator.longest_free_run(),
            (allocator.ledger().free / IO_UNIT) as u64,
        )
    };
    let two_runs = (
        vec![(EDGE - 100, 200)],
        vec![(EDGE - 100, 100), (EDGE, 100)],
        2 * CHARGE,
        100,
        200,
    );
    assert_eq!(read(&allocator), two_runs);
    assert_eq!(reserve(&mut allocator, 150), None);
    assert_eq!(reserve(&mut allocator, 100), Some(EDGE - 100));
    assert_eq!(reserve(&mut allocator, 100), Some(EDGE));
    release(&mut allocator, EDGE, 100);
    release(&mut allocator, EDGE - 100, 100);
    assert_eq!(read(&allocator), two_runs);
    allocator.check(METADATA_UNITS);
}

/// The held units are the first 20 of the payload and the first 20 of part 2, so the free units below part 2 cross
/// one edge and those above it five. The restore keeps eight parts and cuts both stretches: part 0 keeps
/// 1,114,089 free units, part 2 keeps 1,114,092, and parts 1, 3, 4, 5 and 6 are whole. Placements take the whole
/// parts from the highest start down.
#[test]
fn a_restore_keeps_the_parts_and_cuts_the_free_runs_at_their_edges() {
    let mut tables = Tables::new(UNITS, 4096);
    tables.parted(64);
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
        (7 * STRIDE - 3, 589_827),
    ];
    assert_eq!(allocator.indexed_runs(), runs);
    let starts: Vec<_> = (0..5).map(|_| reserve(&mut allocator, 10)).collect();
    assert_eq!(starts, [6, 5, 4, 3, 1].map(|part| Some(whole(part).0)));
    allocator.check(METADATA_UNITS);
}

/// An extent placed before the volume took its parts can cross an edge. The return of 59 units around the edge
/// frees 29 units below it and 30 above: the index takes the longer segment, the other counts one drop, and
/// neither holds a charge. The return of the 30 units below them joins a run of 59 units that ends at the edge.
#[test]
fn the_return_of_an_extent_across_an_edge_frees_a_segment_on_each_side() {
    let mut tables = Tables::new(UNITS, 4096);
    tables.parted(64);
    let mut allocator = tables.restored(&[(0, UNITS)]);
    release(&mut allocator, EDGE - 29, 59);
    assert_eq!(allocator.free_set(), vec![(EDGE - 29, 59)]);
    assert_eq!(allocator.indexed_runs(), vec![(EDGE, 30)]);
    assert_eq!((allocator.drops(), allocator.placeable()), (1, 0));
    release(&mut allocator, EDGE - 59, 30);
    assert_eq!(allocator.indexed_runs(), vec![(EDGE - 59, 59), (EDGE, 30)]);
    assert_eq!(allocator.placeable(), CHARGE);
    assert_eq!(reserve(&mut allocator, 59), Some(EDGE - 59));
    allocator.check(METADATA_UNITS);
}

/// A payload of 256 GiB holds 64 parts, each a run of more than 256 units. 64 keys fill more than one leaf of 16,
/// so the tree of long runs has one inner level, and the lookup of the longest run descends it: two node reads. It
/// finds part 62, the highest of the parts of 1,056,768 units, a share of 4 GiB and a step of 32 MiB. A volume of
/// one part reads the first leaf of that tree: one node.
#[test]
fn the_lookup_of_the_longest_of_64_runs_reads_two_index_nodes_and_the_best_fit_reads_one() {
    let mut tables = Tables::new(256 * GIB, 4096);
    let mut allocator = tables.parted(64);
    allocator.work = 0;
    let found = allocator.index_part_fit(10).expect("a long run");
    let longest = super::plan::run_key(62 * 1_056_768 - 3, 1_056_768);
    assert_eq!((allocator.work, found.key), (2, longest));
    let mut tables = Tables::new(256 * GIB, 4096);
    let mut allocator = tables.parted(1);
    allocator.work = 0;
    allocator.index_best_fit(10).expect("the volume's run");
    assert_eq!(allocator.work, 1);
}

/// A payload of 512 GiB that asks for eight parts has a share of 64 GiB, `2^24` units. Parts 0 to 6 hold a free
/// run longer than the `2^24 - 1` units an index key's length field counts, so their seven keys hold one length,
/// and part 7 holds the remaining 16,318,467 units. The seven runs take turns in address order, part 0 first, and
/// the shorter part 7 waits.
#[test]
fn runs_of_2_24_units_and_more_take_turns_in_address_order_ahead_of_a_shorter_run() {
    let stride = (1 << 24) + 65_536;
    let mut tables = Tables::new(512 * GIB, 4096);
    let mut allocator = tables.parted(8);
    assert_eq!(allocator.part_of(512 * GIB - 1).0, 7 * stride - 3);
    let starts: Vec<_> = (0..14).map(|_| reserve(&mut allocator, 10)).collect();
    let round: Vec<u64> = (0..7u64)
        .map(|part| (part * stride).saturating_sub(3))
        .collect();
    let expected: Vec<u64> = (round.iter().copied())
        .chain(round.iter().map(|start| start + 10))
        .collect();
    assert_eq!(starts, expected.into_iter().map(Some).collect::<Vec<_>>());
    allocator.check(METADATA_UNITS);
}

/// A share of 32 GiB less one unit holds no two periods at eight parts, so the allocator refuses the count ahead
/// of any change.
#[test]
#[should_panic(expected = "takes no 8 parts")]
fn a_part_count_whose_share_holds_no_two_periods_is_refused() {
    let mut tables = Tables::new(UNITS - 1, 4096);
    let mut allocator = tables.parted(64);
    allocator.place_in_parts(8);
}

/// The step of the period nearest the phase of the payload's first unit, of `count` steps.
fn turn(offset_units: u64, count: u64) -> u64 {
    let step = PERIOD_UNITS / count;
    (offset_units % PERIOD_UNITS + step / 2) / step
}

/// Asserts the rule of the begins for `count` parts of a payload: begin `b` is the lowest unit at or after `b`
/// of `count` equal shares whose device address has the phase `turn + b` of `count` steps of 2 GiB, so the begins
/// stand at `count` different steps, and each part is longer than one period.
fn assert_begins(payload_units: u64, offset_units: u64, count: u64) {
    assert_eq!(
        part_count(payload_units, 64),
        count,
        "{payload_units} units"
    );
    let begins: Vec<u64> = (0..count)
        .map(|part| part_begin(payload_units, offset_units, count, part))
        .collect();
    assert_eq!(begins[0], 0);
    let (step, turn) = (PERIOD_UNITS / count, turn(offset_units, count));
    let mut steps = vec![turn % count];
    for (part, &begin) in (0..).zip(&begins).skip(1) {
        let share = part * payload_units / count;
        assert!(
            share <= begin && begin - share < PERIOD_UNITS,
            "part {part}"
        );
        let phase = (offset_units + begin) % PERIOD_UNITS;
        assert_eq!(phase, (turn + part) % count * step, "part {part}");
        steps.push(phase / step);
    }
    steps.sort_unstable();
    assert_eq!(steps, (0..count).collect::<Vec<u64>>());
    let ends = begins.iter().skip(1).chain([&payload_units]);
    for (begin, end) in begins.iter().zip(ends) {
        assert!(end - begin > PERIOD_UNITS, "the part {begin}..{end}");
    }
}

/// Three volume sizes: a payload of 256 GiB behind a prefix of 16 units, a drive of 59 GB behind a prefix of
/// 300,000 units, whose first unit stands past the middle of a period, and a drive of 7.5 TB behind a prefix
/// that ends one unit short of a period.
#[test]
fn each_part_begins_at_its_own_phase_of_2_gib_on_three_volume_sizes() {
    assert_begins(256 * GIB, 16, 64);
    assert_begins(59_000_000_000 / IO_UNIT as u64 - 300_000, 300_000, 8);
    assert_begins(7_500_000_000_000 / IO_UNIT as u64, PERIOD_UNITS - 1, 64);
    // Worked by hand for the first size: a share is 4 GiB, two whole periods, so the phase of share `b` is the
    // prefix's 16 units, and begin `b` stands `b` steps of 32 MiB less 16 units past it.
    for part in 1..64 {
        let begin = part * (4 * GIB + GIB / 32) - 16;
        assert_eq!(part_begin(256 * GIB, 16, 64, part), begin);
    }
}

/// A payload takes 64 parts from 256 GiB, 32 from 128 GiB, 16 from 64 GiB and 8 from 32 GiB, where a share holds
/// two periods, and at most the count asked for. One unit under 32 GiB takes one part, as does a payload that
/// asks for one.
#[test]
fn a_payload_takes_the_most_parts_whose_share_holds_two_periods_and_one_part_under_32_gib() {
    for (parts, asked) in [(64, 64), (32, 64), (16, 64), (8, 64), (8, 8), (16, 16)] {
        assert_eq!(part_count(parts * 4 * GIB, asked), parts);
    }
    assert_eq!(part_count(256 * GIB - 1, 64), 32);
    assert_eq!(part_count(256 * GIB, 16), 16);
    assert_eq!(part_count(32 * GIB - 1, 64), 1);
    assert_eq!(part_count(8192 * GIB, 1), 1);
}

/// One part of 8,388,608 units holds 142,179 charges of 59 units. Of the eight parts, the seven of 1,114,109 and
/// 1,114,112 units hold 18,883 charges each and the last 9,997: one charge less. An empty volume's placeable
/// count is the sum over its parts.
#[test]
fn an_empty_volume_s_placeable_units_sum_the_whole_charges_of_each_part() {
    let eight = (7 * 18_883 + 9_997) * CHARGE;
    assert_eq!(empty_placeable(UNITS, 3, CHARGE, 1), 142_179 * CHARGE);
    assert_eq!(empty_placeable(UNITS, 3, CHARGE, 8), eight);
    let mut tables = Tables::new(UNITS, 4096);
    let allocator = tables.parted(64);
    assert_eq!(allocator.placeable(), eight);
    allocator.check(METADATA_UNITS);
}

/// With every other extent returned, a hold of the 20 units below the edge of part 1 leaves part 0 with 1,114,089
/// free units, 18,882 charges, and the seven parts above it whole: 142,177 charges. One run across the edges
/// above the hold would hold 123,296 charges and the count 142,178.
#[test]
fn a_hold_s_placeable_floor_counts_the_free_units_part_by_part() {
    let floor = |charges: u64| HoldFloor {
        free_units: 0,
        placeable_units: charges * CHARGE,
    };
    let locator = ExtentLocator::new(EDGE - 20, 20).expect("inside the limits");
    let mut tables = Tables::new(UNITS, 4096);
    tables.parted(64);
    let mut allocator = tables.restored(&[(0, UNITS)]);
    let held = allocator.hold(locator, HeldPhase::Reserved, 0, floor(142_178));
    assert_eq!(held, Ok(false));
    let held = allocator.hold(locator, HeldPhase::Reserved, 0, floor(142_177));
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

/// Fills a payload of 32 GiB that asks for `asked` parts with records of 2, 3, 4 and 59 units drawn by `seed`, and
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

/// One lap of four sizes over the eight parts of 32 GiB behind the first eviction, beside the same fills on one
/// part. In eight parts a fill finds the largest charge placeable at least as often, and the evictions stay
/// within one in a hundred of one part's.
#[test]
fn a_lap_in_eight_parts_keeps_the_largest_charge_placeable_as_often_as_one_part() {
    let (one, many) = (laps(1, 1, 1), laps(64, 1, 1));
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
