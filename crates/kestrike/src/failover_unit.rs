//! The unit tests of the `failover` and `host` modules: the crate's module
//! tree compiled under `cfg(test)` with the test harness, keeping the tests
//! the tree hands to `failover_unit_test!` and dropping the ones it hands to
//! `library_unit_test!`, which the library's test target keeps, to
//! `net_unit_test!`, which `net_unit` keeps, and to `storage_unit_test!`,
//! which `storage_unit` keeps.
//!
//! The target compiles fixtures for a broader test set than it runs, so it
//! allows dead code, unused imports and unused macros.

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

macro_rules! failover_unit_test {
    ($($test:tt)*) => { #[::core::prelude::v1::test] $($test)* };
}
pub(crate) use failover_unit_test;

macro_rules! storage_unit_test {
    ($($test:tt)*) => {};
}
pub(crate) use storage_unit_test;

macro_rules! cell_unit_test {
    ($($test:tt)*) => {};
}
pub(crate) use cell_unit_test;

macro_rules! command_unit_test {
    ($($test:tt)*) => {};
}
pub(crate) use command_unit_test;

// A declaration under `outside_storage_unit!` is a test-only module that nothing the target `storage_unit`
// compiles names. That target's root expands the macro to nothing; this root keeps the declaration.
macro_rules! outside_storage_unit {
    ($($modules:tt)*) => { $($modules)* };
}
pub(crate) use outside_storage_unit;

// A declaration under `outside_net_unit!` is a test-only module that nothing the target `net_unit`
// compiles names. That target's root expands the macro to nothing; this root keeps the declaration.
macro_rules! outside_net_unit {
    ($($modules:tt)*) => { $($modules)* };
}
pub(crate) use outside_net_unit;
