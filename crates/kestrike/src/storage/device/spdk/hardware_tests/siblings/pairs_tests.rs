//! The expected bounds use t quantiles of 6.314 for two log ratios and 2.920 for three.

use super::pairs::{Pair, Share};

fn close(read: f64, expected: f64) -> bool {
    (read - expected).abs() < 1e-5
}

#[test]
fn a_share_is_the_mean_log_ratio_between_its_two_t_bounds() {
    let three = Share::of(&[-0.1, 0.0, 0.1]).unwrap();
    assert_eq!(three.pairs, 3);
    assert!(close(three.mean, 1.0), "{three:?}");
    assert!(close(three.lower, 0.844858), "{three:?}");
    assert!(close(three.upper, 1.183630), "{three:?}");
    let two = Share::of(&[0.0, 0.2]).unwrap();
    assert!(close(two.mean, 1.105171), "{two:?}");
    assert!(close(two.lower, 0.587781), "{two:?}");
    assert!(close(two.upper, 2.077988), "{two:?}");
    let level = Share::of(&[0.25; 20]).unwrap();
    assert!(close(level.lower, level.mean) && close(level.upper, level.mean));
    assert_eq!(Share::of(&[0.1]), None);
    assert_eq!(Share::of(&[]), None);
}

#[test]
fn a_share_past_the_table_takes_its_last_and_widest_quantile() {
    let spread = |pairs: usize| -> Vec<f64> {
        (0..pairs)
            .map(|at| if at % 2 == 0 { 0.1 } else { -0.1 })
            .collect()
    };
    let half = |pairs: usize| Share::of(&spread(pairs)).unwrap().upper.ln();
    let deviation = |pairs: usize| 0.1 * (pairs as f64 / (pairs - 1) as f64).sqrt();
    for (pairs, quantile) in [(20, 1.729), (40, 1.685), (42, 1.684), (400, 1.684)] {
        let expected = quantile * deviation(pairs) / (pairs as f64).sqrt();
        assert!(close(half(pairs), expected), "{pairs} pairs");
    }
}

#[test]
fn a_pair_whose_raw_runs_part_by_more_than_five_percent_is_void() {
    let pair = |raw_before, raw_behind| Pair {
        owners: 1_445_000.0,
        raw_before,
        raw_behind,
    };
    let read = pair(1_650_000.0, 1_666_000.0).log_ratio().unwrap();
    assert!(close(read, -0.137491), "{read}");
    assert!(pair(1_000_000.0, 1_050_000.0).log_ratio().is_ok());
    let void = |pair: Pair| pair.log_ratio().unwrap_err();
    let apart = void(pair(1_000_000.0, 1_050_001.0));
    assert_eq!(apart, "void: the raw runs part by 5.0 percent");
    let states = void(pair(1_320_000.0, 1_100_000.0));
    assert_eq!(states, "void: the raw runs part by 20.0 percent");
    for absent in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let figure = "void: a figure of the pair is no positive number";
        assert_eq!(void(pair(absent, 1_650_000.0)), figure);
        assert_eq!(void(pair(1_650_000.0, absent)), figure);
        let owners = Pair {
            owners: absent,
            ..pair(1_650_000.0, 1_650_000.0)
        };
        assert_eq!(void(owners), figure);
    }
}
