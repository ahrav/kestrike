//! Outside `cfg(clippy)`, `storage_unit` compiles the `storage_unit_test!`
//! tests from `mod.rs`, with the test modules the tree hands whole to that
//! macro and without the ones it hands to another target's.
//!
//! Fixtures shared with other test targets can leave dead code, unused
//! imports, and unused macros in `storage_unit`.

#![allow(
    dead_code,
    unused_imports,
    unused_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the target compiles the fixtures of the other targets' unit tests without those tests, and unit tests can exercise host code outside the simulation harness"
)]

::core::include!("mod.rs");

#[macro_use]
extern crate unit_test_attribute;

macro_rules! library_unit_test {
    ($($test:tt)*) => {};
}
pub(crate) use library_unit_test;

macro_rules! net_unit_test {
    ($($test:tt)*) => {};
}
pub(crate) use net_unit_test;

macro_rules! failover_unit_test {
    ($($test:tt)*) => {};
}
pub(crate) use failover_unit_test;

#[cfg(not(clippy))]
macro_rules! storage_unit_test {
    (mod $module:ident;) => { mod $module; };
    ($($test:tt)*) => { #[::core::prelude::v1::test] $($test)* };
}

#[cfg(clippy)]
macro_rules! storage_unit_test {
    ($($test:tt)*) => {};
}
pub(crate) use storage_unit_test;
