use super::{SECOND_US, second};
use crate::measure::workload::{DURATION_MAX_S, RATE_MAX};

/// The offsets of second `at` under `seed` at `rate` requests a second.
fn drawn(seed: u64, rate: u64, at: u64) -> Vec<u64> {
    let mut offsets = Vec::new();
    second(seed, rate, at, &mut offsets);
    offsets
}

/// The gaps between neighbouring offsets of the first `seconds` seconds, a second's last offset and the next second's first among them.
fn gaps(seed: u64, rate: u64, seconds: u64) -> Vec<u64> {
    let all: Vec<u64> = (0..seconds).flat_map(|at| drawn(seed, rate, at)).collect();
    all.windows(2).map(|pair| pair[1] - pair[0]).collect()
}

/// The share of `gaps` below `below`.
fn share(gaps: &[u64], below: u64) -> f64 {
    gaps.iter().filter(|&&gap| gap < below).count() as f64 / gaps.len() as f64
}

// ONE SECOND, ONE RATE. A schedule that drew a second's count, that spread its draws over the whole section or that left them in the order of their draws fails one of the three.
#[test]
fn a_second_holds_its_rate_of_offsets_inside_itself_in_ascending_order() {
    for (seed, rate, at) in [(0, 1, 0), (1, 1_000, 0), (1, 1_200, 299), (5, 37, 4_000)] {
        let offsets = drawn(seed, rate, at);
        assert_eq!(offsets.len() as u64, rate, "second {at} at rate {rate}");
        let inside = |&offset: &u64| (at * SECOND_US..(at + 1) * SECOND_US).contains(&offset);
        assert!(offsets.iter().all(inside), "second {at} at rate {rate}");
        assert!(offsets.is_sorted(), "second {at} at rate {rate}");
    }
}

// Each expected offset is its second's begin plus `draw(seed, 5, second * rate + j) % 1_000_000` for one `j` below `rate`, with SplitMix64 and `draw` as the tape's module states them, and a second's offsets stand in ascending order: under seed 1 at 5 requests a second the draws of second 0 are 42,728, 348,423, 821,866, 695,161 and 848,882 in the order of `j`. A schedule that drew from another stream, that numbered a second's draws from 0, so that every second held the first second's instants, or that reduced a draw otherwise gives other offsets.
#[test]
fn the_offsets_are_the_sorted_draws_of_stream_five_at_the_rows_of_their_second() {
    assert_eq!(drawn(1, 5, 0), [42_728, 348_423, 695_161, 821_866, 848_882]);
    assert_eq!(
        drawn(1, 5, 2),
        [2_018_041, 2_368_072, 2_472_811, 2_602_799, 2_901_917]
    );
    assert_eq!(
        drawn(7, 3, DURATION_MAX_S - 1),
        [86_399_080_190, 86_399_397_633, 86_399_594_092]
    );
}

// SEEDED AND IN WHOLE NUMBERS, and a buffer that held another second's offsets holds the asked second's alone behind the call, in the allocation it came with: a call that built a buffer of its own fails the last comparison.
#[test]
fn equal_inputs_give_equal_offsets_and_a_used_buffer_holds_the_asked_second_alone() {
    let mut offsets = drawn(3, 1_000, 7);
    assert_eq!(offsets, drawn(3, 1_000, 7));
    assert_ne!(offsets, drawn(4, 1_000, 7), "another seed");
    let within = |offsets: &[u64], at: u64| -> Vec<u64> {
        offsets
            .iter()
            .map(|offset| offset - at * SECOND_US)
            .collect()
    };
    assert_ne!(
        within(&offsets, 7),
        within(&drawn(3, 1_000, 8), 8),
        "another second"
    );
    let held = (offsets.as_ptr(), offsets.capacity());
    second(3, 1_000, 8, &mut offsets);
    assert_eq!(offsets, drawn(3, 1_000, 8));
    assert_eq!((offsets.as_ptr(), offsets.capacity()), held);
}

// DRAWN OVER THE SECOND. The expected shares are the exponential law's, `1 - exp(-x)` for a gap below `x` mean gaps: 0.632 below one mean gap and 0.095 below a tenth of it. Over the 299,999 gaps of 300 seconds at 1,000 requests a second a share's standard deviation is below 0.001, so each bound stands more than eight of them from its share. An even spacing gives 0 and 0; a schedule that moved each request inside its own even cell gives 0.5 and 0.005.
#[test]
fn the_gaps_between_neighbours_follow_the_exponential_law() {
    for seed in 1..=5 {
        let gaps = gaps(seed, 1_000, 300);
        assert_eq!(gaps.len(), 299_999);
        let (whole, tenth) = (share(&gaps, 1_000), share(&gaps, 100));
        assert!((0.622..0.642).contains(&whole), "seed {seed}: {whole}");
        assert!((0.087..0.103).contains(&tenth), "seed {seed}: {tenth}");
    }
}

// The last second of the longest section at the greatest rate: every counter stays inside the stream and every offset inside the second, with no wrapped product. The least and the greatest offset are the least and the greatest of `86_399_000_000 + draw(1, 5, 86_399_000_000 + j) % 1_000_000` over the million `j`; a counter cut to its low 32 bits gives 86,399,000,002 and 86,399,999,998.
#[test]
fn the_last_second_at_the_greatest_rate_stays_inside_itself() {
    let at = DURATION_MAX_S - 1;
    let offsets = drawn(1, RATE_MAX, at);
    assert_eq!(offsets.len() as u64, RATE_MAX);
    assert_eq!(offsets[0], 86_399_000_001);
    assert_eq!(offsets[offsets.len() - 1], 86_399_999_996);
    assert!(offsets.is_sorted());
}
