//! The rules that hold the failover readiness record to its pins, class rows, items, floors, launch plan, game-day catalog and runbook index.

mod constants;
#[cfg(test)]
pub(crate) mod documents_support;
mod scan;

pub use constants::{INPUT_LIMIT, README, RUNBOOKS};
pub use scan::{anchors, enclosed, heading, line_ends, lines, marks, visible};
