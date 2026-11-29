//! `floor_kind` classifies a quantile by its expected number of exceedances.

use super::vocabulary::{EDGE_FLOOR, QUANTILE_FLOOR};

/// `floor_kind` compares the expected exceedances `requests * (denominator - numerator) / denominator`
/// with the floors of [`QUANTILE_FLOOR`] and [`EDGE_FLOOR`] and returns the word of the first floor they
/// reach, or `beyond the sample` below both. `floor_kind` also returns `beyond the sample` when
/// `numerator >= denominator`, including when `denominator == 0`.
pub fn floor_kind(requests: u64, quantile: (u64, u64)) -> &'static str {
    let (numerator, denominator) = quantile;
    if numerator >= denominator {
        return "beyond the sample";
    }
    // Both factors are below 2⁶⁴, so the product and each floor times the denominator fit in a u128,
    // and the comparisons are exact.
    let exceedances = u128::from(requests) * u128::from(denominator - numerator);
    let at_least = |floor: u64| exceedances >= u128::from(floor) * u128::from(denominator);
    if at_least(QUANTILE_FLOOR.1) {
        QUANTILE_FLOOR.0
    } else if at_least(EDGE_FLOOR.1) {
        EDGE_FLOOR.0
    } else {
        "beyond the sample"
    }
}

#[cfg(test)]
#[path = "floors_tests.rs"]
mod tests;
