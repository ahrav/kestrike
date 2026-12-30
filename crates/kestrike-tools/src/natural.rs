//! `Natural`, an unsigned integer of any size held as 64-bit limbs, least significant first.

use std::cmp::Ordering;

use crate::hit_gate::Refusal;
use crate::text::Text;

const RESERVATION: &str = "the integer's limbs exceed the memory the allocator grants";

/// Zero is the empty limb vector and every other value ends in a nonzero limb, so each number has one
/// representation and the derived equality compares numbers.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Natural {
    limbs: Vec<u64>,
}

fn reservation_fault() -> Refusal {
    Refusal::fault(Text::from(RESERVATION))
}

/// `reserved` is an empty list with room for `count` limbs, or [`Refusal::unfit`], which holds no
/// sentence, where the reservation fails.
fn reserved(count: usize) -> Result<Vec<u64>, Refusal> {
    let mut limbs = Vec::new();
    limbs
        .try_reserve_exact(count)
        .map_err(|_| Refusal::unfit())?;
    Ok(limbs)
}

/// `grown` is `count + more`, or the fault of a count of limbs past a `usize`: arithmetic, which
/// asks nothing of the allocator and keeps its sentence.
fn grown(count: usize, more: usize) -> Result<usize, Refusal> {
    count.checked_add(more).ok_or_else(reservation_fault)
}

fn normal(mut limbs: Vec<u64>) -> Natural {
    while limbs.last() == Some(&0) {
        limbs.pop();
    }
    Natural { limbs }
}

impl Natural {
    pub(crate) fn zero() -> Self {
        Self { limbs: Vec::new() }
    }

    pub(crate) fn from_u64(value: u64) -> Result<Self, Refusal> {
        let mut limbs = reserved(1)?;
        limbs.push(value);
        Ok(normal(limbs))
    }

    pub(crate) fn sum(&self, other: &Self) -> Result<Self, Refusal> {
        let (long, short) = if self.limbs.len() >= other.limbs.len() {
            (&self.limbs, &other.limbs)
        } else {
            (&other.limbs, &self.limbs)
        };
        let mut limbs = reserved(grown(long.len(), 1)?)?;
        let mut carry = false;
        for (at, &limb) in long.iter().enumerate() {
            let (partial, first) = limb.overflowing_add(short.get(at).copied().unwrap_or(0));
            let (total, second) = partial.overflowing_add(u64::from(carry));
            limbs.push(total);
            carry = first || second;
        }
        limbs.push(u64::from(carry));
        Ok(normal(limbs))
    }

    /// `self - other`; a fault where `other` is above `self`.
    pub(crate) fn difference(&self, other: &Self) -> Result<Self, Refusal> {
        if *other > *self {
            return Err(Refusal::fault(Text::from(
                "the integer's difference falls below zero",
            )));
        }
        let mut limbs = reserved(self.limbs.len())?;
        let mut borrow = false;
        for (at, &limb) in self.limbs.iter().enumerate() {
            let (partial, first) = limb.overflowing_sub(other.limbs.get(at).copied().unwrap_or(0));
            let (total, second) = partial.overflowing_sub(u64::from(borrow));
            limbs.push(total);
            borrow = first || second;
        }
        Ok(normal(limbs))
    }

    pub(crate) fn product(&self, factor: u64) -> Result<Self, Refusal> {
        let mut limbs = reserved(grown(self.limbs.len(), 1)?)?;
        let mut carry = 0u64;
        for &limb in &self.limbs {
            // (2⁶⁴ − 1)² + (2⁶⁴ − 1) = 2¹²⁸ − 2⁶⁴, so the sum fits a u128.
            let wide = u128::from(limb) * u128::from(factor) + u128::from(carry);
            limbs.push(wide as u64);
            carry = (wide >> 64) as u64;
        }
        limbs.push(carry);
        Ok(normal(limbs))
    }

    /// The floor quotient `self / divisor`; a fault where `divisor` is 0.
    pub(crate) fn quotient(&self, divisor: u64) -> Result<Self, Refusal> {
        if divisor == 0 {
            return Err(Refusal::fault(Text::from(
                "the integer's quotient is by zero",
            )));
        }
        let mut limbs = reserved(self.limbs.len())?;
        limbs.resize(self.limbs.len(), 0);
        let mut remainder = 0u128;
        for (at, &limb) in self.limbs.iter().enumerate().rev() {
            // The remainder is below `divisor`, so `dividend / divisor` is below 2⁶⁴.
            let dividend = (remainder << 64) | u128::from(limb);
            limbs[at] = (dividend / u128::from(divisor)) as u64;
            remainder = dividend % u128::from(divisor);
        }
        Ok(normal(limbs))
    }

    /// The product `self * 2^bits`.
    pub(crate) fn shifted(&self, bits: u64) -> Result<Self, Refusal> {
        if self.limbs.is_empty() {
            return Ok(Self::zero());
        }
        let whole = usize::try_from(bits / 64).map_err(|_| reservation_fault())?;
        let part = (bits % 64) as u32;
        let mut limbs = reserved(grown(grown(whole, self.limbs.len())?, 1)?)?;
        limbs.resize(whole, 0);
        let mut carry = 0u64;
        for &limb in &self.limbs {
            limbs.push((limb << part) | carry);
            carry = if part == 0 { 0 } else { limb >> (64 - part) };
        }
        limbs.push(carry);
        Ok(normal(limbs))
    }

    pub(crate) fn times(&self, other: &Self) -> Result<Self, Refusal> {
        let length = grown(self.limbs.len(), other.limbs.len())?;
        let mut limbs = reserved(length)?;
        limbs.resize(length, 0);
        for (at, &a) in self.limbs.iter().enumerate() {
            let mut carry = 0u64;
            for (by, &b) in other.limbs.iter().enumerate() {
                // (2⁶⁴ − 1)² + 2 (2⁶⁴ − 1) = 2¹²⁸ − 1, so the sum fits a u128.
                let wide =
                    u128::from(a) * u128::from(b) + u128::from(limbs[at + by]) + u128::from(carry);
                limbs[at + by] = wide as u64;
                carry = (wide >> 64) as u64;
            }
            limbs[at + other.limbs.len()] = carry;
        }
        Ok(normal(limbs))
    }

    /// The 128 bits of `self` from bit `from` up, and whether a bit below `from` is set.
    fn window(&self, from: u64) -> (u128, bool) {
        let (index, offset) = ((from / 64) as usize, (from % 64) as u32);
        let limb = |at: usize| u128::from(self.limbs.get(at).copied().unwrap_or(0));
        let mut bits = (limb(index) | limb(index + 1) << 64) >> offset;
        if offset != 0 {
            bits |= limb(index + 2) << (128 - offset);
        }
        let below = self.limbs[..index].iter().any(|&limb| limb != 0)
            || self.limbs[index] & ((1u64 << offset) - 1) != 0;
        (bits, below)
    }

    /// The double nearest `self / divisor * 2^exponent`, ties to even; a fault where `divisor` is 0 or the
    /// value rounds to 2¹⁰²⁴ or above.
    pub(crate) fn nearest(&self, divisor: u64, exponent: i64) -> Result<f64, Refusal> {
        if divisor == 0 {
            return Err(Refusal::fault(Text::from(
                "the integer's quotient is by zero",
            )));
        }
        let Some(&highest) = self.limbs.last() else {
            return Ok(0.0);
        };
        let length = self.limbs.len() as u64 * 64 - u64::from(highest.leading_zeros());
        // `head` holds the top 128 bits of `self`, so `self` is `(head + rest) * 2^scale` with
        // `0 <= rest < 1`, and `rest` is 0 unless `inexact`.
        let (head, mut inexact, scale) = if length > 128 {
            let (head, below) = self.window(length - 128);
            (head, below, i128::from(length - 128))
        } else {
            let head = self.window(0).0 << (128 - length);
            (head, false, -i128::from(128 - length))
        };
        let quotient = head / u128::from(divisor);
        inexact |= head % u128::from(divisor) != 0;
        let scale = scale + i128::from(exponent);
        // `head >= 2¹²⁷` and `divisor < 2⁶⁴`, so `quotient` holds 64 bits or more and `dropped` is at
        // least 11.
        let leading = 127 - i128::from(quotient.leading_zeros()) + scale;
        let mut least = (leading - 52).max(-1074);
        let dropped = least - scale;
        let (mut mantissa, up) = if dropped > 128 {
            // `quotient < 2¹²⁸ <= 2^(dropped - 1)` is below half the least unit, so the value rounds to 0.
            (0, false)
        } else {
            let guard = dropped - 1;
            let mantissa = if dropped == 128 {
                0
            } else {
                (quotient >> dropped) as u64
            };
            let half = quotient >> guard & 1 == 1;
            let sticky = inexact || quotient & ((1 << guard) - 1) != 0;
            (mantissa, half && (sticky || mantissa & 1 == 1))
        };
        mantissa += u64::from(up);
        if mantissa == 1 << 53 {
            mantissa = 1 << 52;
            least += 1;
        }
        if mantissa < 1 << 52 {
            return Ok(f64::from_bits(mantissa));
        }
        let biased = least + 1075;
        if biased >= 2047 {
            return Err(Refusal::fault(Text::from(
                "the integer's quotient is past the largest double",
            )));
        }
        Ok(f64::from_bits(
            (biased as u64) << 52 | (mantissa - (1 << 52)),
        ))
    }
}

impl Ord for Natural {
    /// Under the normal form a value of more limbs is the larger, and values of equal length compare from
    /// the most significant limb.
    fn cmp(&self, other: &Self) -> Ordering {
        self.limbs
            .len()
            .cmp(&other.limbs.len())
            .then_with(|| self.limbs.iter().rev().cmp(other.limbs.iter().rev()))
    }
}

impl PartialOrd for Natural {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
#[path = "natural_tests.rs"]
mod tests;
