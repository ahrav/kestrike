//! Operand readers for the tag comparison. Numeric operands and derived byte offsets occupy signed 128-bit integers; overflow refuses the site.

mod abi;
mod dependency;
mod end;
mod immediate;
mod operands;
mod register;

#[cfg(test)]
mod blob_tests;
#[cfg(test)]
mod dependency_tests;
#[cfg(test)]
mod readers_tests;
#[cfg(test)]
mod recorded_support;

pub use abi::*;
pub use dependency::{Dependency, FULL, INPUTS, NONE, TAG_LEN, describe, masked, union};
pub use end::{Class, End};
pub use immediate::{immediate, signed};
pub use operands::{Location, locate, memory, split_operands};
pub use register::{A64_LANE, element, lane, register};
