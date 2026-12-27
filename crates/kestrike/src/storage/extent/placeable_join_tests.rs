//! `placeable` sums `plan::placeable(len, charge)` over the maximal free runs, where `len` is
//! each run's length; the sum is at most the free units; the module's bitmap, summary, index,
//! placeable-count and ledger invariants hold after every call.
//!
//! Every test runs a fixed sequence of calls on an allocator of 64 units with a charge of 4 units. A vector
//! of free flags, which shares no code with the allocator, follows each call. After every call the
//! allocator's free runs must equal the flags' maximal runs, `placeable()` must equal the sum over those
//! runs of `len - len % 4` and be at most the ledger's free units, and the allocator's own `check` must
//! hold.
//!
//! The fixtures are plain vectors with no destructor, so each check asserts where it is made and a failed
//! one ends in the test's own result line.

use super::super::budget::WorkBudget;
use super::super::device::IO_UNIT;
use super::allocator::ExtentStateError;
use super::index::index_nodes;
use super::{
    ExtentAllocator, ExtentLocator, ExtentRefusal, ExtentRoot, HeldPhase, RunNode, index_capacity,
    space_words,
};

const UNITS: u64 = 64;
/// The full-extent charge, in units.
const CHARGE: u64 = 4;
const METADATA_UNITS: u64 = 3;
/// Slots whose run index holds 16 entries, more than the free runs any history has at once.
const SLOTS: usize = 128;
/// Slots whose run index holds 4 entries, fewer than the free runs the joining returns leave.
const FEW_SLOTS: usize = 32;

/// Lengths of the extents every history reserves first, in address order from unit 0. They sum to
/// [`UNITS`], so each reservation but the last splits the one free run and the last fits it exactly.
const LENGTHS: [u32; 22] = [
    3, 3, 2, 3, 2, 5, 4, 2, 6, 3, 2, 2, 3, 1, 3, 3, 2, 5, 3, 4, 1, 2,
];

/// Positions in [`LENGTHS`] of the extents the joining history names.
const B: usize = 1;
const C: usize = 2;
const D: usize = 3;
const F: usize = 5;
const G: usize = 6;
const H: usize = 7;
const I: usize = 8;
const J: usize = 9;
const L: usize = 11;
const M: usize = 12;
const O: usize = 14;
const P: usize = 15;
const Q: usize = 16;
const R: usize = 17;
const S: usize = 18;
const T: usize = 19;

/// The start and length of extent `at` of [`LENGTHS`].
fn extent(at: usize) -> (u64, u32) {
    let start = LENGTHS[..at].iter().map(|&len| u64::from(len)).sum();
    (start, LENGTHS[at])
}

/// The allocator's tables.
struct Tables {
    root: ExtentRoot,
    space: Vec<u64>,
    nodes: Vec<RunNode>,
}

impl Tables {
    /// Tables whose run index is sized for `slots` slots.
    fn new(slots: usize) -> Self {
        Self {
            root: ExtentRoot::default(),
            space: vec![u64::MAX; space_words(UNITS)],
            nodes: vec![RunNode::default(); index_nodes(index_capacity(slots))],
        }
    }

    /// An allocator over tables [`new`](Self::new) sized for `slots` slots.
    fn init(&mut self, slots: usize) -> ExtentAllocator<'_> {
        ExtentAllocator::init(
            UNITS,
            METADATA_UNITS,
            index_capacity(slots),
            CHARGE,
            &mut self.root,
            &mut self.space,
            &mut self.nodes,
        )
        .expect("premise: the tables fit the volume")
    }
}

/// The model: one free flag a unit.
struct Model {
    free: Vec<bool>,
}

impl Model {
    fn new() -> Self {
        Self {
            free: vec![true; UNITS as usize],
        }
    }

    /// The maximal free runs as `(start, len)`, in address order.
    fn runs(&self) -> Vec<(u64, u64)> {
        let mut runs: Vec<(u64, u64)> = Vec::new();
        for (unit, &free) in self.free.iter().enumerate() {
            if !free {
                continue;
            }
            match runs.last_mut() {
                Some((start, len)) if *start + *len == unit as u64 => *len += 1,
                _ => runs.push((unit as u64, 1)),
            }
        }
        runs
    }

    /// The maximal held runs as `(start, end)`, in address order.
    fn held(&self) -> Vec<(u64, u64)> {
        let mut runs: Vec<(u64, u64)> = Vec::new();
        for (unit, &free) in self.free.iter().enumerate() {
            if free {
                continue;
            }
            match runs.last_mut() {
                Some((_, end)) if *end == unit as u64 => *end += 1,
                _ => runs.push((unit as u64, unit as u64 + 1)),
            }
        }
        runs
    }

    /// The sum over the maximal free runs of each run's whole charges.
    fn placeable(&self) -> u64 {
        self.runs().iter().map(|run| run.1 - run.1 % CHARGE).sum()
    }

    /// Sets `len` units from `start` free or held, and returns whether every one of them changed.
    fn set(&mut self, start: u64, len: u32, free: bool) -> bool {
        let units = &mut self.free[start as usize..start as usize + len as usize];
        let changed = units.iter().all(|&unit| unit != free);
        units.fill(free);
        changed
    }
}

/// The placeable check after the call `what`: the allocator's free runs are the model's, the placeable count
/// is the sum of each maximal free run's whole charges and at most the free units, and the module's
/// invariants hold.
fn verify(allocator: &ExtentAllocator<'_>, model: &Model, what: &str) {
    let runs = model.runs();
    assert_eq!(
        allocator.free_set(),
        runs,
        "after {what}: the bitmap's maximal free runs are the model's"
    );
    assert_eq!(
        allocator.placeable(),
        model.placeable(),
        "after {what}: the placeable count is the sum of each maximal free run's whole charges, over the runs {runs:?}"
    );
    let free_units = (allocator.ledger().free / IO_UNIT) as u64;
    assert_eq!(
        free_units,
        runs.iter().map(|run| run.1).sum::<u64>(),
        "after {what}: the ledger's free units are the model's"
    );
    assert!(
        allocator.placeable() <= free_units,
        "after {what}: the placeable count {} is at most the {free_units} free units",
        allocator.placeable()
    );
    allocator.check(METADATA_UNITS);
}

/// Reserves `units` units with no payload, follows the placement in the model, and runs the placeable check.
/// Returns the placement and whether it took its whole free run.
fn reserve(
    allocator: &mut ExtentAllocator<'_>,
    model: &mut Model,
    units: u32,
    what: &str,
) -> ((u64, u32), bool) {
    let limit = allocator.bound_for(u64::from(units));
    let mut budget = WorkBudget::new(limit);
    let locator = allocator
        .reserve(units, 0, limit, &mut budget)
        .unwrap_or_else(|refusal| panic!("premise: {what} fits, got {refusal:?}"));
    let placed = (locator.start_unit(), locator.len_units());
    let run = model
        .runs()
        .into_iter()
        .find(|run| run.0 == placed.0)
        .unwrap_or_else(|| panic!("{what}: the placement {placed:?} starts a free run"));
    assert_eq!(placed.1, units, "{what}: the placement has the units asked");
    assert!(
        model.set(placed.0, placed.1, false),
        "{what}: the placement {placed:?} covers free units only"
    );
    verify(allocator, model, what);
    (placed, run.1 == u64::from(units))
}

/// Returns the held extent `(start, len)`, whose empty payload sits in `phase`, follows it in the model,
/// and runs the placeable check.
fn give_back(
    allocator: &mut ExtentAllocator<'_>,
    model: &mut Model,
    (start, len): (u64, u32),
    phase: HeldPhase,
    what: &str,
) {
    let locator =
        ExtentLocator::new(start, len).expect("premise: the locator is inside the limits");
    assert_eq!(
        allocator.release(locator, phase, 0),
        Ok(()),
        "premise: {what} is accepted"
    );
    assert!(
        model.set(start, len, true),
        "premise: {what} names held units only"
    );
    verify(allocator, model, what);
}

/// Reserves every extent of [`LENGTHS`], each at the low end of the one free run.
fn fill(allocator: &mut ExtentAllocator<'_>, model: &mut Model) {
    verify(allocator, model, "init");
    for (at, &units) in LENGTHS.iter().enumerate() {
        let what = format!("the reservation of extent {at}");
        let (placed, exact) = reserve(allocator, model, units, &what);
        assert_eq!(
            placed,
            extent(at),
            "premise: {what} takes the low end of the one free run"
        );
        assert_eq!(
            exact,
            at == LENGTHS.len() - 1,
            "premise: only the last reservation fits its run exactly"
        );
    }
    assert_eq!(allocator.placeable(), 0, "a full volume places nothing");
}

/// The fourteen returns of the joining history, after the fill. They leave and join free runs in every way:
/// alone, with a free run below, with one above, and with one on each side, each with neighbours of at
/// least one charge and of fewer units. The placeable check runs after each, and the count is also compared
/// with the value worked out by hand. Ahead of each return, `release_gain` names the units the return adds,
/// the difference of the two counts worked out by hand, and the placeable check holds behind the question.
/// The fill leaves the count at zero, so the first difference is the first count.
fn joining_returns(allocator: &mut ExtentAllocator<'_>, model: &mut Model) {
    // Each return, what it joins, and the placeable count after it.
    let returns: [(usize, &str, u64); 14] = [
        (B, "alone, a run of 3 units", 0),
        (D, "alone, a run of 3 units", 0),
        (G, "alone, a run of one charge", 4),
        (F, "joining the 4-unit free run above into 9 units", 8),
        (I, "alone, a run of 6 units", 12),
        (J, "joining the 6-unit free run below into 9 units", 16),
        (L, "alone, a run of 2 units", 16),
        (M, "joining the 2-unit free run below into 5 units", 20),
        (P, "alone, a run of 3 units", 20),
        (O, "joining the 3-unit free run above into 6 units", 24),
        (R, "alone, a run of 5 units", 28),
        (T, "alone, a run of one charge", 32),
        (
            S,
            "joining the 5-unit run below and the 4-unit run above into 12 units",
            36,
        ),
        (
            C,
            "joining the 3-unit runs below and above into 8 units",
            44,
        ),
    ];
    let mut before = 0;
    for (at, joins, count) in returns {
        let what = format!("the return of extent {at} at {:?}, {joins}", extent(at));
        let (start, len) = extent(at);
        let locator =
            ExtentLocator::new(start, len).expect("premise: the locator is inside the limits");
        assert_eq!(
            allocator.release_gain(locator),
            Some(count - before),
            "before {what}: the gain is the difference of the counts worked out by hand"
        );
        verify(allocator, model, &format!("the gain asked before {what}"));
        give_back(allocator, model, extent(at), HeldPhase::Reserved, &what);
        assert_eq!(
            allocator.placeable(),
            count,
            "after {what}: the count worked out by hand"
        );
        before = count;
    }
}

/// The whole sequence, over an index that holds every free run. After the fill come the joining returns.
/// Refused calls then leave the count as it was, an exact-fit and a splitting reservation lower it, a
/// restore over the held set rebuilds it, and two returns join runs on the restored tables. The placeable
/// check runs after every call.
#[test]
fn the_placeable_count_is_the_sum_of_whole_charges_after_every_reservation_return_and_restore() {
    let mut tables = Tables::new(SLOTS);
    let mut allocator = tables.init(SLOTS);
    let mut model = Model::new();
    fill(&mut allocator, &mut model);

    joining_returns(&mut allocator, &mut model);
    assert_eq!(
        allocator.drops(),
        0,
        "premise: the index held every free run"
    );

    // Refused calls leave the count and every table as they were.
    let before = allocator.placeable();
    let (start, len) = extent(C);
    let returned =
        ExtentLocator::new(start, len).expect("premise: the locator is inside the limits");
    assert_eq!(
        allocator.release(returned, HeldPhase::Reserved, 0),
        Err(ExtentStateError::NotHeld),
        "a second return of a returned extent is refused"
    );
    verify(&allocator, &model, "the refused second return");
    let limit = allocator.bound_for(13);
    let mut budget = WorkBudget::new(limit);
    assert_eq!(
        allocator.reserve(0, 0, limit, &mut budget),
        Err(ExtentRefusal::Length {
            units: 0,
            payload: 0
        }),
        "a reservation of no units is refused"
    );
    verify(&allocator, &model, "the refused empty reservation");
    let refused = allocator.reserve(13, 0, limit, &mut budget);
    assert!(
        matches!(refused, Err(ExtentRefusal::NoFit { .. })),
        "the longest free run holds 12 units, so 13 units fit nowhere: {refused:?}"
    );
    verify(&allocator, &model, "the refused 13-unit reservation");
    assert_eq!(
        allocator.placeable(),
        before,
        "refused calls leave the count unchanged"
    );

    // An exact fit takes a whole 5-unit run and its one charge; a split takes 7 units of an 8-unit run
    // and both its charges.
    let (_, exact) = reserve(
        &mut allocator,
        &mut model,
        5,
        "the exact-fit reservation of 5 units",
    );
    assert!(
        exact,
        "premise: the 5-unit reservation takes a whole free run"
    );
    assert_eq!(allocator.placeable(), 40, "the exact fit takes one charge");
    let (_, exact) = reserve(
        &mut allocator,
        &mut model,
        7,
        "the splitting reservation of 7 units",
    );
    assert!(
        !exact,
        "premise: the 7-unit reservation splits a longer free run"
    );
    assert_eq!(
        allocator.placeable(),
        32,
        "the split takes both charges of its run"
    );

    // A restore over the held set rebuilds the tables, and with them the count.
    let held = model.held();
    let held_units: u64 = held.iter().map(|run| run.1 - run.0).sum();
    let restored = ExtentAllocator::restore_runs(
        (
            &mut *allocator.root,
            &mut *allocator.space,
            &mut *allocator.nodes,
        ),
        held.into_iter(),
        (held_units as usize, 0),
    );
    assert!(restored, "premise: the held set restores");
    verify(&allocator, &model, "the restore over the held set");
    assert_eq!(
        allocator.placeable(),
        32,
        "the restore counts the same runs"
    );

    // On the restored tables every held extent is resident. Each of these returns joins a free run of at
    // least one charge on each side.
    for (at, count) in [(H, 36), (Q, 40)] {
        let what = format!(
            "the return of extent {at} at {:?} after the restore",
            extent(at)
        );
        give_back(
            &mut allocator,
            &mut model,
            extent(at),
            HeldPhase::Resident,
            &what,
        );
        assert_eq!(
            allocator.placeable(),
            count,
            "after {what}: the count worked out by hand"
        );
    }
}

/// The sibling: the same fill, then every extent returned in ascending address order, so each return
/// stands alone or joins only the free run below it and none has a free run above. The count follows the
/// one growing run and ends at the whole volume.
#[test]
fn returns_in_ascending_address_order_join_only_the_free_run_below() {
    let mut tables = Tables::new(SLOTS);
    let mut allocator = tables.init(SLOTS);
    let mut model = Model::new();
    fill(&mut allocator, &mut model);
    for at in 0..LENGTHS.len() {
        let (start, len) = extent(at);
        let what = format!(
            "the return of extent {at} at {:?}, joining the free run below",
            (start, len)
        );
        give_back(
            &mut allocator,
            &mut model,
            (start, len),
            HeldPhase::Reserved,
            &what,
        );
        let run = start + u64::from(len);
        assert_eq!(
            allocator.placeable(),
            run - run % CHARGE,
            "after {what}: one free run of {run} units"
        );
    }
    assert_eq!(
        allocator.placeable(),
        UNITS,
        "the whole volume is one free run again"
    );
}

/// Every extent returned in descending address order, so each return after the first joins the free run
/// above it, which grows past one charge at the third return. The count follows the one growing run and
/// ends at the whole volume.
#[test]
fn returns_in_descending_address_order_join_the_free_run_above() {
    let mut tables = Tables::new(SLOTS);
    let mut allocator = tables.init(SLOTS);
    let mut model = Model::new();
    fill(&mut allocator, &mut model);
    for at in (0..LENGTHS.len()).rev() {
        let (start, len) = extent(at);
        let what = format!(
            "the return of extent {at} at {:?}, joining the free run above",
            (start, len)
        );
        give_back(
            &mut allocator,
            &mut model,
            (start, len),
            HeldPhase::Reserved,
            &what,
        );
        let run = UNITS - start;
        assert_eq!(
            allocator.placeable(),
            run - run % CHARGE,
            "after {what}: one free run of {run} units"
        );
    }
    assert_eq!(
        allocator.placeable(),
        UNITS,
        "the whole volume is one free run again"
    );
}

/// The count is the same whichever runs the index drops: the fill and the joining returns over an index of
/// four entries, which the six free runs overfill, give the same count after every call.
#[test]
fn the_placeable_count_is_the_same_when_the_index_drops_runs() {
    let mut tables = Tables::new(FEW_SLOTS);
    let mut allocator = tables.init(FEW_SLOTS);
    let mut model = Model::new();
    fill(&mut allocator, &mut model);
    joining_returns(&mut allocator, &mut model);
    assert!(
        allocator.drops() > 0,
        "premise: the index dropped a free run"
    );
    assert_eq!(
        allocator.placeable(),
        44,
        "the six free runs' whole charges"
    );
}

/// `release_gain` names no count for an extent `release` refuses before it reads a table: one of no units,
/// and one that reaches past the volume's last unit. Each question leaves every table as it was.
#[test]
fn the_gain_of_an_empty_extent_or_one_past_the_volume_is_none() {
    let mut tables = Tables::new(SLOTS);
    let mut allocator = tables.init(SLOTS);
    let mut model = Model::new();
    fill(&mut allocator, &mut model);
    let (start, len) = extent(LENGTHS.len() - 1);
    for (start, len, what) in [
        (start, 0, "an extent of no units"),
        (start, len + 1, "an extent one unit past the volume"),
    ] {
        let locator =
            ExtentLocator::new(start, len).expect("premise: the locator is inside the limits");
        assert_eq!(allocator.release_gain(locator), None, "{what}");
        verify(&allocator, &model, what);
    }
}
