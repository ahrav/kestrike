//! The rc11 judge credits a litmus test's herd7 result only where it matches the test's entry in the
//! declaration at [`EXPECTED`], whose test files stand in [`LITMUS`] as `<name>.litmus`.
//!
//! [`relation`] checks the declaration's bases and variants before [`judgment`] reads any herd7
//! output, and [`report`] turns a judgment into a report and a receipt.

pub mod command;
pub mod identity;
pub mod judgment;
pub mod reader;
pub mod reads;
pub mod relation;
pub mod report;

pub const EXPECTED: &str = "verification/rc11/expected.json";

pub const LITMUS: &str = "verification/rc11/litmus";

#[cfg(test)]
mod test_support;
