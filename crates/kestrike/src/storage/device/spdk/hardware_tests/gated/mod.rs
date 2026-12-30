//! The gated owner runs one cache-owner tenure on a cell rig.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::cell_unit_test! { $($test)* } };
}

pub(super) mod authority;
mod authority_tests;
pub(super) mod boundary;
pub(super) mod boundary_tests;
mod ceiling;
mod ceiling_tests;
mod check;
mod check_tests;
mod clock;
mod clock_tests;
pub(super) mod commands;
mod commands_tests;
mod covered;
mod covered_tests;
pub(super) mod crash;
mod crash_tests;
pub(super) mod cut;
mod endings;
mod endings_tests;
pub(super) mod held;
mod held_tests;
pub(super) mod hold;
mod hold_tests;
mod instant;
mod instant_tests;
pub(super) mod instants;
mod instants_tests;
pub(super) mod late;
mod late_tests;
mod ops;
mod ops_tests;
pub(super) mod owner;
mod owner_reach_tests;
mod owner_tests;
mod point;
mod reading;
mod reading_tests;
mod relay;
mod relay_tests;
pub(super) mod replace;
mod replace_tests;
mod replayed;
mod replayed_tests;
mod returned;
mod returned_tests;
pub(super) mod root;
pub(super) mod sizing;
mod status;
pub(super) mod successor;
mod successor_tests;
mod takeover;
pub(super) mod zone;
pub(super) mod zone_tests;
