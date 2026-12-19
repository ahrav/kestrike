//! Outside `cfg(clippy)`, `cell_unit` compiles the `cell_unit_test!` tests
//! from `mod.rs`.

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
    ($($test:tt)*) => {};
}
pub(crate) use storage_unit_test;

#[cfg(not(clippy))]
macro_rules! cell_unit_test {
    ($($test:tt)*) => { #[::core::prelude::v1::test] $($test)* };
}

#[cfg(clippy)]
macro_rules! cell_unit_test {
    ($($test:tt)*) => {};
}
pub(crate) use cell_unit_test;

#[cfg(not(clippy))]
macro_rules! command_unit_test {
    ($($test:tt)*) => { #[::core::prelude::v1::test] $($test)* };
}

#[cfg(clippy)]
macro_rules! command_unit_test {
    ($($test:tt)*) => {};
}
pub(crate) use command_unit_test;
