use super::*;
use crate::hit_gate::Kind;

fn fault<T: std::fmt::Debug>(result: Result<T, Refusal>) -> Text {
    let refusal = result.expect_err("a fault");
    assert_eq!(refusal.kind(), Kind::Fault);
    refusal.sentence().clone()
}

fn exact(values: &[f64]) -> Vec<(f64, f64)> {
    values.iter().map(|&v| (v, v)).collect()
}

/// The rank at `tail` by enumeration: every set of the ranks `1..=n` is summed on its own, and the
/// count of sets below `k` is held to `tail * 2^n`, a product that is exact for the tails and counts the
/// cases pass.
fn enumerated_rank(n: u32, tail: f64) -> u64 {
    let top = u64::from(n * (n + 1) / 2);
    let mut sets = vec![0_u64; usize::try_from(top).unwrap() + 1];
    for chosen in 0..1_u32 << n {
        let sum: u32 = (0..n)
            .filter(|rank| chosen & (1 << rank) != 0)
            .map(|rank| rank + 1)
            .sum();
        sets[usize::try_from(sum).unwrap()] += 1;
    }
    let room = tail * f64::from(1_u32 << n);
    let (mut k, mut below) = (0, 0_u64);
    while k < top && (below + sets[usize::try_from(k).unwrap()]) as f64 <= room {
        below += sets[usize::try_from(k).unwrap()];
        k += 1;
    }
    k
}

/// The sets of distinct ranks with the sums 0 to 9 number 1, 1, 1, 2, 2, 3, 4, 5, 6 and 8 for every
/// count of 9 ranks or more, so at a tail of 0.025 the rank is one past the largest sum whose running
/// count stays at or below `0.025 * 2^n`: 1 of 64 at six contrasts, 3 of 128 at seven, 5 of 256 at
/// eight, 10 of 512 at nine and 25 of 1024 at ten. Five contrasts hold no rank, 1 of 32 being above the
/// tail. The ranks at 15, 20 and 25 contrasts are one past the critical values 25, 52 and 89 that the
/// tables of the signed-rank test print for a two-sided level of 0.05.
#[test]
fn the_rank_is_one_past_the_largest_sum_whose_lower_tail_stays_within_the_level() {
    let worked = [
        (5, 0),
        (6, 1),
        (7, 3),
        (8, 4),
        (9, 6),
        (10, 9),
        (15, 26),
        (20, 53),
        (25, 90),
    ];
    for (n, k) in worked {
        assert_eq!(signed_rank(n, 0.025).unwrap(), k, "{n} contrasts");
    }
}

/// A rank that drops a set, counts one twice or compares the running count one step off differs from
/// the enumeration at some count and tail here; the tails stand on both sides of one half and at 1,
/// where the rank is the count of the pairwise means.
#[test]
fn the_rank_is_the_enumerated_rank_at_each_small_count() {
    let family = 0.05 / 22.0;
    for n in 0..=12_u32 {
        for tail in [0.0, family / 4.0, family, 0.025, 0.05, 0.3, 0.5, 0.75, 1.0] {
            assert_eq!(
                signed_rank(u64::from(n), tail).unwrap(),
                enumerated_rank(n, tail),
                "{n} contrasts at {tail}"
            );
        }
    }
    assert_eq!(signed_rank(4, 1.0).unwrap(), 10);
    assert_eq!(signed_rank(0, 1.0).unwrap(), 0);
}

/// The contrasts 1, 2 and 4 have the pairwise means 1, 1.5, 2, 2.5, 3 and 4, and the eight sets of
/// three ranks have the sums 0, 1, 2, 3, 3, 4, 5 and 6: the ranks at the tails 1/8, 2/8 and 3/8 are 1,
/// 2 and 3, and a tail below 1/8 holds none. A bound that pairs no contrast with itself would take 1.5
/// and 3 at rank 1.
#[test]
fn the_bound_is_the_ranked_pairwise_mean_from_each_end() {
    let contrasts = exact(&[4.0, 1.0, 2.0]);
    let bounds = [
        (0.1, [None, None]),
        (0.125, [Some(1.0), Some(4.0)]),
        (0.25, [Some(1.5), Some(3.0)]),
        (0.375, [Some(2.0), Some(2.5)]),
    ];
    for (tail, bound) in bounds {
        assert_eq!(
            signed_rank_bound(&contrasts, tail).unwrap(),
            bound,
            "{tail}"
        );
    }
    assert_eq!(signed_rank_bound(&[], 0.5).unwrap(), [None, None]);
}

/// Nine paired differences whose interval at rank 6, the 96.1 percent interval of the signed-rank test,
/// is printed as -0.786 to -0.010 (Hollander and Wolfe, *Nonparametric Statistical Methods*, 1999,
/// section 3.3): 10 of the 512 sets have a sum below 6, so each tail is 0.0195.
#[test]
fn the_bound_of_nine_paired_differences_is_the_printed_interval() {
    let differences = exact(&[
        -0.952, 0.147, -1.022, -0.430, -0.620, -0.590, -0.490, 0.080, -0.010,
    ]);
    let [Some(low), Some(high)] = signed_rank_bound(&differences, 0.02).unwrap() else {
        panic!("nine contrasts hold a rank at a tail of 0.02");
    };
    assert!((low + 0.786).abs() < 1e-12, "{low}");
    assert!((high + 0.010).abs() < 1e-12, "{high}");
}

/// A censored contrast is unbounded on its worse side, so every pairwise mean it enters is unbounded
/// there. One censored contrast of three enters three means: the high side is none up to rank 3 and
/// stands from rank 4, where 5 of the 8 sets have a sum below 4 and the fourth largest mean of the
/// high ends 1, 2 and infinity is 2. The low side is unchanged. An infinity of the other sign on the
/// same side makes the pair's mean unbounded as well, where their plain sum is no number.
#[test]
fn a_side_that_an_unbounded_pairwise_mean_reaches_is_none() {
    let censored = [(1.0, 1.0), (2.0, 2.0), (4.0, f64::INFINITY)];
    assert_eq!(
        signed_rank_bound(&censored, 0.125).unwrap(),
        [Some(1.0), None]
    );
    assert_eq!(
        signed_rank_bound(&censored, 0.375).unwrap(),
        [Some(2.0), None]
    );
    assert_eq!(
        signed_rank_bound(&censored, 0.625).unwrap(),
        [Some(2.5), Some(2.0)]
    );
    let open_low = [(f64::NEG_INFINITY, 0.5), (1.0, 1.0), (2.0, 2.0)];
    assert_eq!(
        signed_rank_bound(&open_low, 0.125).unwrap(),
        [None, Some(2.0)]
    );
    let crossed = [
        (f64::INFINITY, f64::NEG_INFINITY),
        (f64::NEG_INFINITY, f64::INFINITY),
        (0.0, 0.0),
    ];
    assert_eq!(signed_rank_bound(&crossed, 0.375).unwrap(), [None, None]);
}

/// One contrast is its own only pairwise mean, and half the sets of one rank have a sum below 1, so
/// at a tail of one half the bound is the contrast on both sides. A halved sum is infinite at the
/// largest double, and a sum of halves is zero at the smallest.
#[test]
fn a_contrast_paired_with_itself_gives_itself_at_the_ends_of_the_doubles() {
    for value in [f64::MAX, -f64::MAX, 5e-324, -5e-324] {
        assert_eq!(
            signed_rank_bound(&[(value, value)], 0.5).unwrap(),
            [Some(value), Some(value)],
            "{value:e}"
        );
    }
}

#[test]
fn a_count_above_the_limit_a_tail_that_is_no_number_and_a_nan_interval_are_faults() {
    let over = "the signed-rank bound takes at most 256 contrasts";
    assert_eq!(fault(signed_rank(SIGNED_RANK_CELLS + 1, 0.0)), over);
    let many = exact(&[0.0; 257]);
    assert_eq!(fault(signed_rank_bound(&many, 0.025)), over);
    let unbounded = "the tail of the order statistic is no finite number";
    for tail in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(fault(signed_rank(3, tail)), unbounded, "{tail}");
    }
    let holed = [(0.0, f64::NAN), (1.0, 1.0), (2.0, 2.0)];
    let nan = "an interval of the signed-rank bound holds a NaN";
    assert_eq!(fault(signed_rank_bound(&holed, 0.125)), nan);
    assert_eq!(signed_rank_bound(&holed, 0.1).unwrap(), [None, None]);
    let low = [(f64::NAN, 0.0), (1.0, 1.0), (2.0, 2.0)];
    assert_eq!(fault(signed_rank_bound(&low, 0.125)), nan);
}
