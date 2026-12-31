//! Outside `cfg(clippy)`, `storage_unit` compiles the `storage_unit_test!`
//! tests from `mod.rs`.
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
    ($($test:tt)*) => { #[::core::prelude::v1::test] $($test)* };
}

#[cfg(clippy)]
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
    ($($module:tt)*) => { $($module)* };
}
pub(crate) use beyond_failover;

macro_rules! beyond_storage {
    ($($module:tt)*) => {};
}
pub(crate) use beyond_storage;

macro_rules! beyond_worker {
    ($($module:tt)*) => { $($module)* };
}
pub(crate) use beyond_worker;
