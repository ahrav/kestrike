//! A counted batch of fills, or of hits of the filled keys, sent through the owner's serving loop over any of the cell's rigs: one run prints `BATCH` as the counted work starts and `WORK` as it ends.
//!
//! The module puts the cell's harness together again. `requests` makes the rows of a batch and folds their work into the digest of the `WORK` line. `sums` keeps the checksum of the bytes each get returned, in the slot of its request. `run` carries a batch's stretches over any `CellRig`: the owner's zeroing, open, clean stop and stop, and the timed loop's closed mode.
//!
//! The work line follows the seed, the row, the two counts and the workload's classes and weights, and no order in which the requests end. A run that opens otherwise than its row asks, or in which a request ends otherwise than acknowledged or hit, is cut.

mod requests;
mod run;
mod run_tests;
mod sums;
mod sums_tests;
