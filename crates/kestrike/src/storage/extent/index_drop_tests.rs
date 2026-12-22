//! Every index entry is a maximal free run keyed `(len.min(2^24 - 1), start)`, and the index
//! holds at most `index_capacity` entries. While it has dropped none it holds every maximal free run; an offer
//! to a full index keeps the larger key of the offered run and the smallest entry, and a dropped run stays free
//! in the bitmap. A reservation takes the smallest indexed key that fits; on an index miss it falls back to
//! address-ordered first fit.
//!
//! Each case brings up an `ExtentAllocator` over a small volume, holds extents with one-unit separators between
//! them so that no return joins a neighbour, and then returns extents until more maximal free runs exist than
//! the index has entries. After every call the case records what the call returned, `drops()`, the indexed
//! runs and the bitmap's free runs. The test compares the whole record with the values it states.
//!
//! - Sixteen slots, two entries: a return to a full index is dropped when it is smaller than the smallest
//!   entry and replaces that entry when it is larger; a request an indexed run fits takes the smallest such
//!   indexed run, also when a dropped run lies lower; a request only dropped runs fit takes the lowest fitting
//!   address, which is neither the exact fit nor the longest run.
//! - Eight slots, one entry: the same rule with a smaller and then a larger offered run on one allocator, with
//!   the offered run larger and a reservation that then misses the index, and with the two runs of one length,
//!   where the higher start is the larger key in either order of the returns.
//! - Siblings: the two-entry volume with only two returns never fills the index past its capacity, drops
//!   nothing and indexes every maximal free run; twenty-four slots give three entries, which hold the one-entry
//!   case's two returned runs beside the tail.

use super::super::budget::WorkBudget;
use super::allocator_tests::Tables;
use super::{ExtentAllocator, ExtentLocator, ExtentRefusal, HeldPhase};

/// The metadata units `Tables::init` gives the allocator, which `check` needs for the ledger's terms.
const METADATA_UNITS: u64 = 3;

/// A run or an extent as `(start, len)` in units.
type Span = (u64, u64);

/// One call of a case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Call {
    /// Reserve this many units.
    Reserve(u32),
    /// Return the held extent `(start, len)`.
    Return(u64, u32),
}

/// What a call returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// The reservation was placed at `(start, len)`.
    Placed(u64, u32),
    Refused(ExtentRefusal),
    Returned,
    /// The allocator refused the return.
    NotReturned,
}

/// The allocator after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
struct After {
    outcome: Outcome,
    drops: u64,
    /// The index's runs in address order, as `indexed_runs` reads them.
    indexed: Vec<Span>,
    /// The bitmap's maximal free runs in address order, as `free_set` reads them.
    free: Vec<Span>,
}

fn after(outcome: Outcome, drops: u64, indexed: &[Span], free: &[Span]) -> After {
    After {
        outcome,
        drops,
        indexed: indexed.to_vec(),
        free: free.to_vec(),
    }
}

fn call(allocator: &mut ExtentAllocator<'_>, call: Call) -> Outcome {
    match call {
        Call::Reserve(units) => {
            let limit = allocator.bound_for(u64::from(units));
            let mut budget = WorkBudget::new(limit);
            match allocator.reserve(units, 0, limit, &mut budget) {
                Ok(locator) => Outcome::Placed(locator.start_unit(), locator.len_units()),
                Err(refusal) => Outcome::Refused(refusal),
            }
        }
        Call::Return(start, len) => {
            let locator = ExtentLocator::new(start, len).expect("a locator inside the limits");
            match allocator.release(locator, HeldPhase::Reserved, 0) {
                Ok(()) => Outcome::Returned,
                Err(_) => Outcome::NotReturned,
            }
        }
    }
}

/// Runs `calls` on a fresh allocator of `units` units and `slots` slots and records the allocator after each.
///
/// `held` are the lengths reserved first, in order: an empty volume is one free run, so they lie one after
/// another from unit 0. The record's first element is the index capacity and the placements of `held`.
fn run(
    units: u64,
    slots: usize,
    held: &[u32],
    calls: &[Call],
) -> ((usize, Vec<Outcome>), Vec<After>) {
    let mut tables = Tables::new(units, slots);
    let mut allocator = tables.init();
    let capacity = allocator.capacity();
    let placed: Vec<Outcome> = held
        .iter()
        .map(|&len| call(&mut allocator, Call::Reserve(len)))
        .collect();
    let record = calls
        .iter()
        .map(|&step| {
            let outcome = call(&mut allocator, step);
            After {
                outcome,
                drops: allocator.drops(),
                indexed: allocator.indexed_runs(),
                free: allocator.free_set(),
            }
        })
        .collect();
    // The module's own invariants hold at the end of every case: summaries, index shape, ledger.
    allocator.check(METADATA_UNITS);
    ((capacity, placed), record)
}

#[unit_fixture]
/// The placements of `held` on an empty volume: one after another from unit 0.
fn in_a_row(held: &[u32]) -> Vec<Outcome> {
    let mut start = 0;
    held.iter()
        .map(|&len| {
            let placed = Outcome::Placed(start, len);
            start += u64::from(len);
            placed
        })
        .collect()
}

/// Sixty-four units under sixteen slots, which give the index two entries. Held from unit 0, with one held
/// unit after each: 4 at 0, 6 at 5, 9 at 12, 5 at 22 and 12 at 28. The free tail is 23 units at 41.
const TWO_ENTRY_HELD: [u32; 10] = [4, 1, 6, 1, 9, 1, 5, 1, 12, 1];

#[test]
fn a_full_two_entry_index_keeps_its_larger_runs_and_dropped_runs_are_placed_by_first_fit() {
    let calls = [
        Call::Return(12, 9),
        Call::Return(0, 4),
        Call::Return(28, 12),
        Call::Return(5, 6),
        Call::Return(22, 5),
        Call::Reserve(10),
        Call::Reserve(20),
        Call::Reserve(5),
        Call::Reserve(2),
        Call::Reserve(9),
    ];
    let observed = run(64, 16, &TWO_ENTRY_HELD, &calls);

    let expected = vec![
        // The index has room: it holds both maximal free runs and has dropped nothing.
        after(
            Outcome::Returned,
            0,
            &[(12, 9), (41, 23)],
            &[(12, 9), (41, 23)],
        ),
        // Offered 4 units to a full index whose smallest entry has 9: the offered run stays out, and free.
        after(
            Outcome::Returned,
            1,
            &[(12, 9), (41, 23)],
            &[(0, 4), (12, 9), (41, 23)],
        ),
        // Offered 12 units: the 9-unit entry leaves the index and stays free.
        after(
            Outcome::Returned,
            2,
            &[(28, 12), (41, 23)],
            &[(0, 4), (12, 9), (28, 12), (41, 23)],
        ),
        after(
            Outcome::Returned,
            3,
            &[(28, 12), (41, 23)],
            &[(0, 4), (5, 6), (12, 9), (28, 12), (41, 23)],
        ),
        after(
            Outcome::Returned,
            4,
            &[(28, 12), (41, 23)],
            &[(0, 4), (5, 6), (12, 9), (22, 5), (28, 12), (41, 23)],
        ),
        // Ten units fit both indexed runs: the smaller one, of 12, takes them, and its remainder is indexed
        // in the entry the reservation freed.
        after(
            Outcome::Placed(28, 10),
            4,
            &[(38, 2), (41, 23)],
            &[(0, 4), (5, 6), (12, 9), (22, 5), (38, 2), (41, 23)],
        ),
        after(
            Outcome::Placed(41, 20),
            4,
            &[(38, 2), (61, 3)],
            &[(0, 4), (5, 6), (12, 9), (22, 5), (38, 2), (61, 3)],
        ),
        // Five units fit no indexed run. Three dropped runs fit: 6 at 5, 9 at 12 and the exact 5 at 22.
        // First fit takes the lowest address; the one-unit remainder is offered and dropped.
        after(
            Outcome::Placed(5, 5),
            5,
            &[(38, 2), (61, 3)],
            &[(0, 4), (10, 1), (12, 9), (22, 5), (38, 2), (61, 3)],
        ),
        // Two units fit both indexed runs and the dropped 4 at 0: the smallest indexed run takes them.
        after(
            Outcome::Placed(38, 2),
            5,
            &[(61, 3)],
            &[(0, 4), (10, 1), (12, 9), (22, 5), (61, 3)],
        ),
        // Nine units fit only the run the index dropped at the third call: it was free all along.
        after(
            Outcome::Placed(12, 9),
            5,
            &[(61, 3)],
            &[(0, 4), (10, 1), (22, 5), (61, 3)],
        ),
    ];
    assert_eq!(
        observed,
        ((2, in_a_row(&TWO_ENTRY_HELD)), expected),
        "a full index keeps the larger key of the offered run and its smallest entry, a dropped \
         run stays free, an indexed fit is the smallest indexed run that fits, and a miss is placed by \
         address-ordered first fit"
    );
}

/// The sibling without the fault: two returns into a two-entry index that holds one run.
#[test]
fn an_index_with_room_drops_nothing_and_holds_every_maximal_free_run() {
    let held = [4, 1, 6, 1, 9, 1, 5, 1, 12, 24];
    let calls = [Call::Return(12, 9), Call::Return(28, 12), Call::Reserve(10)];
    let observed = run(64, 16, &held, &calls);

    let expected = vec![
        // The 24-unit tail at 40 is held, so the first return finds an empty index.
        after(Outcome::Returned, 0, &[(12, 9)], &[(12, 9)]),
        after(
            Outcome::Returned,
            0,
            &[(12, 9), (28, 12)],
            &[(12, 9), (28, 12)],
        ),
        after(
            Outcome::Placed(28, 10),
            0,
            &[(12, 9), (38, 2)],
            &[(12, 9), (38, 2)],
        ),
    ];
    assert_eq!(
        observed,
        ((2, in_a_row(&held)), expected),
        "while the index has dropped none it holds every maximal free run"
    );
}

/// The lengths held for the two offers below, which lie in a row from unit 0 and leave a free tail of 8 units at 32.
/// The extents held between the 3-unit and the first 12-unit one keep each returned run an offer of its own.
const OFFER_HELD: [u32; 4] = [3, 5, 12, 12];

#[unit_fixture]
/// Holds [`OFFER_HELD`] on a 40-unit volume of `slots` slots, which give the index `capacity` entries, returns the
/// 3-unit extent and then the first 12-unit one, and gives `drops()`, the indexed runs and the free runs before the
/// returns and after each. The allocator's own invariants are checked after each return.
fn two_offers(slots: usize, capacity: usize) -> [(u64, Vec<Span>, Vec<Span>); 3] {
    let mut tables = Tables::new(40, slots);
    let mut allocator = tables.init();
    assert_eq!(allocator.capacity(), capacity);
    let placed: Vec<Outcome> = OFFER_HELD
        .iter()
        .map(|&len| call(&mut allocator, Call::Reserve(len)))
        .collect();
    assert_eq!(placed, in_a_row(&OFFER_HELD));
    let state = |allocator: &ExtentAllocator<'_>| {
        (
            allocator.drops(),
            allocator.indexed_runs(),
            allocator.free_set(),
        )
    };
    let held = state(&allocator);
    assert_eq!(call(&mut allocator, Call::Return(0, 3)), Outcome::Returned);
    allocator.check(METADATA_UNITS);
    let short = state(&allocator);
    assert_eq!(call(&mut allocator, Call::Return(8, 12)), Outcome::Returned);
    allocator.check(METADATA_UNITS);
    [held, short, state(&allocator)]
}

/// Eight slots give the index one entry, the free tail. The 3-unit run is the smaller and stays out; the 12-unit
/// run is the larger, so the tail leaves the index and stays free. Each offer to the full index counts one drop.
#[test]
fn a_one_entry_index_counts_a_drop_for_a_smaller_and_for_a_larger_offered_run() {
    assert_eq!(
        two_offers(8, 1),
        [
            (0, vec![(32, 8)], vec![(32, 8)]),
            (1, vec![(32, 8)], vec![(0, 3), (32, 8)]),
            (2, vec![(8, 12)], vec![(0, 3), (8, 12), (32, 8)]),
        ],
        "a full index leaves out the smaller of the offered run and its smallest entry, counts one drop \
         for each offer, and the run left out stays free"
    );
}

/// The sibling with room: twenty-four slots give the index three entries, the same two returns index both runs
/// beside the tail, and nothing is dropped.
#[test]
fn a_three_entry_index_indexes_the_same_two_returned_runs_and_drops_nothing() {
    assert_eq!(
        two_offers(24, 3),
        [
            (0, vec![(32, 8)], vec![(32, 8)]),
            (0, vec![(0, 3), (32, 8)], vec![(0, 3), (32, 8)]),
            (
                0,
                vec![(0, 3), (8, 12), (32, 8)],
                vec![(0, 3), (8, 12), (32, 8)]
            ),
        ],
        "an index with room indexes every returned run and drops nothing"
    );
}

/// The offered run is the larger: the one entry leaves the index, stays free, and first fit still places in it.
#[test]
fn a_one_entry_index_replaces_its_entry_with_a_larger_offered_run() {
    let held = [10, 1, 25];
    let calls = [Call::Return(0, 10), Call::Reserve(8), Call::Reserve(4)];
    let observed = run(40, 8, &held, &calls);

    let expected = vec![
        after(Outcome::Returned, 1, &[(0, 10)], &[(0, 10), (36, 4)]),
        after(Outcome::Placed(0, 8), 1, &[(8, 2)], &[(8, 2), (36, 4)]),
        // Four units miss the indexed 2 at 8: first fit finds the dropped tail.
        after(Outcome::Placed(36, 4), 1, &[(8, 2)], &[(8, 2)]),
    ];
    assert_eq!(
        observed,
        ((1, in_a_row(&held)), expected),
        "a full index replaces its smallest entry with a larger offered run, and the entry's run \
         stays free"
    );
}

/// Two runs of one length: the key is `(len, start)`, so the higher start is the larger key whichever
/// of the two is offered.
#[test]
fn a_one_entry_index_keeps_the_higher_start_of_two_runs_of_one_length() {
    // The 8-unit tail at 32 is indexed; the 8 units returned at 0 are the smaller key.
    let low_offered = run(40, 8, &[8, 24], &[Call::Return(0, 8)]);
    // The 8 units at 0 enter first, over the one-unit tail; the 8 units returned at 31 are the larger key.
    let held = [8, 1, 22, 8, 1];
    let high_offered = run(41, 8, &held, &[Call::Return(0, 8), Call::Return(31, 8)]);

    assert_eq!(
        (low_offered, high_offered),
        (
            (
                (1, in_a_row(&[8, 24])),
                vec![after(Outcome::Returned, 1, &[(32, 8)], &[(0, 8), (32, 8)])],
            ),
            (
                (1, in_a_row(&held)),
                vec![
                    after(Outcome::Returned, 1, &[(0, 8)], &[(0, 8), (40, 1)]),
                    after(
                        Outcome::Returned,
                        2,
                        &[(31, 8)],
                        &[(0, 8), (31, 8), (40, 1)]
                    ),
                ],
            ),
        ),
        "between two runs of one length a full index keeps the higher start, the larger key"
    );
}
