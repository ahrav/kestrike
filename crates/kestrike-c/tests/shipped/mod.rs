//! The library that ships, built once for a test process and read where
//! its build left it.
//!
//! The crate's shipped library is the one the release command for the crate
//! alone builds, `cargo build --locked --release -p kestrike-c`. A build that
//! selects the workspace's test targets unifies the features of its members'
//! development dependencies too, a test feature of `kept-threads` that
//! defines `pthread_create` and `pthread_detach` among them, and so gives
//! another artifact: no test reads that one. Every test target of the crate
//! takes the library from [`library`], and so reads one file of one build.
//! The test targets share helpers for building and running programs against
//! the shipped library.
//!
//! The build's directory is shared by the runs of one checkout, so the
//! file a build leaves there can be replaced by the next run's build.
//! [`held`] therefore takes one lock on a file of that directory,
//! exclusively through the build and shared from there until the test
//! process ends, and the process reads the file at the path that the
//! build's own artifact message names ([`built`]): no copy stands in for
//! it. A run that needs to build waits until each process that reads has
//! ended.
//!
//! The lock orders the runs that take the library through this module. It
//! proves nothing about a build's inputs: Cargo finds a build fresh by its
//! own record of them, so where a run changes an input that the record
//! does not hold, the file is of the earlier build. And it proves nothing
//! about a writer that takes no lock, as a Cargo started in the shared
//! directory by hand.

mod cargo;
mod commands;
mod elf;
mod json;
mod library;
mod message;
mod probes;

pub use cargo::*;
pub use commands::*;
pub use elf::*;
pub use library::*;
pub use message::*;
pub use probes::*;
