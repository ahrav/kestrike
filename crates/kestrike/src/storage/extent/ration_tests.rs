//! The critical level of the whole charges: which run a reservation shorter than a charge takes under a level, when it is refused, and what a refusal and a placement leave.
//!
//! The hand-worked cases use a charge of 8 units on volumes whose free runs each case writes; the seeded histories judge every call against the free set read from the bitmap and the level's arithmetic.

use super::super::budget::WorkBudget;
use super::super::seeded::SplitMix64;
use super::allocator_tests::snapshot;
use super::index::index_nodes;
use super::{ExtentAllocator, ExtentLocator, ExtentRefusal, ExtentRoot, HeldPhase, RunNode};
use super::{index_capacity, space_words};

const METADATA_UNITS: u64 = 3;
const CHARGE: u64 = 8;

struct Tables {
    units: u64,
    capacity: usize,
    root: ExtentRoot,
    space: Vec<u64>,
    nodes: Vec<RunNode>,
}

impl Tables {
    fn new(units: u64, slots: usize) -> Self {
        let capacity = index_capacity(slots);
        Self {
            units,
            capacity,
            root: ExtentRoot::default(),
            space: vec![u64::MAX; space_words(units)],
            nodes: vec![RunNode::default(); index_nodes(capacity)],
        }
    }

    fn init(&mut self, charge: u64) -> ExtentAllocator<'_> {
        ExtentAllocator::init(
            self.units,
            METADATA_UNITS,
            self.capacity,
            charge,
            &mut self.root,
            &mut self.space,
            &mut self.nodes,
        )
        .expect("valid tables")
    }
}

fn reserve(
    allocator: &mut ExtentAllocator<'_>,
    units: u32,
) -> Result<ExtentLocator, ExtentRefusal> {
    let limit = allocator.bound_for(u64::from(units));
    let mut budget = WorkBudget::new(limit);
    let reserved = allocator.reserve(units, 0, limit, &mut budget);
    assert_eq!(budget.counters().visits, allocator.visits());
    reserved
}

fn placed(allocator: &mut ExtentAllocator<'_>, units: u32) -> u64 {
    let locator = reserve(allocator, units).expect("placed");
    assert_eq!(locator.len_units(), units);
    allocator.check(METADATA_UNITS);
    locator.start_unit()
}

fn release(allocator: &mut ExtentAllocator<'_>, start: u64, units: u32) {
    let locator = ExtentLocator::new(start, units).expect("inside the limits");
    allocator
        .release(locator, HeldPhase::Reserved, 0)
        .expect("held");
    allocator.check(METADATA_UNITS);
}

/// One volume of 64 units at a level of two charges, reservations below 4 units rationed: each step's run, start and placeable count worked by hand.
#[test]
fn a_short_reservation_takes_a_whole_charge_only_above_the_level() {
    let mut tables = Tables::new(64, 64);
    let mut allocator = tables.init(CHARGE);
    allocator.set_protect(16, 4);
    // One run of 64 units, eight charges. Five units are no short reservation, so they open a charge: 5..64 is seven charges and 3 units.
    assert_eq!(placed(&mut allocator, 5), 0);
    assert_eq!(allocator.placeable(), 56);
    // Three units fit the 3 above the seven charges.
    assert!(allocator.holds_loose(3));
    assert_eq!(placed(&mut allocator, 3), 5);
    assert_eq!(allocator.placeable(), 56);
    // Two units find no unit outside a charge, and 56 placeable units stand a charge above the level of 16: 10..64 is six charges and 6 units.
    assert!(!allocator.holds_loose(2));
    assert_eq!(placed(&mut allocator, 2), 8);
    assert_eq!(allocator.placeable(), 48);
    // A reservation of a charge or more follows the fit rule: 42..64 is two charges and 6 units, the level itself.
    assert_eq!(placed(&mut allocator, 32), 10);
    assert_eq!(allocator.placeable(), 16);
    assert_eq!(placed(&mut allocator, 6), 42);
    assert_eq!(allocator.placeable(), 16);
    // At the level, with 48..64 two whole charges, a short reservation is refused and changes nothing.
    assert!(!allocator.holds_loose(3));
    let before = snapshot(&allocator);
    assert_eq!(
        reserve(&mut allocator, 3),
        Err(ExtentRefusal::NoFit { units: 3 })
    );
    assert_eq!(snapshot(&allocator), before);
    // Five units are no short reservation and open a charge below the level: 53..64 is one charge and 3 units.
    assert_eq!(placed(&mut allocator, 5), 48);
    assert_eq!(allocator.placeable(), 8);
    // A return of 5..8 leaves a run shorter than a charge, which the fit rule gives a short reservation first.
    release(&mut allocator, 5, 3);
    assert!(allocator.holds_loose(3));
    assert_eq!(placed(&mut allocator, 3), 5);
    // The next three units fit above the one charge of 53..64, and one unit then finds a whole charge alone.
    assert_eq!(placed(&mut allocator, 3), 53);
    assert_eq!(allocator.placeable(), 8);
    assert_eq!(
        reserve(&mut allocator, 1),
        Err(ExtentRefusal::NoFit { units: 1 })
    );
}

/// The fit rule's run is one whole charge, and a longer run holds the reservation above its two: the longer run gives its low units and the count stays.
#[test]
fn a_run_with_units_above_its_charges_is_taken_ahead_of_a_whole_charge() {
    let mut tables = Tables::new(64, 64);
    let mut allocator = tables.init(CHARGE);
    for (units, start) in [(8, 0), (4, 8), (19, 12), (33, 31)] {
        assert_eq!(placed(&mut allocator, units), start);
    }
    release(&mut allocator, 0, 8);
    release(&mut allocator, 12, 19);
    assert_eq!(allocator.free_set(), vec![(0, 8), (12, 19)]);
    assert_eq!(allocator.placeable(), 24);
    allocator.set_protect(24, 4);
    assert!(allocator.holds_loose(3));
    assert_eq!(placed(&mut allocator, 3), 12);
    assert_eq!(allocator.free_set(), vec![(0, 8), (15, 16)]);
    assert_eq!(allocator.placeable(), 24);
    // Sixteen units are two whole charges: nothing stands above them, and the level refuses.
    assert!(!allocator.holds_loose(1));
    assert_eq!(
        reserve(&mut allocator, 1),
        Err(ExtentRefusal::NoFit { units: 1 })
    );
}

/// A run of 256 units or more stands in the index's tree of long runs: 259 units are 32 charges and 3 units.
#[test]
fn a_long_run_gives_the_units_above_its_charges() {
    let mut tables = Tables::new(1024, 64);
    let mut allocator = tables.init(CHARGE);
    for (units, start) in [(8, 0), (4, 8), (259, 12), (753, 271)] {
        assert_eq!(placed(&mut allocator, units), start);
    }
    release(&mut allocator, 0, 8);
    release(&mut allocator, 12, 259);
    allocator.set_protect(264, 4);
    assert_eq!(allocator.placeable(), 264);
    assert_eq!(placed(&mut allocator, 3), 12);
    assert_eq!(allocator.free_set(), vec![(0, 8), (15, 256)]);
    assert_eq!(allocator.placeable(), 264);
}

/// Under a level a run reservation shorter than a charge takes one extent and no tail, where the fit rule alone takes both extents of the run.
#[test]
fn a_rationed_run_reservation_takes_one_extent() {
    for (level, taken) in [(0, 2), (16, 1)] {
        let mut tables = Tables::new(64, 64);
        let mut allocator = tables.init(CHARGE);
        assert_eq!(placed(&mut allocator, 5), 0);
        allocator.set_protect(level, 4);
        let limit = 2 * allocator.bound_for(3);
        let mut budget = WorkBudget::new(limit);
        let run = allocator
            .reserve_run(3, 2, 0, Some((3, 0)), limit, &mut budget)
            .expect("placed");
        assert_eq!((run.first.start_unit(), run.taken), (5, taken));
        assert_eq!(run.tail.is_some(), level == 0);
        allocator.check(METADATA_UNITS);
    }
}

/// Seeded histories of reservations and returns under a level, each call judged against the free set the bitmap held ahead of it.
///
/// A reservation of fewer than `SHORT` units lowers the placeable count only to the level or above it, and is refused exactly where no run shorter than a charge holds it, no run holds it above its whole charges and the count stands less than a charge above the level; a refusal changes nothing.
/// Every free run of the volume stands in the index, 512 entries for at most 512 runs, and its runs of 256 units or more in one leaf.
#[test]
fn seeded_histories_keep_the_level_against_short_reservations() {
    const UNITS: u64 = 1024;
    const CHARGE: u64 = 16;
    const LEVEL: u64 = 64;
    const SHORT: u64 = 8;
    let (mut refused, mut opened) = (0, 0);
    for seed in 0..32 {
        let mut rng = SplitMix64::new(seed);
        let mut tables = Tables::new(UNITS, 4096);
        let mut allocator = tables.init(CHARGE);
        allocator.set_protect(LEVEL, SHORT);
        let mut held: Vec<ExtentLocator> = Vec::new();
        for _ in 0..4000 {
            if !held.is_empty() && rng.below(100) < 45 {
                let locator = held.swap_remove(rng.below(held.len() as u64) as usize);
                release(&mut allocator, locator.start_unit(), locator.len_units());
                continue;
            }
            let units = 1 + rng.below(24);
            let free = allocator.free_set();
            let count = allocator.placeable();
            let loose = free
                .iter()
                .any(|&(_, len)| len >= units && (len < CHARGE || len % CHARGE >= units));
            let fits = free.iter().any(|&(_, len)| len >= units);
            let before = snapshot(&allocator);
            match reserve(&mut allocator, units as u32) {
                Ok(locator) => {
                    allocator.check(METADATA_UNITS);
                    assert!(fits);
                    let after = allocator.placeable();
                    if units < CHARGE && loose {
                        assert_eq!(after, count, "seed {seed}: a loose run opens no charge");
                    }
                    if units < SHORT && after < count {
                        assert!(after >= LEVEL, "seed {seed}: {count} to {after}");
                        opened += 1;
                    }
                    held.push(locator);
                }
                Err(refusal) => {
                    assert_eq!(
                        refusal,
                        ExtentRefusal::NoFit {
                            units: units as u32
                        }
                    );
                    assert_eq!(snapshot(&allocator), before);
                    if fits {
                        assert!(
                            units < SHORT && !loose && count < LEVEL + CHARGE,
                            "seed {seed}: {units} units refused at {count} placeable units"
                        );
                        refused += 1;
                    }
                }
            }
        }
    }
    assert!(
        refused > 0 && opened > 0,
        "the histories refuse a short reservation at the level ({refused}) and open a charge above it ({opened})"
    );
}
