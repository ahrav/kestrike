//! Outside `cfg(clippy)`, `storage_unit` compiles the `storage_unit_test!`
//! tests from `mod.rs`.
//!
//! Fixtures shared with other test targets can leave dead code, unused
//! imports, and unused macros in `storage_unit`.
//!
//! Under `cfg(clippy)` the library's target keeps every test and
//! `storage_unit` is an empty crate: the tree without its tests is a part
//! of what the library's target lints, so a second pass over it reports no
//! further lint. A name of a test `storage_unit` drops, which only its own
//! selection of tests refuses, fails its test build. Clippy checks and emits
//! no machine code, and the library's targets, which the same run checks
//! under the same flags, hold the tree's guard there.

#![cfg(not(clippy))]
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

macro_rules! storage_unit_test {
    ($($test:tt)*) => { #[::core::prelude::v1::test] $($test)* };
}
pub(crate) use storage_unit_test;
