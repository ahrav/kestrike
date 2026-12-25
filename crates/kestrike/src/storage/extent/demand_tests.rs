//! The demand window and the stock it prices, through `ExtentAllocator`, over free runs the tests lay out and over a generated history.
//!
//! The demanded charge is the largest unit count a reservation named among the reservations of the current window and of the window before it, capped at the full-extent charge `c`, and `c` with no window, before a window's first reservation and where `c` is 256 units or more.
//! The stock is the sum over the maximal free runs at the demanded charge `d`: a run below 256 units counts its largest multiple of `d`, and a longer run `d - 1` units less than its length.
//!
//! The expected charges and stocks of the named cases are worked by hand from those two sentences and the list of runs each case lays out.
//! The generated history holds every call to `ExtentAllocator::check`, which reads the census and the stock's bounds from the bitmap's free runs, and to a window the test keeps as the list of the unit counts it asked for.

use super::super::budget::WorkBudget;
use super::super::seeded::SplitMix64;
use super::index::index_nodes;
use super::{
    ExtentAllocator, ExtentLocator, ExtentRefusal, ExtentRoot, HeldPhase, RunNode, index_capacity,
    space_words,
};

/// Metadata units the ledger records beside the payload.
const METADATA_UNITS: u64 = 3;
/// The full-extent charge of every case but the last.
const CHARGE: u64 = 63;
/// Slots the index is sized for: an eighth of them is its capacity, above every case's run count.
const SLOTS: usize = 4096;

/// The tables of one allocator.
struct Tables {
    root: ExtentRoot,
    space: Vec<u64>,
    nodes: Vec<RunNode>,
}

impl Tables {
    fn new(units: u64) -> Self {
        Self {
            root: ExtentRoot::default(),
            space: vec![u64::MAX; space_words(units)],
            nodes: vec![RunNode::default(); index_nodes(index_capacity(SLOTS))],
        }
    }

    /// An allocator of `units` free units under the full-extent charge `charge`.
    fn init(&mut self, units: u64, charge: u64) -> ExtentAllocator<'_> {
        ExtentAllocator::init(
            units,
            METADATA_UNITS,
            index_capacity(SLOTS),
            charge,
            &mut self.root,
            &mut self.space,
            &mut self.nodes,
        )
        .expect("premise: the tables are valid")
    }
}

fn reserve(
    allocator: &mut ExtentAllocator<'_>,
    units: u32,
) -> Result<ExtentLocator, ExtentRefusal> {
    let limit = allocator.bound_for(u64::from(units));
    let mut budget = WorkBudget::new(limit);
    allocator.reserve(units, 0, limit, &mut budget)
}

fn release(allocator: &mut ExtentAllocator<'_>, extent: ExtentLocator) {
    allocator
        .release(extent, HeldPhase::Reserved, 0)
        .expect("premise: the extent is held");
}

/// An allocator whose free runs have the lengths `lens` in address order, each followed by one held unit, with nothing else free; the extents that hold the gaps stay held.
fn laid_out<'t>(tables: &'t mut Tables, lens: &[u32], charge: u64) -> ExtentAllocator<'t> {
    let units: u64 = lens.iter().map(|&len| u64::from(len) + 1).sum();
    let mut allocator = tables.init(units, charge);
    let mut runs = Vec::new();
    for &len in lens {
        runs.push(reserve(&mut allocator, len).expect("premise: the run's units are free"));
        reserve(&mut allocator, 1).expect("premise: the unit after the run is free");
    }
    assert_eq!(
        allocator.free_set(),
        [],
        "premise: the pieces fill the volume"
    );
    for run in runs {
        release(&mut allocator, run);
    }
    let lengths: Vec<u64> = allocator.free_set().iter().map(|run| run.1).collect();
    let expected: Vec<u64> = lens.iter().map(|&len| u64::from(len)).collect();
    assert_eq!(lengths, expected, "premise: the free runs are the list's");
    allocator
}

/// With no window the demanded charge is the full-extent charge and the stock the placeable count, whatever the reservations asked for.
#[test]
fn with_no_window_the_stock_is_the_placeable_count_at_the_full_charge() {
    // Six runs and the unit behind each: 6 + 17 + 18 + 41 + 64 + 301.
    let mut tables = Tables::new(447);
    let mut allocator = laid_out(&mut tables, &[5, 16, 17, 40, 63, 300], CHARGE);
    // 63 holds one charge and 300 four: 63 + 252.
    assert_eq!((allocator.demanded(), allocator.stock()), (63, 315));
    assert_eq!(allocator.placeable(), 315);
    reserve(&mut allocator, 16).expect("the run of 16 units fits");
    assert_eq!((allocator.demanded(), allocator.stock()), (63, 315));
    allocator.check(METADATA_UNITS);
}

/// A window prices the stock at the largest extent its reservations named: runs shorter than the full charge count their whole extents of that size, and the run of 300 units counts fifteen units less than its length.
#[test]
fn a_window_prices_each_run_by_its_whole_extents_of_the_demanded_charge() {
    let lens = [5u32, 16, 17, 40, 63, 300];
    let mut tables = Tables::new(lens.iter().map(|&len| u64::from(len) + 1).sum());
    let mut allocator = laid_out(&mut tables, &lens, CHARGE);
    allocator.set_demand_window(4096);
    // A window that counted no reservation demands the full charge.
    assert_eq!((allocator.demanded(), allocator.stock()), (63, 315));

    let first = reserve(&mut allocator, 16).expect("the run of 16 units fits");
    // Runs 5, 17, 40, 63 and 300 at 16 units: 0 + 16 + 32 + 48 + (300 - 15).
    assert_eq!((allocator.demanded(), allocator.stock()), (16, 381));
    assert_eq!(
        allocator.placeable(),
        315,
        "the placeable count keeps the full charge"
    );
    allocator.check(METADATA_UNITS);

    reserve(&mut allocator, 5).expect("the run of 5 units fits");
    // The run of 5 units counted nothing at 16, and a smaller reservation lowers no demand.
    assert_eq!((allocator.demanded(), allocator.stock()), (16, 381));

    release(&mut allocator, first);
    // The returned run of 16 units stands alone between two held units.
    assert_eq!((allocator.demanded(), allocator.stock()), (16, 397));
    allocator.check(METADATA_UNITS);

    let large = reserve(&mut allocator, 40).expect("the run of 40 units fits");
    // Runs 16, 17, 63 and 300 at 40 units: 0 + 0 + 40 + (300 - 39), below the placeable count of 63 + 252, which the stock then is.
    assert_eq!((allocator.demanded(), allocator.stock()), (40, 315));
    release(&mut allocator, large);
    // The run of 40 units adds 40 to the census's 301.
    assert_eq!((allocator.demanded(), allocator.stock()), (40, 341));
    allocator.check(METADATA_UNITS);

    allocator.set_demand_window(0);
    assert_eq!((allocator.demanded(), allocator.stock()), (63, 315));
    allocator.check(METADATA_UNITS);
}

/// The demanded charge is the largest reservation of the current window and of the one before it: a window that fills hands its largest on, and the window before that one is forgotten.
#[test]
fn the_demanded_charge_is_the_largest_reservation_of_two_windows() {
    let mut tables = Tables::new(400);
    let mut allocator = tables.init(400, CHARGE);
    allocator.set_demand_window(2);
    assert_eq!(allocator.demanded(), 63);
    // Windows of two: [3, 9], [2, 1], [1, 1], [1].
    let expected = [(3, 3), (9, 9), (2, 9), (1, 9), (1, 2), (1, 2), (1, 1)];
    for (at, (units, demanded)) in expected.into_iter().enumerate() {
        reserve(&mut allocator, units).expect("premise: the volume holds the extent");
        assert_eq!(allocator.demanded(), demanded, "reservation {at}");
        allocator.check(METADATA_UNITS);
    }
}

/// A reservation that finds no run counts in the window, and a reservation above the full charge demands the full charge.
#[test]
fn a_refused_reservation_raises_the_demanded_charge_to_at_most_the_full_charge() {
    let lens = [4u32, 4, 4];
    let mut tables = Tables::new(15);
    let mut allocator = laid_out(&mut tables, &lens, CHARGE);
    allocator.set_demand_window(8);
    reserve(&mut allocator, 2).expect("a run of 4 units holds 2");
    // Runs 2, 4 and 4 at 2 units.
    assert_eq!((allocator.demanded(), allocator.stock()), (2, 10));
    assert_eq!(
        reserve(&mut allocator, 6),
        Err(ExtentRefusal::NoFit { units: 6 }),
        "premise: no run holds 6 units"
    );
    assert_eq!((allocator.demanded(), allocator.stock()), (6, 0));
    assert_eq!(
        reserve(&mut allocator, 100),
        Err(ExtentRefusal::NoFit { units: 100 })
    );
    assert_eq!((allocator.demanded(), allocator.stock()), (63, 0));
    allocator.check(METADATA_UNITS);
}

/// A volume never reads shorter under a window than with none: where the whole extents of the demanded charge count less than the whole charges, the stock is the placeable count.
#[test]
fn the_stock_is_never_below_the_placeable_count() {
    let mut tables = Tables::new(320);
    let mut allocator = tables.init(320, CHARGE);
    allocator.set_demand_window(8);
    let extent = reserve(&mut allocator, 40).expect("premise: the volume holds the extent");
    release(&mut allocator, extent);
    // One free run of 320 units: five charges of 63, and at 40 units the census counts 320 - 39.
    assert_eq!(allocator.free_set(), [(0, 320)]);
    assert_eq!((allocator.demanded(), allocator.placeable()), (40, 315));
    assert_eq!(allocator.stock(), 315);
    allocator.check(METADATA_UNITS);
}

/// A restore over the held extents keeps the window and prices the restored runs at its demanded charge.
#[test]
fn a_restore_keeps_the_window_and_prices_the_restored_runs() {
    let mut tables = Tables::new(100);
    let mut allocator = tables.init(100, CHARGE);
    allocator.set_demand_window(8);
    let first = reserve(&mut allocator, 5).expect("premise: the volume holds the extent");
    let second = reserve(&mut allocator, 3).expect("premise: the volume holds the extent");
    assert_eq!((first.start_unit(), second.start_unit()), (0, 5));
    // The free run of 92 units holds eighteen extents of 5 units.
    assert_eq!((allocator.demanded(), allocator.stock()), (5, 90));
    // Units 0 to 4 stay held and the rest is free: one run of 95 units, nineteen extents of 5 units.
    let restored = ExtentAllocator::restore_runs(
        (
            &mut *allocator.root,
            &mut *allocator.space,
            &mut *allocator.nodes,
        ),
        [(0, 5)].into_iter(),
        (5, 0),
    );
    assert!(restored, "premise: the held set restores");
    assert_eq!(allocator.free_set(), [(5, 95)]);
    assert_eq!((allocator.demanded(), allocator.stock()), (5, 95));
    allocator.check(METADATA_UNITS);
    // The restored window holds its two reservations: three more of one unit stay inside the window of eight, and the charge stays 5.
    for _ in 0..3 {
        reserve(&mut allocator, 1).expect("premise: the volume holds the extent");
    }
    assert_eq!(allocator.demanded(), 5);
}

/// On a volume whose full charge is 256 units or more the window changes nothing: the demanded charge stays the full charge and the stock the placeable count.
#[test]
fn a_full_charge_of_256_units_or_more_is_the_demanded_charge() {
    let mut tables = Tables::new(2000);
    let mut allocator = tables.init(2000, 300);
    allocator.set_demand_window(4);
    reserve(&mut allocator, 7).expect("premise: the volume holds the extent");
    // The free run of 1993 units holds six charges of 300.
    assert_eq!((allocator.demanded(), allocator.stock()), (300, 1800));
    assert_eq!(allocator.placeable(), 1800);
    allocator.check(METADATA_UNITS);
}

/// Over a generated history of reservations and returns under a window of eight, every call leaves the census and the stock as the bitmap's free runs give them, which `check` reads, and the demanded charge as the test's own list of the last windows gives it.
#[test]
fn a_generated_history_keeps_the_census_the_stock_and_the_window() {
    const UNITS: u64 = 1500;
    const WINDOW: usize = 8;
    let mut tables = Tables::new(UNITS);
    let mut allocator = tables.init(UNITS, CHARGE);
    allocator.set_demand_window(WINDOW as u32);
    let mut rng = SplitMix64::new(0x1D0E);
    let mut held: Vec<ExtentLocator> = Vec::new();
    let mut asked: Vec<u64> = Vec::new();
    let (mut refused, mut joined, mut repriced) = (0, 0, 0);
    for _ in 0..6000 {
        let before = (allocator.free_set().len(), allocator.demanded());
        if held.is_empty() || rng.next_u64() % 100 < 55 {
            // One request in sixteen names more than the full charge.
            let units = match rng.next_u64() % 16 {
                0 => 64 + (rng.next_u64() % 300) as u32,
                _ => 1 + (rng.next_u64() % 40) as u32,
            };
            asked.push(u64::from(units));
            match reserve(&mut allocator, units) {
                Ok(extent) => held.push(extent),
                Err(ExtentRefusal::NoFit { .. }) => refused += 1,
                Err(other) => panic!("premise: a reservation is placed or finds no run, {other:?}"),
            }
        } else {
            let at = (rng.next_u64() % held.len() as u64) as usize;
            release(&mut allocator, held.swap_remove(at));
            joined += usize::from(allocator.free_set().len() < before.0);
        }
        // The window before the current one starts at the last whole multiple of the window below the count, less one window.
        let current = (asked.len().max(1) - 1) / WINDOW * WINDOW;
        let demanded = asked[current.saturating_sub(WINDOW)..]
            .iter()
            .copied()
            .max()
            .map_or(CHARGE, |units| units.min(CHARGE));
        assert_eq!(
            allocator.demanded(),
            demanded,
            "after {} requests",
            asked.len()
        );
        repriced += usize::from(demanded != before.1);
        allocator.check(METADATA_UNITS);
    }
    assert!(
        refused > 20 && joined > 200 && repriced > 200,
        "premise: the history holds refused reservations, returns that join runs and changes of the demanded charge: {refused}, {joined}, {repriced}"
    );
}
