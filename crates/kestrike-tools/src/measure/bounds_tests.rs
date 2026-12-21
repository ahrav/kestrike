use super::{COUNT_MAX, P50, P90, P99, Quantile, effective, ranks, stretched};

#[derive(Clone)]
struct Big(Vec<u32>);

impl Big {
    fn from(value: u128) -> Big {
        let mut limbs = Vec::new();
        let mut rest = value;
        while rest > 0 {
            limbs.push(rest as u32);
            rest >>= 32;
        }
        Big(limbs)
    }

    fn times(&self, by: u64) -> Big {
        let mut carry = 0u128;
        let mut limbs = Vec::with_capacity(self.0.len() + 2);
        for &limb in &self.0 {
            let product = u128::from(limb) * u128::from(by) + carry;
            limbs.push(product as u32);
            carry = product >> 32;
        }
        while carry > 0 {
            limbs.push(carry as u32);
            carry >>= 32;
        }
        Big(limbs)
    }

    fn over(&self, by: u64) -> Big {
        let mut rest = 0u128;
        let mut limbs = vec![0; self.0.len()];
        for at in (0..self.0.len()).rev() {
            let part = (rest << 32) | u128::from(self.0[at]);
            limbs[at] = (part / u128::from(by)) as u32;
            rest = part % u128::from(by);
        }
        assert_eq!(rest, 0, "the division is exact");
        Big(limbs)
    }

    fn plus(&self, other: &Big) -> Big {
        let mut limbs = Vec::new();
        let mut carry = 0u64;
        for at in 0..self.0.len().max(other.0.len()) {
            let sum = u64::from(*self.0.get(at).unwrap_or(&0))
                + u64::from(*other.0.get(at).unwrap_or(&0))
                + carry;
            limbs.push(sum as u32);
            carry = sum >> 32;
        }
        if carry > 0 {
            limbs.push(carry as u32);
        }
        Big(limbs)
    }

    fn cmp_value(&self, other: &Big) -> std::cmp::Ordering {
        let trim = |limbs: &[u32]| -> Vec<u32> {
            let mut limbs = limbs.to_vec();
            while limbs.last() == Some(&0) {
                limbs.pop();
            }
            limbs
        };
        let (a, b) = (trim(&self.0), trim(&other.0));
        a.len()
            .cmp(&b.len())
            .then_with(|| a.iter().rev().cmp(b.iter().rev()))
    }
}

fn choose(n: u64, k: u64) -> Big {
    (0..k).fold(Big::from(1), |c, i| c.times(n - i).over(i + 1))
}

fn exact(n: u64, q: (u64, u64)) -> (Option<u64>, Option<u64>) {
    let (a, b) = q;
    let c = b - a;
    let whole = (0..n).fold(Big::from(1), |big, _| big.times(b));
    let mut cumulative = Vec::new();
    let mut sum = Big::from(0);
    for j in 0..=n {
        let mut term = choose(n, j);
        for _ in 0..j {
            term = term.times(a);
        }
        for _ in 0..n - j {
            term = term.times(c);
        }
        sum = sum.plus(&term);
        cumulative.push(sum.clone());
    }
    let at_most = |k: u64| cumulative[k as usize].times(40);
    let low = (1..=n)
        .filter(|&r| at_most(r - 1).cmp_value(&whole).is_le())
        .max();
    let high = (1..=n).find(|&r| {
        let above = whole.times(40);
        let tail = at_most(r - 1);
        let forty_tail_plus_whole = whole.plus(&tail);
        forty_tail_plus_whole.cmp_value(&above).is_ge()
    });
    (low, high)
}

const RATIOS: [(Quantile, (u64, u64)); 3] = [(P50, (1, 2)), (P90, (9, 10)), (P99, (99, 100))];

#[test]
fn the_ranks_equal_exact_rational_sums_for_every_count_up_to_119() {
    for (q, ratio) in RATIOS {
        for n in 1..=119 {
            let got = ranks(n, q);
            assert_eq!((got.low(), got.high()), exact(n, ratio), "n {n} q {q:?}");
        }
    }
}

#[test]
fn a_p99_of_1000_values_takes_ranks_983_and_997() {
    let got = ranks(1000, P99);
    assert_eq!((got.low(), got.high()), (Some(983), Some(997)));
    assert_eq!(exact(1000, (99, 100)), (Some(983), Some(997)));
}

#[test]
fn a_p99_has_an_upper_rank_from_368_values_on() {
    assert_eq!(ranks(367, P99).high(), None);
    assert_eq!(ranks(368, P99).high(), Some(368));
    assert_eq!(ranks(1, P99).low(), Some(1));
    assert_eq!(ranks(1, P50).low(), None);
    assert_eq!(ranks(5, P50).low(), None);
    assert_eq!(ranks(6, P50).low(), Some(1));
}

#[test]
fn the_nearest_rank_is_the_ceiling_of_q_times_n() {
    let cases = [
        (P50, 1, 1),
        (P50, 4, 2),
        (P50, 5, 3),
        (P90, 10, 9),
        (P90, 11, 10),
        (P99, 100, 99),
        (P99, 101, 100),
        (P99, COUNT_MAX, 33_218_888),
    ];
    for (q, n, rank) in cases {
        assert_eq!(q.nearest_rank(n), rank, "{q:?} of {n}");
    }
}

#[test]
fn the_largest_count_gives_ranks_around_the_nearest_rank() {
    for q in [P50, P90, P99] {
        let got = ranks(COUNT_MAX, q);
        let (low, high) = (got.low().expect("a low rank"), got.high().expect("a high"));
        let rank = q.nearest_rank(COUNT_MAX);
        let n = COUNT_MAX as f64;
        let p = q.numerator as f64 / q.denominator as f64;
        let spread = 1.96 * (n * p * (1.0 - p)).sqrt();
        assert!(low < rank && rank < high, "{q:?}: {low} {rank} {high}");
        for (side, bound) in [(rank - low, spread), (high - rank, spread)] {
            assert!(
                (side as f64 - bound).abs() < 5.0,
                "{q:?}: {side} against {bound}"
            );
        }
    }
}

#[test]
#[should_panic(expected = "33554433 values")]
fn a_count_above_the_largest_panics() {
    ranks(COUNT_MAX + 1, P50);
}

#[test]
fn the_ranks_equal_exact_rational_sums_at_counts_past_119() {
    for (q, ratio) in RATIOS {
        for n in [120, 367, 368, 400, 1000] {
            let got = ranks(n, q);
            assert_eq!((got.low(), got.high()), exact(n, ratio), "n {n} q {q:?}");
        }
    }
}

/// `n` values in tape order: 1 at each position of `slow` and 0 at the others, so the values
/// above the point 0 are the slow ones.
fn tape(n: usize, slow: impl IntoIterator<Item = usize>) -> Vec<u64> {
    let mut values = vec![0; n];
    for at in slow {
        values[at] = 1;
    }
    values
}

#[test]
fn slow_values_spread_one_a_batch_count_in_full() {
    // Each of the 32 batches of 100 holds one of the 32 slow values, its share, so the batches'
    // counts vary by nothing and all 3,200 values count.
    let spread = tape(3200, (0..32).map(|batch| 100 * batch + 50));
    assert_eq!(effective(&spread, 0), 3200);
}

#[test]
fn one_burst_of_32_slow_values_among_3200_is_worth_91() {
    // The counts are 32 and thirty-one zeros around a share of 1: their variance is
    // (31^2 + 31 * 1^2) / 31 = 32. Independent values give a batch's count the variance
    // 100 * 0.01 * 0.99 = 0.99, so the design effect is 32 / 0.99 = 32.32 and the values are
    // worth 3200 / 32.32 * 0.9235 = 91.4.
    for first in [0, 1500, 3168] {
        let burst = tape(3200, first..first + 32);
        assert_eq!(effective(&burst, 0), 91, "a burst from {first}");
    }
}

#[test]
fn a_burst_across_two_batches_and_pairs_in_every_other_batch_count_between() {
    // Sixteen slow values end batch 0 and sixteen begin batch 1: the variance is
    // (2 * 15^2 + 30 * 1^2) / 31 = 15.48, the design effect 15.48 / 0.99 = 15.64 and the worth
    // 3200 / 15.64 * 0.9235 = 188.9.
    assert_eq!(effective(&tape(3200, 84..116), 0), 188);
    // Two slow values in each even batch: the variance is 32 * 1^2 / 31 = 1.032, the design
    // effect 1.032 / 0.99 = 1.043 and the worth 3200 / 1.043 * 0.9235 = 2834.2.
    let pairs = tape(3200, (0..16).flat_map(|pair| [200 * pair, 200 * pair + 1]));
    assert_eq!(effective(&pairs, 0), 2834);
}

#[test]
fn a_burst_at_either_end_of_1000_values_is_worth_91() {
    // 1,000 values stand in eight batches of 32 and twenty-four of 31, in the order 32, 31, 31,
    // 31, and ten of them are slow, so a batch of size s has the share s / 100. A burst in the
    // first batch gives the squared distances (10 - 0.32)^2 + 7 * 0.32^2 + 24 * 0.31^2 = 96.7256,
    // the variance 96.7256 / 31 = 3.1202 over 31.25 * 0.01 * 0.99 = 0.309375, a design effect of
    // 10.085 and a worth of 1000 / 10.085 * 0.9235 = 91.6. A burst in the last batch, of 31,
    // gives (10 - 0.31)^2 + 8 * 0.32^2 + 23 * 0.31^2 = 96.9256, a design effect of 10.106 and a
    // worth of 91.4.
    assert_eq!(effective(&tape(1000, 0..10), 0), 91);
    assert_eq!(effective(&tape(1000, 990..1000), 0), 91);
}

#[test]
fn values_that_give_no_ratio_count_in_full() {
    assert_eq!(
        effective(&tape(31, 0..10), 0),
        31,
        "fewer values than batches"
    );
    assert_eq!(
        effective(&tape(3200, []), 0),
        3200,
        "no value above the point"
    );
    assert_eq!(
        effective(&tape(3200, 0..3200), 0),
        3200,
        "every value above"
    );
    assert_eq!(effective(&[], 0), 0);
}

#[test]
fn stretched_ranks_of_every_value_are_the_ranks() {
    for q in [P50, P90, P99] {
        for n in [1, 5, 6, 367, 368, 1000] {
            let (plain, same) = (ranks(n, q), stretched(n, n, q));
            assert_eq!(
                (same.low(), same.high()),
                (plain.low(), plain.high()),
                "{n}"
            );
        }
    }
}

#[test]
fn stretched_ranks_stand_at_the_edges_of_the_effective_ranks_shares() {
    // The median of 100 values takes ranks 40 and 61. Among 1,000 values worth 100, ten values
    // stand for one: the lower rank is the first after the 39 * 10 that stand for ranks 1 to 39,
    // and the upper rank the last of the 61 * 10 that stand for ranks 1 to 61.
    assert_eq!(exact(100, (1, 2)), (Some(40), Some(61)));
    let median = stretched(1000, 100, P50);
    assert_eq!((median.low(), median.high()), (Some(391), Some(610)));
    // A p99 of 524 values takes ranks 514 and 524: 513 * 1000 / 524 = 979.007 values stand for
    // ranks 1 to 513, and all 1,000 for ranks 1 to 524.
    assert_eq!(exact(524, (99, 100)), (Some(514), Some(524)));
    let tail = stretched(1000, 524, P99);
    assert_eq!((tail.low(), tail.high()), (Some(980), Some(1000)));
    // A p99 of 370 values takes ranks 362 and 370: 361 * 380 / 370 = 370.76 of 380 values stand
    // for ranks 1 to 361, and all 380 for ranks 1 to 370.
    assert_eq!(exact(370, (99, 100)), (Some(362), Some(370)));
    let near = stretched(380, 370, P99);
    assert_eq!((near.low(), near.high()), (Some(371), Some(380)));
    // A p99 of 359 values has the lower rank 351 and no upper rank: 350 * 368 / 359 = 358.77.
    assert_eq!(exact(359, (99, 100)), (Some(351), None));
    let edge = stretched(368, 359, P99);
    assert_eq!((edge.low(), edge.high()), (Some(359), None));
    // A p99 of 91 values has the lower rank 88 and no upper rank: 87 * 1000 / 91 = 956.04.
    assert_eq!(exact(91, (99, 100)), (Some(88), None));
    let short = stretched(1000, 91, P99);
    assert_eq!((short.low(), short.high()), (Some(957), None));
    let one = stretched(1000, 1, P99);
    assert_eq!((one.low(), one.high()), (Some(1), None));
}

#[test]
#[should_panic(expected = "1001 effective of 1000 values")]
fn more_effective_values_than_values_panic() {
    stretched(1000, 1001, P50);
}

#[test]
fn stretched_ranks_hold_the_ranks_of_all_values_between_them() {
    for q in [P50, P90, P99] {
        for n in 1..=256 {
            let plain = ranks(n, q);
            for worth in 1..=n {
                let wide = stretched(n, worth, q);
                if let Some(low) = wide.low() {
                    assert!(
                        plain.low().is_some_and(|rank| low <= rank),
                        "{q:?} {worth} of {n}"
                    );
                }
                if let Some(high) = wide.high() {
                    assert!(
                        plain.high().is_some_and(|rank| rank <= high),
                        "{q:?} {worth} of {n}"
                    );
                }
            }
        }
    }
}
