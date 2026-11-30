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

fn reserved(count: usize) -> Result<Vec<u64>, Refusal> {
    let mut limbs = Vec::new();
    limbs
        .try_reserve_exact(count)
        .map_err(|_| reservation_fault())?;
    Ok(limbs)
}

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
