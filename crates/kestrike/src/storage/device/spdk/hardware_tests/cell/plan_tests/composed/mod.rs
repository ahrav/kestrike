use super::super as cell;

mod file;
mod fragments_tests;
mod full_tests;
mod input;
mod input_tests;
mod journal_tests;
mod measure;
mod measure_tests;
mod ops;
mod ops_tests;
mod plan;
mod publish_tests;
mod rig;
mod rig_tests;
mod run;
mod run_tests;
mod standing_tests;
mod tape;
mod turn;
mod turn_tests;
mod young_tests;

pub(super) fn takes(bytes: &[u8]) -> bool {
    input::Composed::parse(bytes).is_ok()
}
