//! The owner submits a [`Job`] identifying one frame's held bytes to the [`Checker`] and retrieves the [`Verdict`] in a later call.

// `unit_test!` routes this module's tests to the library's test target.
#[cfg(test)]
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

#[cfg(all(test, loom))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod body_check_model;
mod checker;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod checker_tests;
mod checkers;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod checkers_tests;
mod job;
mod mail;
mod ring;
mod runtime;
pub(crate) mod worker;

pub use checker::{BodyChecker, Checker};
pub use checkers::{BodyCheckers, Checkers};
pub use job::{Held, Job, Refused, Verdict};
pub use runtime::{Mail, Runtime, Slot, Std, Word};
