//! The measurements and verdicts of one repeat of a recovery package, computed from the lines the repeat
//! prints; [`check`] holds a manifest's `packages` object to its rules, [`gaps`] lists one package's
//! open items, and [`credit`] decides a package's credit.
//!
//! A rule returns a value or a [`Refusal`] in the hit gate's form, whose [`Kind`] says who words its
//! sentence. Every input arrives as an argument, and every outcome leaves as the return value.

#[cfg(test)]
pub(crate) mod filled;
mod measure;
mod packages;
mod shapes;
#[cfg(test)]
pub(crate) mod test_support;

pub use crate::hit_gate::{Kind, Refusal};
pub use measure::{Line, Lines, Measurements, measure, verdicts};
pub use packages::{KINDS, MAX_REPEATS, check, credit, gaps};
pub use shapes::{Injection, WITNESS};
