//! `owner` opens, clean-stops and zeroes one device's cache over a rig in the test build. `ops` runs fills, invalidations and gets over an open tenure.

#[cfg(test)]
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::cell_unit_test! { $($test)* } };
}

pub(super) mod binding;
#[cfg(test)]
mod binding_tests;
pub(super) mod boundary;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod boundary_tests;
pub(super) mod cap;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod cap_tests;
pub(super) mod channel;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod channel_tests;
pub(super) mod clocked;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod clocked_tests;
pub(super) mod commands;
#[cfg(test)]
mod commands_tests;
pub(super) mod device;
#[cfg(test)]
mod device_tests;
pub(super) mod exercise;
#[cfg(test)]
mod exercise_tests;
pub(super) mod extend;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod extend_tests;
pub(super) mod holds;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod holds_tests;
pub(super) mod inputs;
#[cfg(test)]
mod inputs_tests;
pub(super) mod json;
pub(super) mod ledger;
#[cfg(test)]
mod ledger_tests;
pub(super) mod measure;
#[cfg(test)]
mod measure_steps_tests;
#[cfg(test)]
pub(super) mod measure_tests;
pub(super) mod merge;
#[cfg(test)]
mod merge_tests;
pub(super) mod ops;
pub(super) mod owner;
#[cfg(test)]
mod owner_tests;
pub(super) mod pattern;
pub(super) mod phases;
#[cfg(test)]
mod phases_tests;
#[cfg(test)]
mod plan_tests;
pub(super) mod record;
pub(super) mod replace;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod replace_tests;
pub(super) mod returned;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod returned_tests;
pub(super) mod rules;
#[cfg(test)]
mod rules_tests;
pub(super) mod said;
pub(super) mod samples;
pub(super) mod shape;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit)]
mod shape_tests;
#[cfg(test)]
pub(super) mod sim;
pub(super) mod state;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod state_tests;
pub(super) mod subcommands;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod subcommands_tests;
pub(super) mod tape;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod tape_tests;
pub(super) mod timed;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit)]
mod timed_tests;
pub(super) mod tools;
#[cfg(test)]
mod tools_tests;
pub(super) mod units;
#[cfg(test)]
mod units_tests;
pub(super) mod workload;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod workload_tests;
