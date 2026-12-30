use super::super as cell;

mod file;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod full_tests;
mod input;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod input_tests;
mod measure;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod measure_tests;
mod ops;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod ops_tests;
mod plan;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod publish_tests;
mod rig;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod rig_tests;
mod run;
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod run_tests;
mod tape;

pub(super) fn takes(bytes: &[u8]) -> bool {
    input::Composed::parse(bytes).is_ok()
}
