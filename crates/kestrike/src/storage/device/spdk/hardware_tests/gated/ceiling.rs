//! `KESTRIKE_CELL_CEILING` names the time ceiling of the capture policy that one gated tenure runs under.
//!
//! Invariants:
//!
//! - PLAN-GIVES-IT: Under the word [`PLAN`] the ceiling is the constant by which the product's plan builds an owner's
//!   capture policy. The harness defines no figure of its own for it.
//! - UNSET-AS-BEFORE: With the variable unset a tenure runs under the ceiling its arming gives it
//!   ([`super::commands::ceiling`]).
//! - NO-ARMED-CHECKPOINT: The word refuses the command whose tenure arms its hold at a checkpoint's write
//!   ([`apart`]). Such an arming sets its own tenure's ceiling, by which its hold stands inside the command's limit.
//!   A later tenure of the cycle names the same point and arms nothing, so it takes the word.

use super::super::cell::commands::Var;
use super::super::cell::inputs::Reader;
use super::hold::Armed;
use super::instant::Instant;
use super::instants::{POINT, admits};
use crate::host::plan::Plan;

pub(crate) const CEILING: &str = "CEILING";
pub(crate) const PLAN: &str = "plan";

/// `named` is the plan's ceiling in nanoseconds of the turn clock where the word of `var` names it, and `None` where
/// the variable is unset.
///
/// # Errors
///
/// The variable's name with what it admits, for every other value, an empty one included.
pub(crate) fn named(var: Var<'_>) -> Result<Option<u64>, String> {
    let word = Reader(var).set(CEILING);
    match word.map_err(|_| admits(CEILING, PLAN))?.as_deref() {
        None => Ok(None),
        Some(PLAN) => Ok(Some(Plan::CAPTURE_CEILING_NS)),
        Some(_) => Err(admits(CEILING, PLAN)),
    }
}

/// The checkpoint's point at which `armed` gives its tenure a ceiling of its own.
pub(super) fn own(armed: Armed) -> Option<Instant> {
    match armed {
        Armed::Pointed(at @ (Instant::CheckpointWrite | Instant::CheckpointLanded)) => Some(at),
        _ => None,
    }
}

/// `apart` holds the word of `var` apart from an arming that gives its tenure a ceiling of its own.
///
/// # Errors
///
/// The variable's name with the point's, for the word beside a tenure that arms its hold at a checkpoint's write; and
/// [`named`]'s.
pub(super) fn apart(var: Var<'_>, armed: Armed) -> Result<(), String> {
    match (named(var)?, own(armed)) {
        (Some(_), Some(at)) => {
            let point = Reader::name(POINT);
            let beside = format!("no word beside a hold that {point} arms at {}", at.name());
            Err(admits(CEILING, &beside))
        }
        _ => Ok(()),
    }
}
