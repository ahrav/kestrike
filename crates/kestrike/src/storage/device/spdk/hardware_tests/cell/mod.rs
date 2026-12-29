//! `owner` opens, clean-stops and zeroes one device's cache over a rig in the test build. `ops` runs fills, invalidations and gets over an open tenure.

#[cfg(test)]
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::cell_unit_test! { $($test)* } };
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the command that runs the shipped owner in the cell alone starts the peer"
    )
)]
pub(super) mod ahead;
pub(super) mod arrival;
#[cfg(test)]
mod arrival_tests;
pub(super) mod binding;
#[cfg(test)]
mod binding_tests;
pub(super) mod boundary;
#[cfg(test)]
mod boundary_tests;
pub(super) mod cap;
#[cfg(test)]
mod cap_tests;
pub(super) mod channel;
#[cfg(test)]
mod channel_tests;
pub(super) mod clocked;
#[cfg(test)]
mod clocked_tests;
pub(super) mod commands;
#[cfg(test)]
binding::head_form! {
pub(super) mod counted;
pub(super) mod shipped;
mod shipped_tests;
mod shipped_hdd_tests;
}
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
mod extend_tests;
pub(super) mod holds;
#[cfg(test)]
mod holds_tests;
pub(super) mod inputs;
#[cfg(test)]
mod inputs_tests;
pub(super) mod journal;
#[cfg(test)]
mod journal_tests;
pub(super) mod json;
pub(super) mod ledger;
#[cfg(test)]
mod ledger_tests;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the command that runs the shipped owner in the cell alone calls the load"
    )
)]
pub(super) mod loads;
#[cfg(test)]
mod loads_tests;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the command that runs the shipped owner in the cell alone plays a tape"
    )
)]
pub(super) mod loads_tape;
#[cfg(test)]
mod loads_tape_tests;
pub(super) mod measure;
#[cfg(test)]
mod measure_steps_tests;
#[cfg(test)]
pub(super) mod measure_tests;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the command that runs the shipped owner in the cell alone builds the rings"
    )
)]
pub(super) mod memory;
#[cfg(test)]
mod memory_tests;
pub(super) mod merge;
#[cfg(test)]
mod merge_tests;
pub(super) mod ops;
pub(super) mod owner;
#[cfg(test)]
mod owner_tests;
pub(super) mod pattern;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the command that runs the shipped owner in the cell alone starts the peer"
    )
)]
pub(super) mod peer;
#[cfg(test)]
mod peer_tests;
pub(super) mod phases;
#[cfg(test)]
mod phases_tests;
#[cfg(test)]
mod plan_tests;
pub(super) mod record;
pub(super) mod replace;
#[cfg(test)]
mod replace_tests;
pub(super) mod returned;
#[cfg(test)]
mod returned_tests;
pub(super) mod rules;
#[cfg(test)]
mod rules_tests;
pub(super) mod said;
pub(super) mod samples;
pub(super) mod seconds;
#[cfg(test)]
mod seconds_tests;
pub(super) mod shape;
#[cfg(test)]
mod shape_tests;
#[cfg(test)]
pub(super) mod sim;
pub(super) mod state;
#[cfg(test)]
mod state_tests;
pub(super) mod subcommands;
#[cfg(test)]
mod subcommands_tests;
pub(super) mod tape;
#[cfg(test)]
mod tape_tests;
pub(super) mod timed;
#[cfg(test)]
mod timed_tests;
pub(super) mod tools;
#[cfg(test)]
mod tools_tests;
pub(super) mod units;
#[cfg(test)]
mod units_tests;
pub(super) mod workload;
#[cfg(test)]
mod workload_tests;
