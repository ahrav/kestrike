//! The measurements and verdicts of one repeat of a recovery package, computed from the lines the repeat
//! prints.
//!
//! A rule returns a value or a [`Refusal`] in the hit gate's form, whose [`Kind`] says who words its
//! sentence. Every input arrives as an argument, and every outcome leaves as the return value.

mod shapes;

pub use crate::hit_gate::{Kind, Refusal};
pub use shapes::{Injection, WITNESS};
