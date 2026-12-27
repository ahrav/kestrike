//! `owner` opens, clean-stops and zeroes one device's cache over a rig in the test build. `ops` runs fills, invalidations and gets over an open tenure.

#[cfg(test)]
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::cell_unit_test! { $($test)* } };
}

pub(super) mod binding;
#[cfg(test)]
mod binding_tests;
pub(super) mod boundary;
crate::outside_storage_unit! {
crate::outside_net_unit! {
#[cfg(test)]
mod boundary_tests;
}
}
pub(super) mod cap;
crate::outside_storage_unit! {
crate::outside_net_unit! {
#[cfg(test)]
mod cap_tests;
}
}
pub(super) mod channel;
crate::outside_storage_unit! {
crate::outside_net_unit! {
#[cfg(test)]
mod channel_tests;
}
}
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
crate::outside_storage_unit! {
crate::outside_net_unit! {
#[cfg(test)]
mod extend_tests;
}
}
pub(super) mod holds;
crate::outside_storage_unit! {
crate::outside_net_unit! {
#[cfg(test)]
mod holds_tests;
}
}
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
#[cfg(test)]
mod phases_tests;
crate::outside_storage_unit! {
crate::outside_net_unit! {
#[cfg(test)]
mod plan_tests;
}
}
pub(super) mod record;
pub(super) mod replace;
crate::outside_storage_unit! {
crate::outside_net_unit! {
#[cfg(test)]
mod replace_tests;
}
}
pub(super) mod returned;
crate::outside_storage_unit! {
crate::outside_net_unit! {
#[cfg(test)]
mod returned_tests;
}
}
pub(super) mod rules;
#[cfg(test)]
mod rules_tests;
pub(super) mod said;
pub(super) mod samples;
pub(super) mod shape;
crate::outside_storage_unit! {
crate::outside_net_unit! {
#[cfg(test)]
mod shape_tests;
}
}
#[cfg(test)]
pub(super) mod sim;
pub(super) mod state;
crate::outside_storage_unit! {
crate::outside_net_unit! {
#[cfg(test)]
mod state_tests;
}
}
pub(super) mod subcommands;
crate::outside_storage_unit! {
crate::outside_net_unit! {
#[cfg(test)]
mod subcommands_tests;
}
}
pub(super) mod tape;
crate::outside_storage_unit! {
crate::outside_net_unit! {
#[cfg(test)]
mod tape_tests;
}
}
pub(super) mod timed;
crate::outside_storage_unit! {
crate::outside_net_unit! {
#[cfg(test)]
mod timed_tests;
}
}
pub(super) mod tools;
#[cfg(test)]
mod tools_tests;
pub(super) mod units;
#[cfg(test)]
mod units_tests;
pub(super) mod workload;
crate::outside_storage_unit! {
crate::outside_net_unit! {
#[cfg(test)]
mod workload_tests;
}
}
