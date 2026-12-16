//! [`Exact`] stores a decimal value as an integer count of 10⁻⁹ units. `median` and `distance`
//! operate on integer counts. `digits` rounds counts to significant decimal digits.

const ONE: i128 = 1_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Exact(i128);

impl Exact {
    pub(super) const ZERO: Exact = Exact(0);
    pub(super) const HALF: Exact = Exact(ONE / 2);

    /// `read` accepts ASCII decimal digits with an optional `.` followed by a fraction: one to
    /// eighteen whole digits, with a leading zero only as the whole part `0`, and one to nine
    /// fraction digits.
    pub(super) fn read(token: &str) -> Option<Exact> {
        let (whole, fraction) = match token.split_once('.') {
            Some((whole, fraction)) => (whole, Some(fraction)),
            None => (token, None),
        };
        let digits =
            |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        if !digits(whole) || whole.len() > 18 || (whole.len() > 1 && whole.starts_with('0')) {
            return None;
        }
        let mut count = whole.parse::<i128>().ok()?.checked_mul(ONE)?;
        if let Some(fraction) = fraction {
            if !digits(fraction) || fraction.len() > 9 {
                return None;
            }
            let short = 9u32.checked_sub(u32::try_from(fraction.len()).ok()?)?;
            let part = fraction
                .parse::<i128>()
                .ok()?
                .checked_mul(10i128.checked_pow(short)?)?;
            count = count.checked_add(part)?;
        }
        Some(Exact(count))
    }

    pub(super) fn text(self) -> String {
        let sign = if self.0 < 0 { "-" } else { "" };
        let magnitude = self.0.unsigned_abs();
        let (whole, fraction) = (
            magnitude / ONE.unsigned_abs(),
            magnitude % ONE.unsigned_abs(),
        );
        if fraction == 0 {
            return format!("{sign}{whole}");
        }
        let digits = format!("{fraction:09}");
        format!("{sign}{whole}.{}", digits.trim_end_matches('0'))
    }

    pub(super) fn plus(self, other: Exact) -> Option<Exact> {
        self.0.checked_add(other.0).map(Exact)
    }

    pub(super) fn less(self, other: Exact) -> Option<Exact> {
        self.0.checked_sub(other.0).map(Exact)
    }

    pub(super) fn times(self, factor: i128) -> Option<Exact> {
        self.0.checked_mul(factor).map(Exact)
    }

    pub(super) fn distance(self, other: Exact) -> Option<Exact> {
        self.0.checked_sub(other.0)?.checked_abs().map(Exact)
    }

    /// `median` returns `None` for empty input, and for an even count whose two middle counts
    /// have an odd sum or a sum outside the `i128` range.
    pub(super) fn median(values: &[Exact]) -> Option<Exact> {
        let mut sorted = values.to_vec();
        sorted.sort_unstable();
        let middle = sorted.len() / 2;
        if sorted.len() % 2 == 1 {
            return sorted.get(middle).copied();
        }
        let sum = sorted
            .get(middle.checked_sub(1)?)?
            .plus(*sorted.get(middle)?)?;
        (sum.0 % 2 == 0).then_some(Exact(sum.0 / 2))
    }

    /// `digits` returns the value at `count` significant decimal digits. When `up` is true,
    /// `digits` rounds away from zero if any discarded digit is nonzero. Otherwise, `digits`
    /// rounds to nearest, with ties away from zero.
    pub(super) fn digits(self, count: u32, up: bool) -> Option<Exact> {
        let magnitude = self.0.unsigned_abs();
        let length = magnitude.checked_ilog10().map_or(0, |log| log + 1);
        if length <= count {
            return Some(self);
        }
        let step = 10u128.checked_pow(length - count)?;
        let (kept, rest) = (magnitude / step, magnitude % step);
        let carry = if up {
            rest > 0
        } else {
            rest.checked_mul(2)? >= step
        };
        let rounded = kept.checked_add(u128::from(carry))?.checked_mul(step)?;
        let rounded = i128::try_from(rounded).ok()?;
        match self.0 < 0 {
            true => rounded.checked_neg().map(Exact),
            false => Some(Exact(rounded)),
        }
    }
}
