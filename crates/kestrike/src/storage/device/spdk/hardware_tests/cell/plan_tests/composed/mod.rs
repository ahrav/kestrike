#[cfg(not(test))]
use super as cell;
#[cfg(test)]
use super::super as cell;

mod file;
mod full_run;
#[cfg(test)]
mod full_tests;
mod input;
#[cfg(test)]
mod input_tests;
mod measure;
#[cfg(test)]
mod measure_tests;
mod ops;
#[cfg(test)]
mod ops_tests;
mod plan;
#[cfg(test)]
mod publish_tests;
mod rig;
#[cfg(test)]
mod rig_tests;
mod run;
#[cfg(test)]
mod run_tests;
mod tape;

/// The composed measure under the binder that `kind` makes; the exit status.
#[cfg(not(test))]
pub(super) fn entry(var: cell::commands::Var<'_>, kind: cell::measure::Kind<'_>) -> i32 {
    measure::command(var, kind)
}

#[cfg(test)]
pub(super) fn takes(bytes: &[u8]) -> bool {
    input::Composed::parse(bytes).is_ok()
}
