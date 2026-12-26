//! The levels of a bound entry's two sides under a verdict that passes only where every entry passes:
//! [`pass_tail`] gives the upper side's level for the tolerance test, and [`sided_bound`] reads each
//! side of the order bound at a level of its own.
//!
//! Invariant CONJUNCTION-LEVEL, for contrasts drawn independently block by block: where the median
//! contrast of one entry lies above its tolerance, the chance that the upper side of every entry stands
//! at or below its tolerance is at most the pass side's level, for every count of entries and every
//! dependence between their contrasts. A verdict of `PASS` needs the upper side of each entry, so it
//! needs that entry's, and the upper side of one order bound falls at or below a value under the median
//! with a chance of at most its level. The upper side therefore takes half of the familywise alpha
//! whole, the intersection-union test (Berger, *Multiparameter Hypothesis Testing and Acceptance
//! Sampling*, Technometrics 24, 1982). A verdict of `UNACCEPTABLE_REGRESSION` needs the lower side of
//! one entry alone, so the lower sides share the other half over every entry: the per-tail level of
//! [`level`] over the strata and over a field's levels.
//!
//! The pass side's level is the tolerance test's alone. The verdict's improvement test reads the rows
//! of one target, which a campaign names beside its blocks and outside its id, so the target can be
//! named once the blocks are read. Of eleven independent entries of median 0 at six blocks, one or more
//! hold an upper side below 0 at the pass level with a chance of `1 - (63/64)^11`, about 0.16. That
//! test takes the upper side of [`order_bound`] at the per-tail level, whose chances sum over the
//! entries to at most half of alpha. With it, a wrong pass and a wrong regression each keep to half of
//! the familywise alpha, and a verdict wrong either way to the whole.
//!
//! The report and the verdict read both sides of every entry, and the pilot floor sizes the upper side,
//! at the per-tail level of [`level`], which the statistics record's `bounds` rule states.
//!
//! [`level`]: super::level::level

use super::level::familywise_alpha;
use super::numbers::order_bound;
use crate::hit_gate::Refusal;
use crate::json::Value;
use crate::python::repr_float;
use crate::text::{Text, text};

/// The level at which the tolerance test reads the upper side of every entry: half of the statistics
/// record's `familywise_alpha.value`, the same for every family, count of strata and count of a
/// field's levels.
///
/// # Errors
///
/// Each fault of the alpha's reading in [`level`](super::level::level), and a fault where the half is
/// not above 0.0 and below 0.5.
pub fn pass_tail(statistics: &Value) -> Result<f64, Refusal> {
    let half = familywise_alpha(statistics)? / 2.0;
    if half > 0.0 && half < 0.5 {
        Ok(half)
    } else {
        Err(Refusal::fault(text!(
            "the pass side's level ",
            repr_float(half),
            ", half of the statistics familywise_alpha value, is not above 0 and below 0.5"
        )))
    }
}

/// The order bound of `intervals` with its lower side at the level `regress` and its upper side at the
/// level `pass`: the lower side of [`order_bound`] at `regress` and the upper side of [`order_bound`]
/// at `pass`, for the tolerance test of an entry. The upper side is at or below the upper side of the
/// order bound at `regress`. For intervals whose low end is at or below their high end, the lower side
/// is at or below the upper, so an entry whose lower side is above its tolerance holds its upper side
/// above it too.
///
/// # Errors
///
/// A fault where `regress` is above `pass`, where `pass` is 0.5 or more or where either is a NaN, and
/// each fault of [`order_bound`].
pub fn sided_bound(
    intervals: &[(f64, f64)],
    regress: f64,
    pass: f64,
) -> Result<[Option<f64>; 2], Refusal> {
    if !(regress <= pass && pass < 0.5) {
        return Err(Refusal::fault(Text::from(
            "the sides' levels are no regress level at or below a pass level under 0.5",
        )));
    }
    let [low, _] = order_bound(intervals, regress)?;
    let [_, high] = order_bound(intervals, pass)?;
    Ok([low, high])
}

#[cfg(test)]
#[path = "conjunction_tests.rs"]
mod tests;
