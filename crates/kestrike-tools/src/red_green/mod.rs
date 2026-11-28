//! A red-green run and the rules by which it judges a regression test: a red base leg, where the test fails
//! with an expected text, and a green head leg, where it passes. The run itself, `run` with its steps in
//! `legs`, builds on Linux alone, since it uses the Linux-only process and temporary-directory modules;
//! the judging modules build everywhere.

pub mod evidence;
pub mod expected;
#[cfg(target_os = "linux")]
mod legs;
pub mod options;
pub mod reasons;
pub mod record;
#[cfg(target_os = "linux")]
pub mod run;
pub mod runner;
pub mod tree;

pub use evidence::STREAMS;
