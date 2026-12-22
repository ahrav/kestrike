//! A split or a
//! join strictly inside one chunk settles each ancestor from its stored longest run alone, and leaves every
//! summary equal to a full recomputation's.
//!
//! Each history fills a volume by reservations, returns runs that lie strictly inside one chunk beside taken
//! units, and reserves a part of a run and then the rest. After every call the test compares every stored summary
//! with a reading of its own free flags one unit at a time, the longest-run accessor with the longest run of
//! `free_set()`, the stored words with the words a full `refresh` leaves, and runs the module's `check`. The test
//! keeps its free flags from the extents the allocator returned, so the expected summaries share no code with the
//! update.
//!
//! Premises are asserted apart from the judgment, each under the word "premise": a fill that did not place its
//! extents in address order, or a reservation that took another run than the history names, is a scenario that
//! did not form.

use super::super::budget::WorkBudget;
use super::allocator_tests::Tables;
use super::bitmap::{Change, span};
use super::summary::Summary;
use super::{ExtentAllocator, ExtentLocator, HeldPhase};

/// The metadata prefix `Tables::init` gives its volumes, which `check` compares the ledger against.
const METADATA_UNITS: u64 = 3;
/// Slots of every volume here: an index of 64 entries, which holds every free run of these histories.
const SLOTS: usize = 512;
const CHUNK: u64 = 512;
/// Sixty chunks, the last of seven bitmap words: level 1 holds eight nodes, the last with four chunks, and level
/// 2 is the root.
const UNITS: u64 = 60 * CHUNK - 100;
/// One whole node of the lowest two-word summary level and one chunk of a second: seven levels, of which levels
/// 5 and 6 store two-word summaries.
const WIDE_UNITS: u64 = (1 << 24) + CHUNK;

/// The free flag of each unit of a volume, kept by the test from the extents the allocator returned.
struct Units(Vec<bool>);

impl Units {
    #[unit_fixture]
    fn free(volume: u64) -> Self {
        Self(vec![true; volume as usize])
    }

    fn set(&mut self, start: u64, len: u64, free: bool) {
        self.0[start as usize..(start + len) as usize].fill(free);
    }

    /// The summary of units `n0..n1` read one unit at a time; a unit past the volume is taken.
    fn summary(&self, n0: u64, n1: u64) -> Summary {
        let free = |unit: u64| self.0.get(unit as usize).copied().unwrap_or(false);
        let (mut start, mut max, mut run) = (None, 0, 0);
        for unit in n0..n1 {
            if free(unit) {
                run += 1;
                max = max.max(run);
            } else {
                start.get_or_insert(unit - n0);
                run = 0;
            }
        }
        Summary {
            start: start.unwrap_or(n1 - n0),
            max,
            end: run,
        }
    }

    /// The maximal free runs as `(start, len)` in address order.
    fn runs(&self) -> Vec<(u64, u64)> {
        let mut runs: Vec<(u64, u64)> = Vec::new();
        for (unit, &free) in self.0.iter().enumerate() {
            let unit = unit as u64;
            match runs.last_mut() {
                Some((start, len)) if free && *start + *len == unit => *len += 1,
                _ if free => runs.push((unit, 1)),
                _ => {}
            }
        }
        runs
    }
}

/// The judgment after one call: every stored summary equals the unit reading of its span, the longest-run
/// accessor equals the longest run of `free_set()`, and a full recomputation keeps every stored word.
fn summaries_settled(allocator: &mut ExtentAllocator<'_>, units: &Units, step: &str) {
    let free = allocator.free_set();
    assert_eq!(
        free,
        units.runs(),
        "premise: the bitmap holds the free units the history left, after {step}"
    );
    for level in 0..allocator.levels() {
        for node in 0..allocator.nodes(level) {
            let n0 = node * span(level);
            assert_eq!(
                allocator.decode(level, node),
                units.summary(n0, n0 + span(level)),
                "node {node} of level {level} holds the summary of its units after {step}"
            );
        }
    }
    assert_eq!(
        allocator.longest_free_run(),
        free.iter().map(|run| run.1).max().unwrap_or(0),
        "the longest free run is the longest run of the free set after {step}"
    );
    let (stored, work) = (allocator.space.to_vec(), allocator.work);
    allocator.refresh(0, allocator.nodes(0) - 1);
    assert_eq!(
        allocator.space.to_vec(),
        stored,
        "a full recomputation keeps every stored word after {step}"
    );
    allocator.work = work;
}

/// [`summaries_settled`] and the module's own invariants, for a history of reservations and returns.
fn settled(allocator: &mut ExtentAllocator<'_>, units: &Units, step: &str) {
    summaries_settled(allocator, units, step);
    allocator.check(METADATA_UNITS);
}

fn take(allocator: &mut ExtentAllocator<'_>, len: u32) -> ExtentLocator {
    let limit = allocator.bound_for(u64::from(len));
    allocator
        .reserve(len, 0, limit, &mut WorkBudget::new(limit))
        .expect("premise: the volume holds a free run of the length")
}

/// Reserves `len` units, expects them at `start`, and judges the summaries.
fn reserve(
    allocator: &mut ExtentAllocator<'_>,
    units: &mut Units,
    start: u64,
    len: u32,
) -> ExtentLocator {
    let extent = take(allocator, len);
    assert_eq!(
        extent.start_unit(),
        start,
        "premise: the reservation of {len} units takes the run the history names"
    );
    units.set(start, u64::from(len), false);
    settled(
        allocator,
        units,
        &format!("a reservation of {len} units at {start}"),
    );
    extent
}

#[unit_fixture]
/// Returns `extent` and judges the summaries.
fn release(allocator: &mut ExtentAllocator<'_>, units: &mut Units, extent: ExtentLocator) {
    allocator
        .release(extent, HeldPhase::Reserved, 0)
        .expect("premise: the extent is held");
    let (start, len) = (extent.start_unit(), u64::from(extent.len_units()));
    units.set(start, len, true);
    settled(
        allocator,
        units,
        &format!("a return of {len} units at {start}"),
    );
}

/// Fills a free volume with extents of `lens` units in address order and one more over the rest, judging the
/// summaries after each reservation.
fn fill(
    allocator: &mut ExtentAllocator<'_>,
    units: &mut Units,
    lens: &[u32],
) -> Vec<ExtentLocator> {
    let volume = units.0.len() as u64;
    let mut at = 0;
    let mut held = Vec::new();
    for &len in lens {
        held.push(reserve(allocator, units, at, len));
        at += u64::from(len);
    }
    held.push(reserve(allocator, units, at, (volume - at) as u32));
    assert!(
        units.runs().is_empty(),
        "premise: the fill takes every unit"
    );
    held
}

#[unit_fixture]
fn max_of(allocator: &ExtentAllocator<'_>, level: usize, node: u64) -> u64 {
    allocator.decode(level, node).max
}

/// A run of 40 units strictly inside chunk 10 is the only free run of the volume. Taking 15 of its units splits
/// the longest run of the chunk, of level-1 node 1 and of the root, so each recomputes and holds the 25 units
/// left; taking those leaves every summary empty.
#[test]
fn a_split_of_the_only_longest_run_recomputes_the_chunk_and_every_ancestor() {
    let mut tables = Tables::new(UNITS, SLOTS);
    let mut allocator = tables.init();
    let mut units = Units::free(UNITS);
    settled(&mut allocator, &units, "initialization");
    assert_eq!(
        allocator.levels(),
        3,
        "premise: the volume has three summary levels"
    );

    let held = fill(&mut allocator, &mut units, &[5200, 40]);
    release(&mut allocator, &mut units, held[1]);
    for (level, node) in [(0, 10), (1, 1), (2, 0)] {
        assert_eq!(
            allocator.decode(level, node),
            Summary {
                start: 0,
                max: 40,
                end: 0
            },
            "the join raises node {node} of level {level} to the run's length and keeps its start and end runs"
        );
    }

    reserve(&mut allocator, &mut units, 5200, 15);
    for (level, node) in [(0, 10), (1, 1), (2, 0)] {
        assert_eq!(
            max_of(&allocator, level, node),
            25,
            "node {node} of level {level} held the split run as its longest and recomputes to the part left"
        );
    }

    reserve(&mut allocator, &mut units, 5215, 25);
    assert_eq!(
        allocator.decode(0, 10),
        Summary::default(),
        "a chunk whose eight words are zero holds the empty summary"
    );
    assert_eq!(allocator.longest_free_run(), 0, "no unit is free");
}

/// Two runs of 40 units lie strictly inside chunk 10. Taking 15 units of the lower one recomputes the chunk, whose
/// longest run stays 40 through the upper run; taking the 25 units left splits a run shorter than the longest, so
/// every node keeps its words; taking the upper run whole recomputes the chunk and its ancestors to empty.
#[test]
fn a_split_beside_a_second_run_of_the_same_length_keeps_the_tied_longest_run() {
    let mut tables = Tables::new(UNITS, SLOTS);
    let mut allocator = tables.init();
    let mut units = Units::free(UNITS);
    let held = fill(&mut allocator, &mut units, &[5200, 40, 60, 40]);
    release(&mut allocator, &mut units, held[1]);
    release(&mut allocator, &mut units, held[3]);
    assert_eq!(
        allocator.free_set(),
        [(5200, 40), (5300, 40)],
        "premise: two free runs of one length lie inside chunk 10"
    );

    reserve(&mut allocator, &mut units, 5200, 15);
    for (level, node) in [(0, 10), (1, 1), (2, 0)] {
        assert_eq!(
            max_of(&allocator, level, node),
            40,
            "node {node} of level {level} keeps the tied run as its longest"
        );
    }

    let stored = allocator.space[allocator.root.base[0] as usize..].to_vec();
    reserve(&mut allocator, &mut units, 5215, 25);
    assert_eq!(
        allocator.space[allocator.root.base[0] as usize..].to_vec(),
        stored,
        "a split of a run shorter than the chunk's longest leaves every summary word as stored"
    );

    reserve(&mut allocator, &mut units, 5300, 40);
    for (level, node) in [(0, 10), (1, 1), (2, 0)] {
        assert_eq!(
            allocator.decode(level, node),
            Summary::default(),
            "node {node} of level {level} recomputes to the empty summary once its last longest run is taken"
        );
    }
}

/// Runs of 40 units lie inside chunks 10 and 11, both under level-1 node 1, and a run of 100 units inside chunk
/// 39 under level-1 node 4. A split in chunk 10 recomputes the chunk and node 1, which keeps 40 through chunk 11,
/// and leaves the root, whose longest run is longer, as stored; each later take settles the same way from the
/// stored longest runs.
#[test]
fn each_ancestor_settles_from_its_own_longest_run() {
    let mut tables = Tables::new(UNITS, SLOTS);
    let mut allocator = tables.init();
    let mut units = Units::free(UNITS);
    let held = fill(&mut allocator, &mut units, &[5200, 40, 560, 40, 14160, 100]);
    for index in [1, 3, 5] {
        release(&mut allocator, &mut units, held[index]);
    }
    assert_eq!(
        allocator.free_set(),
        [(5200, 40), (5800, 40), (20000, 100)],
        "premise: the three runs lie inside chunks 10, 11 and 39"
    );
    let maxima = |allocator: &ExtentAllocator<'_>| {
        [(0, 10), (0, 11), (1, 1), (0, 39), (1, 4), (2, 0)]
            .map(|(level, node)| max_of(allocator, level, node))
    };
    assert_eq!(
        maxima(&allocator),
        [40, 40, 40, 100, 100, 100],
        "the joins raise each shorter longest run"
    );

    reserve(&mut allocator, &mut units, 5200, 15);
    assert_eq!(
        maxima(&allocator),
        [25, 40, 40, 100, 100, 100],
        "the chunk recomputes, its parent keeps the tied run of the next chunk, and the root keeps its longer run"
    );
    reserve(&mut allocator, &mut units, 5215, 25);
    assert_eq!(
        maxima(&allocator),
        [0, 40, 40, 100, 100, 100],
        "the parent's longest run exceeds the split run"
    );
    reserve(&mut allocator, &mut units, 5800, 40);
    assert_eq!(
        maxima(&allocator),
        [0, 0, 0, 100, 100, 100],
        "the parent recomputes and the root keeps its longer run"
    );
    reserve(&mut allocator, &mut units, 20000, 100);
    assert_eq!(
        maxima(&allocator),
        [0; 6],
        "the root recomputes once its longest run is taken"
    );
}

/// A return and reservations that span chunks 1 to 5: the chunks strictly between the first and the last take the
/// entirely free or the entirely taken summary, and every summary equals the unit reading after each call.
#[test]
fn a_return_and_a_reservation_over_five_chunks_leave_every_summary_current() {
    let mut tables = Tables::new(UNITS, SLOTS);
    let mut allocator = tables.init();
    let mut units = Units::free(UNITS);
    let held = fill(&mut allocator, &mut units, &[1000, 1600]);
    release(&mut allocator, &mut units, held[1]);
    for chunk in 2..5 {
        assert_eq!(
            allocator.decode(0, chunk),
            Summary {
                start: CHUNK,
                max: CHUNK,
                end: CHUNK
            },
            "chunk {chunk} lies inside the returned units and is entirely free"
        );
    }
    assert_eq!(
        allocator.longest_free_run(),
        1600,
        "the run crosses its chunks' boundaries"
    );

    let low = reserve(&mut allocator, &mut units, 1000, 1300);
    for chunk in 2..4 {
        assert_eq!(
            allocator.decode(0, chunk),
            Summary::default(),
            "chunk {chunk} lies inside the reserved units and is entirely taken"
        );
    }
    assert_eq!(
        allocator.longest_free_run(),
        300,
        "the part left is the longest run"
    );
    let high = reserve(&mut allocator, &mut units, 2300, 300);
    assert_eq!(allocator.longest_free_run(), 0, "no unit is free");

    release(&mut allocator, &mut units, high);
    release(&mut allocator, &mut units, low);
    assert_eq!(
        allocator.free_set(),
        [(1000, 1600)],
        "premise: the second return joins the first"
    );
    assert_eq!(
        allocator.longest_free_run(),
        1600,
        "the joined run is the longest"
    );
}

/// The update itself, driven as a return and a reservation drive it: a join and a split strictly inside chunk 10
/// each count the visits of a one-chunk recomputation, eight words and eight children on levels 1 and 2, and
/// leave every summary equal to the unit reading.
#[test]
fn an_inside_update_counts_one_chunk_s_recomputation_and_settles_every_summary() {
    let mut tables = Tables::new(UNITS, SLOTS);
    let mut allocator = tables.init();
    let mut units = Units::free(UNITS);
    allocator.mark(0, UNITS, false);
    units.set(0, UNITS, false);
    allocator.refresh(0, allocator.nodes(0) - 1);
    summaries_settled(&mut allocator, &units, "a mark of every unit taken");

    let mut update = |start: u64, len: u64, free: bool, change: Change, step: &str| {
        allocator.mark(start, len, free);
        units.set(start, len, free);
        allocator.work = 0;
        allocator.update(start, start + len, change);
        assert_eq!(
            allocator.work,
            8 + 8 + 8,
            "{step} counts one chunk's recomputation"
        );
        summaries_settled(&mut allocator, &units, step);
    };
    update(
        5200,
        40,
        true,
        Change::Joined {
            low: 5200,
            high: 5240,
        },
        "a join of 40 units inside chunk 10",
    );
    update(
        5300,
        40,
        true,
        Change::Joined {
            low: 5300,
            high: 5340,
        },
        "a join of a second run of 40 units",
    );
    let split = |start: u64, end: u64, low: u64, high: u64| Change::Split {
        low,
        start,
        end,
        high,
    };
    update(
        5310,
        10,
        false,
        split(5310, 5320, 5300, 5340),
        "a split in the middle of one tied run",
    );
    update(
        5200,
        15,
        false,
        split(5200, 5215, 5200, 5240),
        "a split of the last run of 40 units",
    );
    update(
        5215,
        25,
        false,
        split(5215, 5240, 5215, 5240),
        "a take of the longest run left",
    );
    assert_eq!(
        allocator.free_set(),
        [(5300, 10), (5320, 20)],
        "premise: the middle split left its two parts"
    );
}

#[unit_fixture]
/// The chunk-level words of chunk `chunk`'s recomputation, then the children read under each of its ancestors,
/// from the volume's size alone.
fn level_by_level(volume: u64, levels: usize, chunk: u64) -> Vec<u64> {
    let nodes = |level: usize| volume.div_ceil(CHUNK << (3 * level));
    let mut terms = vec![volume.div_ceil(64).min(8 * (chunk + 1)) - 8 * chunk];
    for level in 1..levels {
        let node = chunk >> (3 * level);
        terms.push(nodes(level - 1).min(8 * (node + 1)) - 8 * node);
    }
    terms
}

/// On volumes with a short last chunk, a short last node on level 1 or 2, full groups throughout, and two chunks,
/// a one-chunk refresh counts the level-by-level reads at every chunk. `ExtentRoot::edge` is the lowest chunk with
/// fewer than eight words or with an ancestor below the root of fewer than eight children, and every chunk below
/// it counts eight words, eight children on each level below the root, and the root's children.
#[test]
fn a_one_chunk_refresh_counts_the_level_by_level_visits_below_and_at_the_edge() {
    for volume in [
        513,
        3 * CHUNK,
        4097,
        UNITS,
        64 * CHUNK,
        65 * CHUNK,
        100_000,
        300_000,
    ] {
        let mut tables = Tables::new(volume, SLOTS);
        let mut allocator = tables.init();
        let chunks = volume.div_ceil(CHUNK);
        let mut levels = 1;
        let mut nodes = chunks;
        while nodes > 1 {
            nodes = nodes.div_ceil(8);
            levels += 1;
        }
        assert_eq!(
            allocator.levels(),
            levels,
            "premise: the level count of {volume} units"
        );
        assert!(
            levels >= 2,
            "premise: {volume} units have two or more summary levels"
        );
        let top = levels - 1;
        let short = |chunk: u64| {
            level_by_level(volume, levels, chunk)[..top]
                .iter()
                .any(|&term| term < 8)
        };
        let edge = (0..chunks).find(|&chunk| short(chunk)).unwrap_or(chunks);
        assert_eq!(
            allocator.root.edge, edge,
            "the edge of {volume} units is its lowest chunk with a short group below the root"
        );
        let stored = allocator.space.to_vec();
        for chunk in 0..chunks {
            let terms = level_by_level(volume, levels, chunk);
            if chunk < edge {
                let mut closed = vec![8; top];
                closed.push(volume.div_ceil(CHUNK << (3 * (top - 1))));
                assert_eq!(
                    terms, closed,
                    "chunk {chunk} of {volume} units lies below the edge and has full groups below the root"
                );
            }
            allocator.work = 0;
            allocator.refresh(chunk, chunk);
            assert_eq!(
                allocator.work as u64,
                terms.iter().sum::<u64>(),
                "the one-chunk refresh of chunk {chunk} of {volume} units counts {terms:?}"
            );
        }
        assert_eq!(
            allocator.space.to_vec(),
            stored,
            "a refresh of current summaries keeps every word"
        );
    }
}

#[unit_fixture]
/// The judgment after one call on the seven-level volume, whose units the test does not read one at a time: the
/// longest-run accessor equals the longest run of `free_set()`, and the module's `check` compares every stored
/// summary with the bitmap's free runs.
fn longest_settled(allocator: &ExtentAllocator<'_>, step: &str) {
    assert_eq!(
        allocator.longest_free_run(),
        allocator
            .free_set()
            .iter()
            .map(|run| run.1)
            .max()
            .unwrap_or(0),
        "the longest free run is the longest run of the free set after {step}"
    );
    allocator.check(METADATA_UNITS);
}

/// On a volume of seven levels, runs of 40 units lie inside chunk 10 under the first node of level 5 and inside
/// the last chunk under the second. A split in chunk 10 recomputes the one-word levels and the first two-word
/// node, and the root keeps 40 through the other node; the root keeps its words while a shorter run is split and
/// recomputes when its last longest run is taken.
#[test]
fn a_split_settles_the_two_word_levels_from_their_longest_runs() {
    let mut tables = Tables::new(WIDE_UNITS, SLOTS);
    let mut allocator = tables.init();
    assert_eq!(
        allocator.levels(),
        7,
        "premise: the volume has seven summary levels"
    );
    let far = (1 << 24) + 100;
    let lens: [u32; 5] = [5200, 40, 8_000_000, 8_772_076, 40];
    let mut at = 0;
    let mut held = Vec::new();
    for len in lens.into_iter().chain([(WIDE_UNITS - far - 40) as u32]) {
        let extent = take(&mut allocator, len);
        assert_eq!(
            extent.start_unit(),
            at,
            "premise: the fill places its extents in address order"
        );
        held.push(extent);
        at += u64::from(len);
        longest_settled(&allocator, "a reservation of the fill");
    }
    assert!(
        allocator.free_set().is_empty(),
        "premise: the fill takes every unit"
    );
    for index in [1, 4] {
        allocator
            .release(held[index], HeldPhase::Reserved, 0)
            .expect("premise: the extent is held");
        longest_settled(&allocator, "a return of 40 units");
    }
    assert_eq!(
        allocator.free_set(),
        [(5200, 40), (far, 40)],
        "premise: one run lies under each node of level 5"
    );
    let maxima = |allocator: &ExtentAllocator<'_>| {
        [(0, 10), (4, 0), (5, 0), (5, 1), (6, 0)]
            .map(|(level, node)| max_of(allocator, level, node))
    };
    assert_eq!(
        maxima(&allocator),
        [40; 5],
        "the joins raise every ancestor to the run's length"
    );

    let mut reserve = |start: u64, len: u32, expected: [u64; 5], clause: &str| {
        let extent = take(&mut allocator, len);
        assert_eq!(
            extent.start_unit(),
            start,
            "premise: the reservation takes the run the history names"
        );
        assert_eq!(maxima(&allocator), expected, "{clause}");
        longest_settled(&allocator, "a reservation inside a chunk");
    };
    reserve(
        5200,
        15,
        [25, 25, 25, 40, 40],
        "the first node of level 5 recomputes and the root keeps the tied run",
    );
    reserve(
        5215,
        25,
        [0, 0, 0, 40, 40],
        "the root's longest run exceeds the split run",
    );
    reserve(
        far,
        40,
        [0; 5],
        "the root recomputes once its last longest run is taken",
    );
}
