//! The gated owner runs one cache-owner tenure on a cell rig.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::cell_unit_test! { $($test)* } };
}

pub(super) mod authority;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod authority_tests;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
pub(super) mod boundary;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
pub(super) mod boundary_tests;
mod check;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod check_tests;
mod clock;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod clock_tests;
pub(super) mod commands;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod commands_tests;
mod covered;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod covered_tests;
pub(super) mod crash;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod crash_tests;
pub(super) mod cut;
mod endings;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod endings_tests;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
pub(super) mod held;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod held_tests;
pub(super) mod hold;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod hold_tests;
mod instant;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod instant_tests;
pub(super) mod instants;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod instants_tests;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
pub(super) mod late;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod late_tests;
mod ops;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod ops_tests;
pub(super) mod owner;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod owner_reach_tests;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod owner_tests;
mod point;
mod reading;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod reading_tests;
mod relay;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod relay_tests;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
pub(super) mod replace;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod replace_tests;
mod returned;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod returned_tests;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
pub(super) mod root;
pub(super) mod sizing;
mod status;
pub(super) mod successor;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod successor_tests;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
pub(super) mod zone;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
pub(super) mod zone_tests;
