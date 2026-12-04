//! These `hardware_run` cases start this test executable as [`roles::role`], which calls `run` over a
//! scratch host and a registry answer the case gives, with `cargo` and `rustc` as stand-ins of
//! [`roles::standin`] and the host's `git` over a scratch checkout. [`recorded`] holds the role to
//! the rows of `run_recorded.json`, [`selftest`] to the rows of the lane's self-test, and [`signals`]
//! checks the role's signals and descriptors.
#![cfg(target_os = "linux")]

mod fixture;
mod recorded;
mod roles;
mod selftest;
mod signals;
