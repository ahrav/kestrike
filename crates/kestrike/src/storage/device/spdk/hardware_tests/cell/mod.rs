//! `owner` opens, clean-stops and zeroes one device's cache over a rig in the test build. `ops` runs fills, invalidations and gets over an open tenure.

pub(super) mod binding;
mod binding_tests;
pub(super) mod cap;
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_worker! {
mod cap_tests;
}
}
}
pub(super) mod channel;
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_worker! {
mod channel_tests;
}
}
}
pub(super) mod commands;
mod commands_tests;
pub(super) mod device;
mod device_tests;
pub(super) mod exercise;
mod exercise_tests;
pub(super) mod extend;
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_worker! {
mod extend_tests;
}
}
}
pub(super) mod inputs;
mod inputs_tests;
pub(super) mod json;
pub(super) mod ledger;
mod ledger_tests;
pub(super) mod measure;
mod measure_steps_tests;
mod measure_tests;
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_worker! {
pub(super) mod merge;
}
}
}
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_worker! {
mod merge_tests;
}
}
}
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
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_worker! {
mod shape_tests;
}
}
}
pub(super) mod sim;
pub(super) mod state;
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_worker! {
mod state_tests;
}
}
}
pub(super) mod tape;
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_worker! {
mod tape_tests;
}
}
}
pub(super) mod timed;
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_worker! {
mod timed_tests;
}
}
}
pub(super) mod tools;
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_worker! {
mod tools_tests;
}
}
}
pub(super) mod units;
mod units_tests;
pub(super) mod workload;
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_worker! {
mod workload_tests;
}
}
}
