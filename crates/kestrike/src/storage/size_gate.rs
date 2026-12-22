//! The size gate of fill admission: a candidate of `u` charged units is admitted with the odds `k^u`, for a keep factor `k` below one that the gate's caller sets, so each further unit of an object multiplies its odds by `k`.
//!
//! The gate's caller owns it: a fill path builds one from its keep factor and asks it beside [`Storage::decide_admission`](super::Storage::decide_admission), which admits every eligible candidate, with a draw of its own for each fill. A refusal on a volume with room costs its requester a miss and saves no resident, so the fill path asks the gate only where an eviction would pay for the fill.
//!
//! A volume without room evicts a unit for every unit it admits, and a resident object earns its key's hits whatever its size, so at equal demand a unit a large object holds earns fewer hits than a unit a small one holds. Admitting an object of `s` bytes with probability `e^(-s/c)` keeps most small objects, refuses most objects far above `c`, and still admits a large object that is demanded often, since each of its fills draws again (Berger, Sitaraman and Harchol-Balter, *AdaptSize: Orchestrating the Hot Object Memory Cache in a Content Delivery Network*, NSDI 2017). With `c` counted in units, `e^(-u/c)` is `k^u` for `k = e^(-1/c)`.
//!
//! Invariants owned by this module:
//!
//! - The keep factor and the odds are fractions of `2^64`: the value `v` stands for `v / 2^64`, so every odds is below one. A candidate of no unit is admitted on every draw, and a candidate of `u` units, `u` at least one, on the draws below [`SizeGate::odds`]`(u)`.
//! - `odds(1)` is the keep factor, and `odds(u + 1)` is `odds(u)` times the keep factor, rounded down. So the odds never rise with the units, `odds(u)` is at most `k^u`, and it lies less than `u / 2^64` below it.
//! - The gate holds no state and draws nothing: its answer is a function of the keep factor, the units and the draw its caller hands it. The answer is advice to the fill path, and the reservation behind an admitted fill applies its own checks.

/// The size gate of one keep factor; the module documentation states its rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeGate {
    /// The odds one unit keeps, as a fraction of `2^64`.
    keep: u64,
}

impl SizeGate {
    /// A gate whose odds fall by the factor `keep / 2^64` with each unit. For the law `e^(-u/c)` over `c` units, `keep` is `2^64 * e^(-1/c)` rounded down; a `keep` of zero refuses every candidate of a unit or more.
    pub const fn new(keep: u64) -> Self {
        Self { keep }
    }

    /// The odds, as a fraction of `2^64`, that a candidate of `units` charged units is admitted, for `units` of one or more: the keep factor multiplied by itself `units - 1` times, each product rounded down. For no unit it returns `u64::MAX`, the greatest fraction, and [`admits`](Self::admits) admits every draw.
    ///
    /// The products stop at the first that is zero, so a call makes at most `units - 1` of them and no more than bring the odds to zero.
    pub const fn odds(&self, units: u64) -> u64 {
        if units == 0 {
            return u64::MAX;
        }
        let mut odds = self.keep;
        let mut unit = 1;
        while unit < units && odds != 0 {
            odds = ((odds as u128 * self.keep as u128) >> 64) as u64;
            unit += 1;
        }
        odds
    }

    /// Whether the gate admits a candidate of `units` charged units on `draw`, a value its caller draws uniformly over `u64` for this fill alone: every draw for no unit, and otherwise the draws below [`odds`](Self::odds)`(units)`.
    #[inline]
    pub const fn admits(&self, units: u64, draw: u64) -> bool {
        units == 0 || draw < self.odds(units)
    }
}

#[cfg(test)]
mod tests {
    use super::super::seeded::SplitMix64;
    use super::*;

    /// `2^64 * e^(-1/16)` rounded down: the keep factor of the law `e^(-u/16)`, sixteen units being 64 KiB.
    const SIXTEEN_UNITS: u64 = 0xF07D_5FDE_3815_1E72;

    /// Under a keep factor of one half each unit halves the odds: `2^(64 - u)` of `2^64` for `u` units, one at 64 units and zero past them. A gate that multiplied once too often, or once too seldom, is off by a factor of two at every count.
    #[test]
    fn a_keep_factor_of_one_half_halves_the_odds_with_each_unit() {
        let gate = SizeGate::new(1 << 63);
        for units in 1..=64u64 {
            assert_eq!(gate.odds(units), 1 << (64 - units), "{units}");
        }
        for units in [65, 66, 1 << 20, u64::MAX] {
            assert_eq!(gate.odds(units), 0, "{units}");
        }
    }

    /// The odds follow `e^(-u/16)` from below, within twice the unit count: each expected value is `2^64 * e^(-u/16)` rounded down, from 80-digit decimal arithmetic. The keep factor's own rounding and each product's cost less than one each, a unit. A gate that squared, or that added, is far outside the bound at three units.
    #[test]
    fn the_odds_follow_the_exponential_law_from_below() {
        let gate = SizeGate::new(SIXTEEN_UNITS);
        let law: [(u64, u64); 6] = [
            (1, 0xF07D_5FDE_3815_1E72),
            (3, 0xD43B_4096_043B_DE02),
            (5, 0xBB4B_296F_917B_F09A),
            (16, 0x5E2D_58D8_B3BC_DF1A),
            (60, 0x0605_424D_53C3_4A57),
            (64, 0x04B0_556E_084F_3D1D),
        ];
        for (units, exact) in law {
            let odds = gate.odds(units);
            assert!(odds <= exact, "{units}: {odds:#x} above {exact:#x}");
            assert!(
                exact - odds <= 2 * units,
                "{units}: {odds:#x} below {exact:#x}"
            );
        }
    }

    /// A further unit never raises the odds, at any keep factor, the two ends of the range and one beside each among them; a product that kept the low half of its 128 bits would raise them.
    #[test]
    fn a_further_unit_never_raises_the_odds() {
        let mut keeps = SplitMix64::new(0x51CE);
        let drawn: [u64; 64] = std::array::from_fn(|_| keeps.next_u64());
        for keep in drawn.into_iter().chain([0, 1, u64::MAX - 1, u64::MAX]) {
            let gate = SizeGate::new(keep);
            let mut last = gate.odds(0);
            for units in 1..=200 {
                let odds = gate.odds(units);
                assert!(odds <= last, "keep {keep:#x}, {units} units");
                last = odds;
            }
        }
    }

    /// A draw is admitted below the odds and refused at them, a candidate of no unit on every draw, and a candidate whose odds are zero on none.
    #[test]
    fn a_draw_is_admitted_below_the_odds_alone() {
        let gate = SizeGate::new(1 << 63);
        // Three units at one half a unit: odds of `2^61`.
        assert!(gate.admits(3, (1 << 61) - 1));
        assert!(!gate.admits(3, 1 << 61));
        assert!(gate.admits(0, u64::MAX));
        assert!(!gate.admits(65, 0));
        assert!(!SizeGate::new(0).admits(1, 0));
    }

    /// Over 65,536 seeded draws the admitted share follows the law: `e^(-1)` of them at 16 units and `e^(-3.75)` at 60 units, each count within seven standard deviations of its binomial mean, 24,109 and 123 at 16 units and 1,541 and 39 at 60. A gate that compared the draw the other way round admits the complement.
    #[test]
    fn the_admitted_share_of_a_seeded_stream_follows_the_law() {
        let gate = SizeGate::new(SIXTEEN_UNITS);
        for (units, mean, deviation) in [(16, 24_109i64, 123i64), (60, 1_541, 39)] {
            let mut draws = SplitMix64::new(units);
            let admitted = (0..1 << 16)
                .filter(|_| gate.admits(units, draws.next_u64()))
                .count() as i64;
            assert!(
                (admitted - mean).abs() <= 7 * deviation,
                "{units} units: {admitted} admitted"
            );
        }
    }
}
