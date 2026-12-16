//! A counted batch of fills, or of hits of the filled keys, sent through the owner's serving loop over any of the cell's rigs: one run prints `BATCH` as the counted work starts and `WORK` as it ends.
//!
//! The module calls the cell's owner, timed loop and operations in the cell's own order. `requests` makes the rows of a batch and folds their work into the digest of the `WORK` line. `sums` keeps the checksum of the bytes each get returned, in the slot of its request. `run` carries a batch's stretches over any `CellRig`: the owner's zeroing, open, clean stop and stop, and the timed loop's closed mode.
//!
//! The work line is a checksum of the counted requests in the order of the rows, the same for every order in which the requests end. A row `hit` folds each drawn key, the count of the bytes its get returned and their checksum, so its digest follows the seed, the two counts and the workload's classes and weights. A row `fill` folds each key and the record length of its class, so its digest follows the count of fills and, through the class the pattern draws for each key, the seed, the classes and the weights. A run that opens otherwise than its row asks, or in which a request ends otherwise than acknowledged or hit, is cut.

mod requests;
mod run;
mod run_tests;
mod sums;
mod sums_tests;
