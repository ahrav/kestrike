//! A share reports the geometric mean of paired ratios, with one-sided 95 percent Student's t bounds computed
//! on the log scale.

/// The 0.95 quantile of Student's t for 1 to 40 degrees of freedom.
const T95: [f64; 40] = [
    6.314, 2.920, 2.353, 2.132, 2.015, 1.943, 1.895, 1.860, 1.833, 1.812, 1.796, 1.782, 1.771,
    1.761, 1.753, 1.746, 1.740, 1.734, 1.729, 1.725, 1.721, 1.717, 1.714, 1.711, 1.708, 1.706,
    1.703, 1.701, 1.699, 1.697, 1.696, 1.694, 1.692, 1.691, 1.690, 1.688, 1.687, 1.686, 1.685,
    1.684,
];

pub(crate) const RAW_APART: f64 = 1.05;

fn positive(figure: f64) -> bool {
    figure.is_finite() && figure > 0.0
}

pub(crate) fn log_ratio(figure: f64, beside: f64) -> Option<f64> {
    (positive(figure) && positive(beside)).then(|| (figure / beside).ln())
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pair {
    pub(crate) owners: f64,
    pub(crate) raw_before: f64,
    pub(crate) raw_behind: f64,
}

impl Pair {
    /// Returns the logarithm of `owners` over the geometric mean of the two raw figures.
    ///
    /// # Errors
    ///
    /// The pair is void when a figure is zero, negative or not finite, and when the larger raw figure is
    /// above [`RAW_APART`] times the smaller.
    pub(crate) fn log_ratio(self) -> Result<f64, String> {
        let Self {
            owners,
            raw_before,
            raw_behind,
        } = self;
        let (Some(before), Some(behind)) =
            (log_ratio(owners, raw_before), log_ratio(owners, raw_behind))
        else {
            return Err("void: a figure of the pair is no positive number".to_owned());
        };
        let apart = raw_before.max(raw_behind) / raw_before.min(raw_behind);
        if apart > RAW_APART {
            return Err(format!(
                "void: the raw runs part by {:.1} percent",
                (apart - 1.0) * 100.0
            ));
        }
        Ok((before + behind) / 2.0)
    }
}

/// `mean`, `lower` and `upper` are ratios: the exponentials of the mean log ratio and of its two bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Share {
    pub(crate) pairs: usize,
    pub(crate) mean: f64,
    pub(crate) lower: f64,
    pub(crate) upper: f64,
}

impl Share {
    /// Returns `None` for fewer than two log ratios. Above 40 degrees of freedom the bounds use the
    /// quantile of 40, which is the larger.
    pub(crate) fn of(log_ratios: &[f64]) -> Option<Self> {
        let pairs = log_ratios.len();
        let freedom = pairs.checked_sub(1).filter(|&freedom| freedom > 0)?;
        let count = pairs as f64;
        let mean = log_ratios.iter().sum::<f64>() / count;
        let squares = log_ratios.iter().map(|ratio| (ratio - mean).powi(2));
        let deviation = (squares.sum::<f64>() / freedom as f64).sqrt();
        let half = T95[freedom.min(T95.len()) - 1] * deviation / count.sqrt();
        Some(Self {
            pairs,
            mean: mean.exp(),
            lower: (mean - half).exp(),
            upper: (mean + half).exp(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bound {
    /// A rate of the owners over raw's: `lower >= 0.95`.
    RateOfRaw,
    /// A p99 of the owners over raw's: `upper <= 1.10`.
    TailOfRaw,
    /// A rate of several owners over one owner's at the same load: `lower >= 0.99`.
    RateOfOne,
    /// A p99 of several owners over one owner's at the same load: `upper <= 1.03`.
    TailOfOne,
    /// A rate of several owners over one owner's: `lower > 1`.
    AboveOne,
}

impl Bound {
    pub(crate) fn holds(self, share: Share) -> bool {
        match self {
            Self::RateOfRaw => share.lower >= 0.95,
            Self::TailOfRaw => share.upper <= 1.10,
            Self::RateOfOne => share.lower >= 0.99,
            Self::TailOfOne => share.upper <= 1.03,
            Self::AboveOne => share.lower > 1.0,
        }
    }
}
