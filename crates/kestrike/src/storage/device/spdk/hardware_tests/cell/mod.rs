//! `owner` opens, clean-stops and zeroes one device's cache over a rig in the test build. `ops` runs fills, invalidations and gets over an open tenure.

pub(super) mod binding;
#[cfg(test)]
mod binding_tests;
pub(super) mod cap;
pub(super) mod channel;
pub(super) mod commands;
#[cfg(test)]
mod commands_tests;
pub(super) mod device;
#[cfg(test)]
mod device_tests;
pub(super) mod exercise;
pub(super) mod extend;
#[cfg(test)]
mod extend_tests;
pub(super) mod inputs;
pub(super) mod json;
pub(super) mod ledger;
pub(super) mod measure;
#[cfg(test)]
mod measure_tests;
pub(super) mod merge;
#[cfg(test)]
mod merge_tests;
pub(super) mod ops;
pub(super) mod owner;
#[cfg(test)]
mod owner_tests;
pub(super) mod pattern;
pub(super) mod phases;
pub(super) mod record;
pub(super) mod rules;
pub(super) mod said;
pub(super) mod samples;
pub(super) mod shape;
#[cfg(test)]
pub(super) mod sim;
pub(super) mod state;
pub(super) mod subcommands;
pub(super) mod tape;
pub(super) mod timed;
pub(super) mod tools;
#[cfg(test)]
mod tools_tests;
pub(super) mod units;
#[cfg(test)]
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
#[cfg(test)]
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::storage_unit_test! { $($test)* } };
}

#[cfg(test)]
mod cap_tests;
#[cfg(test)]
mod channel_tests;
#[cfg(test)]
mod exercise_tests;
#[cfg(test)]
mod inputs_tests;
#[cfg(test)]
mod ledger_tests;
#[cfg(test)]
mod measure_steps_tests;
#[cfg(test)]
mod phases_tests;
#[cfg(test)]
mod plan_tests;
#[cfg(test)]
mod rules_tests;
#[cfg(test)]
mod shape_tests;
#[cfg(test)]
mod state_tests;
#[cfg(test)]
mod subcommands_tests;
#[cfg(test)]
mod tape_tests;
#[cfg(test)]
mod timed_tests;
#[cfg(test)]
mod workload_tests;
