//! A short measure on the cell's volume: one run sends a counted batch of fills, or of hits of the filled keys, through the owner's serving loop, prints `BATCH` as the counted work starts and `WORK` as it ends, and leaves one record that `judged` reads. Row `fill` with the word `each` then reads its fills back and prints `READ`.
//!
//! The module calls the cell's owner, timed loop and operations in the cell's own order. `given` reads the variables, the workload file and the shape record of a run that names one. `kept` lists the entries of the state directory that a run removes or replaces and walks an input's path apart from them. `requests` makes the rows of a batch and folds their work into the digest of the `WORK` line. `sums` keeps, for a get that ended hit, the checksum of the bytes that a complete read of its key at its version returned, in the slot of its request; a get that ended otherwise, and a hit with no such read, leaves its slot empty. `run` carries a batch's stretches over any `CellRig`: the owner's zeroing, open, clean stop and stop, and the timed loop's closed mode. `measure` binds the volume through the cell's binder and runs those stretches inside the cell's own frame, `tenures`, over the cell's `Bound`. `record` is the run's record, and `judged` prints the cell's result line from it.
//!
//! The work line is a checksum of the counted requests in the order of the rows, the same for every order in which the requests end. A row `hit` folds each get's key, the count of the bytes the get returned and their checksum, so its digest follows the seed, the hits, the count of fills and the workload's classes and weights. A row `fill` folds each key and the record length of its class, so its digest follows the count of fills and, through the class the pattern draws for each key, the seed, the classes and the weights. A run that is cut, that opens otherwise than its row asks, or in which a request ends otherwise than acknowledged or hit publishes no record.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::cell_unit_test! { $($test)* } };
}

mod given;
mod given_tests;
mod judged;
mod judged_tests;
mod kept;
mod measure;
mod measure_tests;
mod record;
mod record_tests;
mod requests;
mod run;
mod run_tests;
mod sums;
mod sums_tests;
