//! The gated owner runs one cache-owner tenure on a cell rig.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::cell_unit_test! { $($test)* } };
}

mod authority;
crate::cell_unit_test! { mod authority_tests; }
mod check;
crate::cell_unit_test! { mod check_tests; }
pub(super) mod commands;
crate::cell_unit_test! { mod commands_tests; }
pub(super) mod crash;
crate::cell_unit_test! { mod crash_tests; }
mod endings;
crate::cell_unit_test! { mod endings_tests; }
mod hold;
crate::cell_unit_test! { mod hold_tests; }
mod instant;
crate::cell_unit_test! { mod instant_tests; }
pub(super) mod instants;
crate::cell_unit_test! { mod instants_tests; }
mod ops;
crate::cell_unit_test! { mod ops_tests; }
pub(super) mod owner;
crate::cell_unit_test! { mod owner_tests; }
mod reading;
crate::cell_unit_test! { mod reading_tests; }
mod relay;
crate::cell_unit_test! { mod relay_tests; }
pub(super) mod sizing;
