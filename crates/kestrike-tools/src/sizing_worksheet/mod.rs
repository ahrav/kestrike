//! This module defines rules for the sizing worksheet and its inputs file.

use crate::hit_gate::Refusal;
use crate::text::{Text, text};

mod constants;
mod expression;
mod input;

pub use constants::{Constants, constant, declared};
pub use expression::{Derived, Expression, LITERALS, MAX_EXPRESSION, names};
pub use input::{COUNTS, check_input};

#[must_use = "the worksheet is refused only where the caller returns the refusal"]
pub(crate) fn malformed(message: &Text) -> Refusal {
    Refusal::refused(text!("malformed sizing worksheet: ", message))
}
