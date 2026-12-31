//! The gated owner runs one cache-owner tenure on a cell rig.

pub(super) mod commands;
mod commands_tests;
mod ops;
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_worker! {
mod ops_tests;
}
}
}
pub(super) mod owner;
mod owner_tests;
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_worker! {
mod relay;
}
}
}
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_worker! {
mod relay_tests;
}
}
}
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_worker! {
pub(super) mod sizing;
}
}
}
