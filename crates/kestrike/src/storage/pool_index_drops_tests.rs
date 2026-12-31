//! `PoolLedger::index_drops` counts the free runs the extent allocator's run index has left out since
//! initialization: on a volume of one part, as the scene's, the runs a full index left out. Each stays free and reachable through first fit; a count that keeps rising shows
//! free runs outnumbering the index's `slot_count.div_ceil(8)` entries. A request that only unindexed runs
//! fit is placed by address-ordered first fit through the summaries.
//!
//! The scene reserves eight extents of one unit each, which first fit places on units 0 to 7, so the one
//! free run starts at unit 8. It returns the extents on units 0, 2 and 4: no two of these touch and none
//! touches unit 8, so each return adds one free run. It then reserves three more extents of one unit.
//! On a storage of eight slots the index has one entry, which the run at unit 8 fills: each return finds
//! the index full and leaves one run out. The three later reservations take three of the four free runs,
//! of which the index holds one, so at least two of them are placed on a run the index left out.
//! The sibling runs the same steps on a storage of sixty-four slots, whose index has eight entries and so
//! room for all four runs.
//!
//! The expected counts come from the scene's own arithmetic over the runs it frees and the index's
//! entries; the ledger is read through `Storage::pool_report`.

use super::budget::WorkBudget;
use super::layout::IO_UNIT;
use super::release::{ReturnError, ReturnOutcome};
use super::test_platform::TestPlatform;
use super::{PlacementConfig, Storage, StorageConfig};

const PAGE: usize = 4096;
/// Extents the scene reserves first, one unit each.
const HELD: usize = 8;
/// The units whose extents the scene returns, in this order.
const RETURNED: [u64; 3] = [0, 2, 4];
/// Extents the scene reserves after the returns.
const LATER: usize = 3;

/// The ledger's `index_drops` and its free bytes.
type Ledger = (u64, usize);

#[derive(Debug)]
struct Seen {
    units: usize,
    /// The index's entries: `slot_count.div_ceil(8)`.
    entries: usize,
    /// `(start unit, units)` of each extent reserved first, in reservation order.
    held: Vec<(u64, u32)>,
    start: Ledger,
    /// Each return's outcome and the ledger after it.
    returns: Vec<(Result<ReturnOutcome, ReturnError>, Ledger)>,
    /// `(start unit, units)` of each later reservation, `None` for one the storage refused.
    later: Vec<Option<(u64, u32)>>,
    end: Ledger,
}

fn budget() -> WorkBudget {
    WorkBudget::new(1 << 12)
}

fn ledger(storage: &Storage<TestPlatform>) -> Ledger {
    let ledger = storage.pool_report().unwrap().ledger.unwrap();
    (ledger.index_drops, ledger.raw.free)
}

/// Runs the scene on a storage of `slot_count` slots and one unit per slot plus the one-unit clean reserve.
fn run(slot_count: usize) -> Seen {
    let units = slot_count + 1;
    let config = StorageConfig {
        page_size: PAGE,
        engine_budget: 1 << 24,
        body_cap: 200,
        metadata_cap: Some(16),
        lease_limit: 1024,
        object_rights: 64,
        reader_limit: 4,
        volume: crate::storage::test_volume(units * IO_UNIT, slot_count),
    };
    let placement = PlacementConfig { control_home: 0 };
    let storage = Storage::initialize(
        &config.validate().unwrap(),
        &placement,
        TestPlatform::heap(PAGE),
    )
    .unwrap();
    let reserve = || storage.reserve(Some(8), Some(100), &mut budget());
    let mut owners: Vec<_> = (0..HELD).map(|_| reserve().ok()).collect();
    let held = owners
        .iter()
        .flatten()
        .map(|owner| (owner.locator().start_unit(), owner.locator().len_units()))
        .collect();
    let start = ledger(&storage);
    let mut returns = Vec::new();
    for unit in RETURNED {
        let at = owners.iter().position(|owner| {
            owner
                .as_ref()
                .is_some_and(|owner| owner.locator().start_unit() == unit)
        });
        if let Some(owner) = at.and_then(|at| owners[at].take()) {
            let outcome = storage.return_allocation(owner.release(), &mut budget());
            returns.push((outcome, ledger(&storage)));
        }
    }
    let placed: Vec<_> = (0..LATER).map(|_| reserve().ok()).collect();
    let later = placed
        .iter()
        .map(|owner| {
            owner
                .as_ref()
                .map(|owner| (owner.locator().start_unit(), owner.locator().len_units()))
        })
        .collect();
    let end = ledger(&storage);
    drop((owners, placed));
    Seen {
        units,
        entries: slot_count.div_ceil(8),
        held,
        start,
        returns,
        later,
        end,
    }
}

/// Judges the scene: the ledger after each return and after the later reservations, against the count of
/// free runs the scene made and the index's entries.
fn judge(seen: &Seen) {
    assert_eq!(
        seen.held,
        (0..HELD as u64).map(|unit| (unit, 1)).collect::<Vec<_>>(),
        "premise: the first extents take units 0 to 7, one each"
    );
    assert!(
        seen.units > HELD,
        "premise: a free run starts past the held extents"
    );
    let free = |returned: usize| (seen.units - HELD + returned) * IO_UNIT;
    assert_eq!(
        seen.start,
        (0, free(0)),
        "premise: nothing was left out before the first return"
    );
    // One free run before the first return. Each return adds one run, and the index leaves one run out
    // each time a run arrives while every entry is taken.
    let mut drops = 0;
    let expected: Vec<_> = (1..=RETURNED.len())
        .map(|returned| {
            drops += u64::from(returned >= seen.entries);
            (Ok(ReturnOutcome::Returned), (drops, free(returned)))
        })
        .collect();
    assert_eq!(
        seen.returns, expected,
        "index_drops counts each free run the full index left out, and each returned unit is free"
    );
    let mut open: Vec<u64> = RETURNED
        .into_iter()
        .chain(HELD as u64..seen.units as u64)
        .collect();
    for (nth, placed) in seen.later.iter().enumerate() {
        let landed = placed.and_then(|(unit, units)| {
            let at = open.iter().position(|&free| free == unit)?;
            (units == 1).then(|| open.remove(at))
        });
        assert!(
            landed.is_some(),
            "later reservation {nth} is placed on a free unit: {placed:?}, free units {open:?}"
        );
    }
    assert_eq!(
        seen.end,
        (drops, free(RETURNED.len() - LATER)),
        "placing on the free runs leaves the count of runs left out as it was"
    );
}

/// an index of one entry leaves out each run a return frees beside the run it holds, the ledger
/// counts one for each, every returned unit stays free, and later reservations are placed on those runs.
#[test]
fn a_full_run_index_counts_each_run_it_leaves_out_and_the_runs_stay_placeable() {
    let seen = run(8);
    assert_eq!(seen.entries, 1, "premise: the index has one entry");
    judge(&seen);
    assert_eq!(
        seen.end.0,
        RETURNED.len() as u64,
        "three runs arrived at a full index"
    );
    // The index's one entry holds the run at unit 8: the key of each returned run, one unit at a lower
    // start, is below that entry's, so the run stays out. The first later reservation takes the indexed
    // run. The index then holds no run, and first fit places the next two on the lowest free units.
    assert_eq!(
        seen.later,
        [8, 0, 2].map(|unit| Some((unit, 1))),
        "the indexed run is taken first, then the runs left out in address order"
    );
}

/// The sibling: the same returns and reservations on a storage whose index has room for every free run.
#[test]
fn a_run_index_with_room_leaves_no_run_out() {
    let seen = run(64);
    assert_eq!(seen.entries, 8, "premise: the index has eight entries");
    judge(&seen);
    assert_eq!(seen.end.0, 0, "no run arrived at a full index");
    // The index holds all four runs, and a reservation takes its smallest key of at least one unit: the
    // one-unit runs in ascending start order, ahead of the long run at unit 8.
    assert_eq!(
        seen.later,
        [0, 2, 4].map(|unit| Some((unit, 1))),
        "each later reservation takes the lowest of the indexed one-unit runs"
    );
}
