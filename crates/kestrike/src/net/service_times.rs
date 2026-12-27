//! GET service times in log-linear bins: for each GET the core completes, the microseconds from its admission to the settle of its COMPLETE, counted over the core's life.
//!
//! Invariants owned by this module:
//!
//! - BINS: a time below [`LINEAR`] microseconds has a bin of its own. From there each power of two holds [`LINEAR`] bins of equal width, so a bin is no wider than its lower bound divided by [`LINEAR`]. A time of [`CEILING`] microseconds or more counts in the last bin.
//! - QUANTILE: [`ServiceTimes::quantile`] names the nearest-rank sample's bin by the highest time below [`CEILING`] that the bin counts. Where that sample lies below [`CEILING`], the answer is at least the sample and exceeds it by at most the sample divided by [`LINEAR`]; a sample from [`CEILING`] on reads as one microsecond under it.
//! - The counts are a fixed array inside the value: recording allocates nothing and reads no clock.

/// Bits of a bin's index inside one power of two.
const SUB_BITS: u32 = 7;

/// Bins of one power of two, and the times that take a bin each.
pub const LINEAR: u64 = 1 << SUB_BITS;

/// The power of two at which the last bin starts to hold every longer time.
const TOP_BITS: u32 = 26;

/// Microseconds from which every time counts in the last bin: about 67 seconds.
pub const CEILING: u64 = 1 << TOP_BITS;

/// Bins of a [`ServiceTimes`]: one group of [`LINEAR`] for the times below [`LINEAR`] and one for each power of two from there to [`CEILING`].
pub const BINS: usize = ((TOP_BITS - SUB_BITS + 1) << SUB_BITS) as usize;

/// The count of service times in each bin.
#[derive(Clone, PartialEq, Eq)]
pub struct ServiceTimes {
    counts: [u64; BINS],
}

impl Default for ServiceTimes {
    fn default() -> Self {
        Self { counts: [0; BINS] }
    }
}

/// Each bin that holds a count, as its highest time and the count.
impl std::fmt::Debug for ServiceTimes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let held = (self.counts.iter().enumerate()).filter(|(_, count)| **count > 0);
        f.debug_map()
            .entries(held.map(|(bin, count)| (highest_of(bin), count)))
            .finish()
    }
}

impl ServiceTimes {
    /// Counts one service time of `us` microseconds.
    #[inline]
    pub fn record(&mut self, us: u64) {
        self.counts[bin_of(us)] += 1;
    }

    /// The times recorded.
    pub fn total(&self) -> u64 {
        self.counts.iter().sum()
    }

    /// The highest time below the ceiling that the bin of the sample of rank `ceil(total * numer / denom)` counts, the first sample for a rank of zero, so a sample from the ceiling on reads as one microsecond under it; `None` with no sample, a zero `denom` or `numer` above `denom`.
    pub fn quantile(&self, numer: u64, denom: u64) -> Option<u64> {
        let total = self.total();
        if total == 0 || denom == 0 || numer > denom {
            return None;
        }
        let rank = (u128::from(total) * u128::from(numer))
            .div_ceil(u128::from(denom))
            .max(1);
        let mut below = 0u128;
        (self.counts.iter().enumerate()).find_map(|(bin, &count)| {
            below += u128::from(count);
            (below >= rank).then(|| highest_of(bin))
        })
    }
}

/// The bin of a time of `us` microseconds.
#[inline]
fn bin_of(us: u64) -> usize {
    let us = us.min(CEILING - 1);
    if us < LINEAR {
        return us as usize;
    }
    // The time's top bit selects its power of two, and the `SUB_BITS` bits below that bit its bin there.
    let shift = us.ilog2() - SUB_BITS;
    ((u64::from(shift + 1) << SUB_BITS) | ((us >> shift) & (LINEAR - 1))) as usize
}

/// The highest time below [`CEILING`] that bin `bin` counts; the last bin also counts every time from [`CEILING`] on.
fn highest_of(bin: usize) -> u64 {
    let (group, at) = ((bin >> SUB_BITS) as u32, bin as u64 & (LINEAR - 1));
    match group.checked_sub(1) {
        None => at,
        Some(shift) => ((LINEAR | at) << shift) + (1 << shift) - 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Times from a linear congruential generator, spread over up to `bits` bits, so the expected quantiles come from a sort of the samples and from no bin.
    fn samples(seed: u64, count: usize, bits: u32) -> Vec<u64> {
        let mut state = seed;
        (0..count)
            .map(|_| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                // The top bits pick a width, so short and long times both occur.
                (state >> 8) & ((1 << (1 + (state >> 59) % u64::from(bits))) - 1)
            })
            .collect()
    }

    /// Each time below 128 has its own bin, 128 to 255 one bin each, 256 to 511 two times a bin, and so on by powers of two.
    /// An index that skips or repeats a bin at a power of two fails at 127, 128, 255 or 256; one that doubles a width too early or too late fails at 257 or 511.
    #[test]
    fn a_time_counts_in_the_bin_its_top_eight_bits_name() {
        let mut times = ServiceTimes::default();
        for us in [0, 127, 128, 255, 256, 257, 511, 512, 2_200] {
            times.record(us);
        }
        let mut expected = [0u64; BINS];
        // 257 shares 256's bin, 511 is the last of its power of two, and 2,200 lies in the tenth bin of 16 times from 2,048 on, 2,192 to 2,207.
        for bin in [0, 127, 128, 255, 256, 256, 383, 384, 5 * 128 + 9] {
            expected[bin] += 1;
        }
        assert_eq!(times.counts, expected);
        assert_eq!(times.total(), 9);
        assert_eq!(times.quantile(1, 1), Some(2_207));
    }

    /// A quantile is at least the nearest-rank sample of the sorted times and exceeds it by at most a 128th of it.
    /// A quantile read from a bin's lowest time falls below the sample, one that rounds the rank down names an earlier sample, and bins twice as wide exceed the bound.
    #[test]
    fn a_quantile_bounds_the_nearest_rank_sample_from_above_within_a_128th() {
        for (seed, count, bits) in [(1, 1, 20), (2, 7, 12), (3, 1_000, 25), (4, 4_096, 9)] {
            let mut sorted = samples(seed, count, bits);
            let mut times = ServiceTimes::default();
            sorted.iter().for_each(|&us| times.record(us));
            sorted.sort_unstable();
            for (numer, denom) in [(0, 1), (1, 2), (9, 10), (99, 100), (999, 1_000), (1, 1)] {
                let rank = (count * numer).div_ceil(denom).max(1);
                let sample = sorted[rank - 1];
                let read = times
                    .quantile(numer as u64, denom as u64)
                    .expect("a sample");
                assert!(
                    sample <= read && read - sample <= sample / 128,
                    "seed {seed}, {numer}/{denom}: sample {sample}, read {read}"
                );
            }
        }
    }

    /// Every time from the ceiling of 2^26 microseconds on counts in the last of 2,560 bins with the time one under the ceiling, and reads as that time; no quantile is read from no sample or past the whole.
    /// A ceiling one power of two lower leaves no bin 2,559, and one a power higher counts one time there.
    #[test]
    fn a_time_past_the_ceiling_counts_in_the_last_bin() {
        let mut times = ServiceTimes::default();
        assert_eq!(times.quantile(1, 2), None);
        for us in [67_108_863, 67_108_864, u64::MAX] {
            times.record(us);
        }
        assert_eq!(
            (times.counts.len(), times.counts.get(2_559)),
            (2_560, Some(&3))
        );
        assert_eq!(times.total(), 3);
        assert_eq!(times.quantile(1, 2), Some(67_108_863));
        assert_eq!(times.quantile(2, 1), None);
        assert_eq!(times.quantile(1, 0), None);
    }
}
