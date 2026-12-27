//! The gated owner runs one cache-owner tenure on a cell rig.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::cell_unit_test! { $($test)* } };
}

crate::outside_storage_unit! {
crate::outside_net_unit! {
pub(super) mod authority;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod authority_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
pub(super) mod boundary;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod boundary_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod check;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod check_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod clock;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod clock_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
pub(super) mod commands;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod commands_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod covered;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod covered_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
pub(super) mod crash;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod crash_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod endings;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod endings_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
pub(super) mod hold;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod hold_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod instant;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod instant_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
pub(super) mod instants;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod instants_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod ops;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod ops_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
pub(super) mod owner;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod owner_reach_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod owner_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod point;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod reading;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod reading_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod relay;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod relay_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
pub(super) mod replace;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod replace_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod returned;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod returned_tests;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
pub(super) mod sizing;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
pub(super) mod successor;
}
}
crate::outside_storage_unit! {
crate::outside_net_unit! {
mod successor_tests;
}
}
