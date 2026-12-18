//! `owner` opens, clean-stops and zeroes one device's cache over a rig in the test build. `ops` runs fills, invalidations and gets over an open tenure.

pub(super) mod binding;
mod binding_tests;
pub(super) mod cap;
pub(super) mod channel;
pub(super) mod commands;
mod commands_tests;
pub(super) mod device;
mod device_tests;
pub(super) mod exercise;
pub(super) mod extend;
mod extend_tests;
pub(super) mod inputs;
pub(super) mod json;
pub(super) mod ledger;
pub(super) mod measure;
mod measure_tests;
pub(super) mod merge;
mod merge_tests;
pub(super) mod ops;
pub(super) mod owner;
mod owner_tests;
pub(super) mod pattern;
pub(super) mod phases;
pub(super) mod record;
pub(super) mod rules;
pub(super) mod said;
pub(super) mod samples;
pub(super) mod shape;
pub(super) mod sim;
pub(super) mod state;
pub(super) mod tape;
pub(super) mod timed;
pub(super) mod tools;
mod tools_tests;
pub(super) mod units;
mod units_tests;
pub(super) mod workload;

// The modules declared above take the `unit_test!` of `hardware_tests.rs`,
// so their tests build in the library's target: the entry modules, whose
// cases the hardware lane, a gate sheet or an exercise starts by name in the
// library's test executable, and the test files that start that executable
// with the name of a case that stays in it, whose case such a file starts
// by name, that call such a case as a function, that build a name from the
// crate's name, or whose case the start commit's recipe reads in that
// executable's listing. The test modules declared below take this macro, so
// their tests build in `storage_unit`, with the other tests of `storage`.
// A test stands in a module below, never beside the modules here, where it
// would build in `storage_unit` under no name the check gives that target.
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::storage_unit_test! { $($test)* } };
}

mod cap_tests;
mod channel_tests;
mod exercise_tests;
mod inputs_tests;
mod ledger_tests;
mod measure_steps_tests;
mod phases_tests;
mod rules_tests;
mod shape_tests;
mod state_tests;
mod tape_tests;
mod timed_tests;
mod workload_tests;
