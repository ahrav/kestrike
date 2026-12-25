//! The `failover` module's unit tests: the crate's module tree compiled
//! under `cfg(test)` with the test harness, keeping the tests the tree hands
//! to `failover_unit_test!` and dropping the ones it hands to
//! `library_unit_test!`, which the library's test target keeps, and to
//! `net_unit_test!`, which `net_unit` keeps.
//!
//! The dropped tests' fixtures compile here without the tests that use
//! them, so the target allows the dead code and the unused imports and
//! macros they leave. Under `cfg(clippy)` this target compiles nothing: the
//! library's target keeps every test there, so Clippy lints each fixture
//! beside its users in that target, and a pass over the same tree here
//! would report nothing that one does not. The root macros keep their
//! `cfg(clippy)` forms, which state which root keeps each test under Clippy.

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

// The attribute and the root macros stand behind the module tree, as in the
// library's root, so the tree's guard is the first item here too.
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

#[cfg(not(clippy))]
macro_rules! failover_unit_test {
    ($($test:tt)*) => { #[::core::prelude::v1::test] $($test)* };
}

#[cfg(clippy)]
macro_rules! failover_unit_test {
    ($($test:tt)*) => {};
}
pub(crate) use failover_unit_test;

macro_rules! storage_unit_test {
    ($($test:tt)*) => {};
}
pub(crate) use storage_unit_test;
