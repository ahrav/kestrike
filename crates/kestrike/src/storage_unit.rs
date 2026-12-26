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

macro_rules! storage_unit_test {
    ($(#[$($attribute:tt)*])* $visibility:vis mod $name:ident;) => { $(#[$($attribute)*])* $visibility mod $name; };
    ($($test:tt)*) => { #[::core::prelude::v1::test] $($test)* };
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

// The simulation worker's root alone keeps a test module that names this macro.
macro_rules! worker_unit_test {
    ($($module:tt)*) => {};
}
pub(crate) use worker_unit_test;
