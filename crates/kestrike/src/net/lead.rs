//! The early-expiry lead of one GET: how far ahead of the clock the GET's lookup judges its object's deadline.
//!
//! An object every client reads ends at one instant, its deadline, and from that instant each GET of its key ends `Missing` until a put of the key is under way. A client whose GET ends `Missing` fetches the object's bytes from their source and puts them, so one expiry costs as many fetches as GETs arrive in one fetch's time. A lead moves that cost ahead of the deadline and spreads it: each GET judges the deadline as if its clock ran ahead by a lead of its own, drawn from a distribution that follows the exponential one, so a GET close to the deadline is refused with a chance that rises as the deadline nears, and the few GETs so refused fetch and put while every other GET still reads the object that stands (Vattani, Chierichetti and Lowenstein, *Optimal Probabilistic Cache Stampede Prevention*, VLDB 2015; the mean here is the product of the paper's `delta` and `beta`).
//!
//! Invariants owned by this module:
//!
//! - PURE: [`draw`] and [`ahead`] read their arguments alone: no clock, no entropy and no state, so one request draws one lead wherever and however often it is computed, and a simulation replays it.
//! - ZERO IS OFF: a zero mean gives a zero lead for every word, and a zero lead refuses nothing where it is judged.
//! - THE SURVIVAL'S KNOTS ARE THE EXPONENTIAL'S: over uniform words, a lead exceeds `k × mean × ln 2` with chance `2^-k` for each whole `k` up to 63, as an exponential variable of that mean does, and between two knots the chance falls on a straight line; the arithmetic rounds a lead down, by less than a nanosecond and two parts in `10^8` of the mean. The lead's own mean is therefore `1.5 × ln 2`, about 1.04, times `mean`, and no lead exceeds `64 × mean × ln 2`.

use crate::storage::seeded::SplitMix64;

/// `ln 2` in units of `2^-32`, rounded down, so no product with it passes the true one.
const LN2_Q32: u64 = 2_977_044_471;

/// The uniform word of the GET that the owner's request `request` started at turn time `now_us` for `key`: one SplitMix64 step of the three combined, so two GETs that differ in the turn, in the request or in the key's first eight bytes alone draw different words.
pub(super) fn draw(now_us: u64, request: u64, key: &[u8; 32]) -> u64 {
    let mut head = [0u8; 8];
    head.copy_from_slice(&key[..8]);
    SplitMix64::new(now_us ^ request.rotate_left(32) ^ u64::from_le_bytes(head)).next_u64()
}

/// The lead in nanoseconds that `word` draws under a mean of `mean_us` microseconds, saturating.
///
/// With `z` the count of `word`'s leading zero bits and `f` in `[0, 1]` the distance from `word`, shifted left by `z`, up to `2^64`, as a fraction of `2^63`, the lead is `mean × ln 2 × (z + f)`: `z` is geometric and `f` uniform over uniform words, which gives the survival function the module states. A zero word reads as the word one.
pub(super) fn ahead(mean_us: u64, word: u64) -> u64 {
    if mean_us == 0 {
        return 0;
    }
    let word = word.max(1);
    let zeros = word.leading_zeros();
    // The top bit of `aligned` is set, so its two's complement is the distance to `2^64`, in `1..=2^63`.
    let aligned = word << zeros;
    let fraction = (!aligned).wrapping_add(1) >> 31;
    let steps = (u64::from(zeros) << 32) + fraction;
    // `steps` is below `2^39` and `LN2_Q32` below `2^32`, so neither product overflows `u128`.
    let scaled = (u128::from(steps) * u128::from(LN2_Q32)) >> 32;
    let mean_ns = u128::from(mean_us) * 1_000;
    u64::try_from((mean_ns * scaled) >> 32).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::{ahead, draw};

    /// One second, in microseconds.
    const SECOND_US: u64 = 1_000_000;

    /// Words at the knots and between them draw the leads worked by hand from `mean × ln 2 × (z + f)` with `ln 2 = 0.693147180559945`: the word `2^63` has no leading zero and lies a whole half below `2^64`, so its lead is `ln 2` seconds; `3 × 2^62` lies half of that below, `2^62` has one leading zero, and the word one has 63. Each is given to the microsecond, since `ln 2` is held to 32 binary places. A lead scaled by another constant, as by `2 / 3` for a mean of exactly `mean`, fails the first row.
    #[test]
    fn a_word_draws_the_lead_its_leading_zeros_and_its_fraction_give() {
        for (word, lead_us) in [
            (1u64 << 63, 693_147),
            (3u64 << 62, 346_573),
            (1u64 << 62, 1_386_294),
            (3u64 << 61, 1_039_720),
            (1, 44_361_419),
            (0, 44_361_419),
            (u64::MAX, 0),
        ] {
            assert_eq!(ahead(SECOND_US, word) / 1_000, lead_us, "word {word:#x}");
        }
    }

    /// Over 65,536 words spaced evenly through the whole range, the leads above `k × mean × ln 2` number exactly `65,536 / 2^k` for each `k` to 16: the exponential's survival at its knots. A lead with a uniform or a truncated distribution fails at the second knot.
    #[test]
    fn the_leads_of_evenly_spaced_words_pass_each_knot_as_an_exponential_does() {
        let leads: Vec<u64> = (0..1u64 << 16)
            .map(|step| ahead(SECOND_US, (step << 48) | (1 << 47)))
            .collect();
        for knot in 0..=16u32 {
            // `k × ln 2` seconds in nanoseconds, rounded down: no lead lies within a nanosecond of a knot here.
            let bound = u64::from(knot) * 693_147_180;
            let above = leads.iter().filter(|lead| **lead > bound).count();
            assert_eq!(above, 1 << (16 - knot), "leads above knot {knot}");
        }
    }

    /// A zero mean draws no lead from any word, and a mean that would pass `u64` saturates.
    #[test]
    fn a_zero_mean_draws_nothing_and_a_vast_mean_saturates() {
        for word in [0, 1, 1 << 40, u64::MAX] {
            assert_eq!(ahead(0, word), 0);
        }
        assert_eq!(ahead(u64::MAX, 1), u64::MAX);
    }

    /// Two requests of one turn and key, two turns of one request, and two keys each draw another word, and one request draws one word twice.
    #[test]
    fn a_draw_is_its_request_s_own() {
        let (key, other) = ([7u8; 32], [8u8; 32]);
        let word = draw(1_000, 5, &key);
        assert_eq!(word, draw(1_000, 5, &key));
        assert_ne!(word, draw(1_000, 6, &key));
        assert_ne!(word, draw(1_100, 5, &key));
        assert_ne!(word, draw(1_000, 5, &other));
    }
}
