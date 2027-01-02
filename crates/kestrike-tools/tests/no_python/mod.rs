//! The cases of the rule of the tool `no-python` and of each place that holds a tree to it.
//!
//! [`rule`] gives the rule's functions lines, paths and findings. [`entries`] builds a scratch
//! repository whose tree passes, adds one refused change at a time and reads the verdict of each
//! entry: the tool's three modes, the two hooks and the build script of the package `no-python`.
//! It also reads the checkout the test executable was built from through the same entries.

#[cfg(target_os = "linux")]
mod entries;
#[cfg(target_os = "linux")]
pub(crate) mod readers;
mod rule;
