//! `owner` opens, clean-stops and zeroes one device's cache over a rig in the test build. `ops` runs fills, invalidations and gets over an open tenure.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::cell_unit_test! { $($test)* } };
}

pub(super) mod binding;
mod binding_tests;
pub(super) mod cap;
mod cap_tests;
pub(super) mod channel;
mod channel_tests;
pub(super) mod commands;
mod commands_tests;
pub(super) mod device;
mod device_tests;
pub(super) mod exercise;
mod exercise_tests;
pub(super) mod extend;
mod extend_tests;
pub(super) mod inputs;
mod inputs_tests;
pub(super) mod json;
pub(super) mod ledger;
mod ledger_tests;
pub(super) mod measure;
mod measure_steps_tests;
mod measure_tests;
pub(super) mod merge;
mod merge_tests;
pub(super) mod ops;
pub(super) mod owner;
mod owner_tests;
pub(super) mod pattern;
pub(super) mod phases;
mod phases_tests;
pub(super) mod record;
pub(super) mod rules;
mod rules_tests;
pub(super) mod said;
pub(super) mod samples;
pub(super) mod shape;
mod shape_tests;
pub(super) mod sim;
pub(super) mod state;
mod state_tests;
pub(super) mod tape;
mod tape_tests;
pub(super) mod timed;
mod timed_tests;
pub(super) mod tools;
mod tools_tests;
pub(super) mod units;
mod units_tests;
pub(super) mod workload;
mod workload_tests;
