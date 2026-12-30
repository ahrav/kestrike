//! The space occupied by one full member of a block volume. Sizing reads no device and grants no right to use one.

mod layout;
#[cfg(test)]
mod layout_tests;

pub use layout::{LayoutError, MemberLayout, Part, Step};
