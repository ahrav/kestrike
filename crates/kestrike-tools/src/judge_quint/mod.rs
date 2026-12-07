//! This module exports the Quint judge's readers only on Linux.

#[cfg(target_os = "linux")]
mod readers;

#[cfg(all(test, target_os = "linux"))]
mod readers_tests;

#[cfg(target_os = "linux")]
pub use readers::{Read, finite, joined, read_below, read_json, resolved, write_output};
