//! The cases of `test_run` that start a stand-in `cargo` or `rustc`: the recorded rows of [`recorded`]
//! and the recorded signals of [`signals`]. Each case makes its state through [`fixture::State`] and
//! starts this test executable in the role of [`standins`].
#![cfg(target_os = "linux")]

mod attempts;
mod command;
mod endings;
mod fixture;
mod recorded;
mod signals;
mod standins;
mod started;
mod support;
