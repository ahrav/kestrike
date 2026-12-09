//! The tag comparison scan records each declared site's extent from a linked executable, follows
//! each byte of the two 16-byte inputs through every forward path of the extent, and judges each
//! site against its expectation. [`run`] serves the scan's commands. Numeric operands and derived
//! byte offsets occupy signed 128-bit integers; overflow refuses the site.

mod a64;
mod abi;
mod command;
mod dependency;
mod end;
mod immediate;
mod machine;
mod operands;
mod record;
mod register;
mod run;
mod walk;
mod x86;

#[cfg(test)]
mod blob_tests;
#[cfg(test)]
mod command_tests;
#[cfg(test)]
mod dependency_tests;
#[cfg(test)]
mod readers_tests;
#[cfg(test)]
mod recorded_support;
#[cfg(test)]
mod walk_tests;
#[cfg(test)]
mod witness_support;

pub use abi::*;
pub use command::run;
pub use dependency::{Dependency, FULL, INPUTS, Mask, NONE, TAG_LEN, describe, masked, union};
pub use end::{Class, End};
pub use immediate::{immediate, signed};
pub use operands::{Location, locate, memory, split_operands};
pub use register::{element, lane, register};
