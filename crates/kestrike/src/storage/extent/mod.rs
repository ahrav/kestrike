//! The extent allocator of one volume: a free-unit bitmap under radix run summaries, a capped best-fit index of the bitmap's maximal free runs in one B+ tree per run length below 256 units and one for longer runs, and the raw-byte ledger.
//!
//! Invariants owned by this module:
//!
//! - Bitmap truth: one bit per [`IO_UNIT`](super::IO_UNIT), set while the unit is free; bits past the volume stay clear, and the set bits count the ledger's free units.
//!   Held extents are clear runs, pairwise disjoint and inside the volume; a return sets its extent's bits, so the extent and its free neighbours form one run.
//!   [`ExtentAllocator::hold`] leaves the extent's bits clear.
//! - Summary agreement: after every call each summary node holds the free run at its start, its longest free run and the free run at its end, over the bitmap below it.
//! - Index: the index holds at most [`index_capacity`] entries keyed by `(len.min(2^24 - 1), start)`. Each entry represents a maximal free run within one part; part boundaries split contiguous free space into separate runs.
//!   While it has dropped none it holds every such run; an offer to a full index keeps the larger key of the offered run and the smallest entry, and a dropped run stays free in the bitmap.
//! - Fit rule at zero places and one part: a reservation of `n` units takes the smallest indexed key at least `(n, 0)`, the exact best fit among indexed runs shorter than `2^24 - 1` units and the lowest start among indexed runs of at least `2^24 - 1` units, and keeps the run's low `n` units.
//!   When the index holds no fitting run, address-ordered first fit through the summaries places it; a root whose longest run is below `n` refuses after one read.
//! - Fit rule at several parts: for `n < 256` units the lookup reads the first leaf of the lowest nonempty exact tree for lengths at least `n`. With none, or for `n >= 256`, it reads the tree of longer runs: where the volume holds runs of at least `2^24 - 1` units, whose keys hold no length, they take turns by part, and the lookup takes the lowest such run at or after the first unit of the turn's part; otherwise, and with no such run there, it reads that tree's last leaf, which holds its greatest `(len.min(2^24 - 1), start)` keys. Among a leaf's runs that hold `n` units the reservation takes the run whose part has the fewest records out, then the run whose half of the 2 GiB period of device addresses has the fewest records out, then the lowest start in an exact tree and, in the tree of longer runs, the most counted units and then the greatest key, and takes its lowest `n` units. A run counts its length; the run that ends at the payload's end counts the units from its start to the last part's even end, one stride past that part's first unit. The turn's part is the first with the fewest records out at or after the part that the free units name, one part on for each full-extent charge of units placed. A record is out while its slot is filling: from the placement of its units until its completion, the retirement of the filling slot, or the return of its reserved units; the storage counts the records of one extent. A count moves by one at each such event and stops at 255 and at zero, so past 255 records out in a part it can read low until that part's records have ended. The count orders the runs and decides nothing else, and it orders them only in a reservation whose limit is at least the bound of the span asked for, which funds the take of any run the lookup reads; under a smaller limit the reservation takes the greatest key of the last leaf, or the first key of the exact tree.
//!   An index miss refuses while the index has dropped no run. After a drop, an index miss reads the bitmap's stretches of `n` free units in address order and takes the lowest run of `n` units that lies inside one part. A stretch that holds none lies across a part's edge, so the search passes at most one stretch an edge, and it refuses where its visits reach the share of the work bound that the searches have. All `n` units of a successful reservation lie in one part.
//! - Bounded work: a reservation or a return counts every bitmap word and summary node its searches and its held check read, the reads a full recomputation of the summaries over its marked units makes, and every index node its lookups, insertions and removals read or rebalance, and [`work_bound`] bounds that count from the volume, the slot count and the largest extent.
//!   A reservation preflights the limit its caller passes, refuses `NoFit` before any change when its search's visits exceed the limit, and debits its visits capped at the limit; a return counts its visits and debits nothing; a release or a service call charges the count to its caller's budget, and a reservation rollback returns uncharged within the bound the reservation preflighted.
//! - Placeable count: the root holds the full-extent charge `c`, fixed at initialization and kept by a restore, and the sum over the maximal free runs of the parts of each run's largest multiple of `c`, at most the free units.
//!   A reservation of `n` units from the low end of a run of `L` units changes it by `f(L - n) - f(L)`, a return joining `low..start` and `end..high` inside one part by `f(high - low) - f(start - low) - f(high - end)`, a return of an extent across a part's edge by the sum of `f` over the joined run's segments in each part less `f(start - low)` and `f(high - end)`, and a bulk fill sets it to the sum of `f` over the runs it frees, with `f(L) = L - L mod c`; each update takes maximal free-run lengths from the bitmap, from an index entry that names one, or from the runs a bulk fill marks, so the count is the same whichever runs the index drops.
//! - Ledger conservation: [`RawPartition`] transitions keep metadata fixed; metadata, free, reserved, resident, retired, and waste sum to the volume's raw bytes after every call.
//! - Fixed tables: the allocator borrows its root record, its space words and its index nodes ([`index_table_nodes`] for the slot count) from the caller, initializes them in place and keeps their sizes fixed; every call runs without heap allocation.
//! - Every refusal leaves the bitmap, the summaries, the index, the placeable count and the ledger unchanged; a `NoFit` or `Ledger` refusal debits its search's visits capped at the limit, and a `Length` or `BudgetExhausted` refusal debits nothing.
//! - An [`ExtentLocator`] packs a start below `2^37` and a length below `2^24` units and decodes to exactly those values; its record-end tail changes neither.

mod allocator;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod allocator_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod best_fit_tests;
mod bitmap;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod bitmap_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod chunk_split_tests;
#[cfg(test)]
mod free_runs;
mod index;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod index_drop_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod index_tests;
mod locator;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod ordered_tests;
mod partition;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod partition_tests;
mod parts;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod parts_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod placeable_join_tests;
mod plan;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod replay_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod return_refusal_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod saturated_key_tests;
mod summary;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod summary_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod unfunded_reserve_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod work_limit_tests;

pub(crate) use allocator::{
    ExtentAllocator, ExtentRefusal, ExtentRoot, HOLD_LIMIT, HoldFloor, empty_placeable,
    hold_unit_limit, index_capacity, index_table_nodes, space_words, work_bound,
};
pub(crate) use index::RunNode;
pub use locator::{ExtentLocator, LOCATOR_LEN_LIMIT, LOCATOR_START_LIMIT, LocatorError};
pub(crate) use partition::HeldPhase;
pub use partition::{LedgerOverflow, RawPartition};
pub(crate) use parts::{GROUP_UNITS, PARTS, part_count};
