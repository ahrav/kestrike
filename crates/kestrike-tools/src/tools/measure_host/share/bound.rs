//! `Interval` bounds the geometric mean of paired ratios under the assumption that the log ratios
//! are independent and normally distributed.

const NORMAL_95: f64 = 1.644_853_626_951_472_2;
const SHORTFALL: f64 = 4e-6;

/// `student_95` approximates the 0.95 quantile of Student's t at `freedom` degrees of freedom by an
/// expansion about the normal quantile in powers of `1 / freedom` (Abramowitz and Stegun, *Handbook
/// of Mathematical Functions*, 26.7.5). The expansion falls short of the quantile by 3.7e-6 at nine
/// degrees and by less above them. `SHORTFALL` covers that, so a bound holds at 95 percent or more.
fn student_95(freedom: f64) -> f64 {
    let z = NORMAL_95;
    let terms = [
        (z.powi(3) + z) / 4.0,
        (5.0 * z.powi(5) + 16.0 * z.powi(3) + 3.0 * z) / 96.0,
        (3.0 * z.powi(7) + 19.0 * z.powi(5) + 17.0 * z.powi(3) - 15.0 * z) / 384.0,
        (79.0 * z.powi(9) + 776.0 * z.powi(7) + 1482.0 * z.powi(5)
            - 1920.0 * z.powi(3)
            - 945.0 * z)
            / 92_160.0,
    ];
    let expanded = terms
        .iter()
        .rev()
        .fold(0.0, |sum, term| (sum + term) / freedom);
    z + expanded + SHORTFALL
}

/// `ratio` is the geometric mean of the pairs' ratios. `low` and `high` are each a one-sided 95
/// percent bound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Interval {
    pub(super) ratio: f64,
    pub(super) low: f64,
    pub(super) high: f64,
}

/// `mean` returns the geometric mean of positive figures.
pub(super) fn mean(figures: &[f64]) -> f64 {
    let sum: f64 = figures.iter().map(|figure| figure.ln()).sum();
    (sum / figures.len() as f64).exp()
}

impl Interval {
    /// `ratios` holds ten or more positive values.
    pub(super) fn of(ratios: &[f64]) -> Interval {
        let count = ratios.len() as f64;
        let center = ratios.iter().map(|ratio| ratio.ln()).sum::<f64>() / count;
        let squares = ratios.iter().map(|ratio| (ratio.ln() - center).powi(2));
        let spread = (squares.sum::<f64>() / (count - 1.0)).sqrt();
        let reach = student_95(count - 1.0) * spread / count.sqrt();
        Interval {
            ratio: center.exp(),
            low: (center - reach).exp(),
            high: (center + reach).exp(),
        }
    }
}

#[cfg(test)]
#[path = "bound_tests.rs"]
mod tests;
