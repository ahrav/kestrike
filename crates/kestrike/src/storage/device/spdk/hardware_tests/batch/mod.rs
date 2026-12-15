//! A short measure on the cell's volume: one run sends a counted batch of fills, or of hits of the filled keys, through the owner's serving loop, prints `BATCH` as the counted work starts and `WORK` as it ends, and leaves one record that `judged` reads.
//!
//! The module puts the cell's harness together again. `given` reads the variables and the workload file. `requests` makes the rows of a batch and folds their work into the digest of the `WORK` line. `sums` keeps the checksum of the bytes each get returned, in the slot of its request. `run` carries a batch's stretches over any `CellRig`: the owner's zeroing, open, clean stop and stop, and the timed loop's closed mode. `measure` binds the volume through the cell's binder and states the standing frame's calls again around those stretches. `record` is the run's record, and `judged` prints the cell's result line from it.
//!
//! The work line follows the seed, the row, the two counts and the workload's classes and weights, and no order in which the requests end. A run that is cut, that opens otherwise than its row asks, or in which a request ends otherwise than acknowledged or hit publishes no record.

mod given;
mod given_tests;
mod judged;
mod judged_tests;
mod measure;
mod measure_tests;
mod record;
mod record_tests;
mod requests;
mod run;
mod run_tests;
mod sums;
mod sums_tests;
