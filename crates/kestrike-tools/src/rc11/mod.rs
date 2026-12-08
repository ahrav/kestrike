//! The rc11 judge credits a litmus test's herd7 result only where it matches the test's entry in the
//! declaration at [`EXPECTED`], whose test files stand in [`LITMUS`] as `<name>.litmus`.
//!
//! [`relation`] checks the declaration's bases and variants before [`judgment`] reads any herd7
//! output, and [`report`] turns a judgment into a report and a receipt. A test that declares `base`
//! true is a base, declared `Never`; a test whose `drops_from` names a base is a variant, whose
//! program is the base's with one or more fence lines removed. Each fence of a base is dropped alone
//! by some variant, and each base has a `Sometimes` variant, whose result witnesses that the condition
//! is reachable in that variant.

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
mod replay_tests;
#[cfg(test)]
mod test_support;
