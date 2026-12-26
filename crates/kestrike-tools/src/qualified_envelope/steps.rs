//! A step's deadline uses its own measured seconds and its deadline kind's factor.

use super::deadline::{factor, least};
use super::{Basis, Domain, FIGURE_BOUND, Kinds, Refusal, positive};
use crate::json::{Integer, Value};
use crate::python::{less, repr};
use crate::text::{Text, text};

/// A (lane, step) selects its measured figure and a key in the deadline factor table.
pub(super) const STEPS: &[(Domain, &str, &str, &str)] = &[
    (
        Domain::Asan,
        "build-failover",
        "build_failover_seconds",
        "build",
    ),
    (
        Domain::Asan,
        "build-storage",
        "build_storage_seconds",
        "build",
    ),
    (Domain::Asan, "build-cell", "build_cell_seconds", "build"),
];

/// Step checks report the first failure in order: unknown step, absent figure, value other
/// than a positive number, then value at or above `FIGURE_BOUND`.
pub(super) fn step_minutes(basis: Basis<'_>, step: &Text) -> Result<Integer, Refusal> {
    let domain = basis.domain();
    let Some(&(_, _, figure, kind)) = STEPS
        .iter()
        .find(|(lane, name, _, _)| *lane == domain && step.to_str() == Some(*name))
    else {
        return Err(Refusal::Sentence(text!(
            "the ",
            domain.name(),
            " lane reads no deadline of a step ",
            step.repr(),
            " from its measurement"
        )));
    };
    let Some(seconds) = basis.get(figure) else {
        return Err(Refusal::Sentence(text!(
            "the measurement lacks ",
            figure,
            ": the ",
            step,
            " step is unmeasured and has no deadline"
        )));
    };
    let reason = if !positive(seconds, Kinds::Numbers) {
        Some("a positive number is required".to_owned())
    } else if less(seconds, &Value::Integer(Integer::from(FIGURE_BOUND))) != Some(true) {
        Some(format!("a figure below {FIGURE_BOUND} is required"))
    } else {
        None
    };
    if let Some(reason) = reason {
        return Err(Refusal::Sentence(text!(
            "the measurement records ",
            figure,
            " as ",
            repr(seconds),
            "; ",
            reason
        )));
    }
    Ok(least(seconds, factor(kind), &Integer::from(0_u64))
        .expect("bounded seconds and zero added time yield finite minutes"))
}
