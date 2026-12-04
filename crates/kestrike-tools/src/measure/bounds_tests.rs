use super::{COUNT_MAX, P50, P90, P99, Quantile, ranks};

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
