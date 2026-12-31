//! The `failover` module's unit tests: the crate's module tree compiled
//! under `cfg(test)` with the test harness, keeping the tests the tree hands
//! to `failover_unit_test!` and dropping the ones it hands to
//! `library_unit_test!`, which the library's test target keeps, and to
//! `net_unit_test!`, which `net_unit` keeps.
//!
//! The dropped tests' fixtures compile here without the tests that use
//! them, so the target allows the dead code and the unused imports and
//! macros they leave. Under `cfg(clippy)` the library's target keeps every
//! test and this one keeps none, so Clippy lints each fixture once, beside
//! its users.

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

// A test-only module that no test of one root reaches stands in the tree inside
// that root's `beyond_*!` macro: `beyond_failover!` holds what `failover_unit`
// never reaches. The root a macro names drops the module unread, so it neither
// parses nor checks the module's file, and every other root compiles it. Under
// `cfg(clippy)` the library's target keeps every test, so it keeps every module.

macro_rules! beyond_library {
    ($($module:tt)*) => { $($module)* };
}
pub(crate) use beyond_library;

macro_rules! beyond_net {
    ($($module:tt)*) => { $($module)* };
}
pub(crate) use beyond_net;

macro_rules! beyond_failover {
    ($($module:tt)*) => {};
}
pub(crate) use beyond_failover;

macro_rules! beyond_storage {
    ($($module:tt)*) => { $($module)* };
}
pub(crate) use beyond_storage;

macro_rules! beyond_worker {
    ($($module:tt)*) => { $($module)* };
}
pub(crate) use beyond_worker;
