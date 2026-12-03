//! This module defines rules for the sizing worksheet and its inputs file.

use crate::hit_gate::Refusal;
use crate::text::{Text, text};

mod admit;
mod check;
#[cfg(test)]
pub(crate) mod check_support;
mod command;
mod constants;
mod evaluate;
#[cfg(test)]
pub(crate) mod evaluate_support;
mod expression;
mod input;
mod receipt;

pub use admit::{Admitted, Context, MAX_AT_INPUTS, admit};
pub use check::{LEVELS, PINNED, STORE, WORKSHEET, check, load};
pub use command::run;
pub use constants::{Constants, constant, declared};
pub use evaluate::{ENVELOPE, ESTIMATE, Judges, PROVENANCE, evaluate};
pub use expression::{Derived, Expression, LITERALS, MAX_EXPRESSION, names};
pub use input::{COUNTS, check_input};
pub use receipt::{calibration_problem, check_values, receipt_problem, receipt_shape};

#[must_use = "the worksheet is refused only where the caller returns the refusal"]
pub(crate) fn malformed(message: &Text) -> Refusal {
    Refusal::refused(text!("malformed sizing worksheet: ", message))
}

#[must_use = "the inputs file is refused only where the caller returns the refusal"]
pub(crate) fn malformed_inputs(message: &Text) -> Refusal {
    Refusal::refused(text!("malformed inputs file: ", message))
}
