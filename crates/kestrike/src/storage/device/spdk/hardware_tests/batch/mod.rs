//! A short measure on the cell's volume: one run sends a counted batch of fills, or of hits of the filled keys, through the owner's serving loop, prints `BATCH` as the counted work starts and `WORK` as it ends, and leaves one record that `judged` reads.
//!
//! The module calls the cell's owner, timed loop and operations in the cell's own order. `given` reads the variables and the workload file. `kept` lists the entries of the state directory that a run removes or replaces and walks an input's path apart from them. `requests` makes the rows of a batch and folds their work into the digest of the `WORK` line. `sums` keeps, for a get that ended hit, the checksum of the bytes that a complete read of its key at its version returned, in the slot of its request; a get that ended otherwise, and a hit with no such read, leaves its slot empty. `run` carries a batch's stretches over any `CellRig`: the owner's zeroing, open, clean stop and stop, and the timed loop's closed mode. `measure` binds the volume through the cell's binder and states the standing frame's calls again around those stretches. `record` is the run's record, and `judged` prints the cell's result line from it.
//!
//! The work line is a checksum of the counted requests in the order of the rows, the same for every order in which the requests end. A row `hit` folds each drawn key, the count of the bytes its get returned and their checksum, so its digest follows the seed, the two counts and the workload's classes and weights. A row `fill` folds each key and the record length of its class, so its digest follows the count of fills and, through the class the pattern draws for each key, the seed, the classes and the weights. A run that is cut, that opens otherwise than its row asks, or in which a request ends otherwise than acknowledged or hit publishes no record.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::cell_unit_test! { $($test)* } };
}

crate::outside_storage_unit! {
crate::outside_net_unit! {
mod given;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod given_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod judged;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod judged_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod kept;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod measure;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod measure_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod record;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod record_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod requests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod run;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod run_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod sums;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod sums_tests;
}
}
