//! The round-trip estimate against values worked by hand from its two update rules.
//!
//! The first sample `r` gives a smoothed round trip of `r` and a mean deviation of `r / 2`. A later sample gives a deviation of three quarters of the old one plus a quarter of the sample's distance from the old smoothed round trip, and then a smoothed round trip of seven eighths of the old one plus an eighth of the sample. The bound is the smoothed round trip plus four deviations.

use super::round_trip::RoundTrip;

const EPOCH: u64 = 3;

/// No epoch has a bound before a sample, and a sample gives its own epoch a bound and no other.
#[test]
fn a_bound_exists_only_for_the_epoch_of_the_samples() {
    let mut round_trip = RoundTrip::default();
    assert_eq!(round_trip.bound(EPOCH), None);
    round_trip.sample(EPOCH, 800);
    assert_eq!(round_trip.bound(EPOCH), Some(800 + 4 * 400));
    assert_eq!(round_trip.bound(EPOCH + 1), None);
}

/// Samples of 800, 400 and 750 microseconds. After 800: smoothed 800, deviation 400, bound 2,400. After 400: deviation 300 + 100 = 400, smoothed 700 + 50 = 750, bound 2,350. After 750: deviation 300 + 0 = 300, smoothed 750, bound 1,950. An update that moved the smoothed round trip ahead of the deviation would measure the second sample from 750 and give 2,300.
#[test]
fn each_sample_moves_the_deviation_and_then_the_smoothed_round_trip() {
    let mut round_trip = RoundTrip::default();
    let bounds = [800, 400, 750].map(|sample| {
        round_trip.sample(EPOCH, sample);
        round_trip.bound(EPOCH)
    });
    assert_eq!(bounds, [Some(2_400), Some(2_350), Some(1_950)]);
}

/// Sixty samples of 1,000 microseconds: the deviation falls by a quarter with each, so the bound never rises and ends within 3 microseconds of the sample, the fourfold deviation's last whole microseconds.
#[test]
fn equal_samples_bring_the_bound_down_to_their_value() {
    let mut round_trip = RoundTrip::default();
    let mut last = u64::MAX;
    for _ in 0..60 {
        round_trip.sample(EPOCH, 1_000);
        let bound = round_trip.bound(EPOCH).expect("a sampled epoch");
        assert!(bound <= last, "{bound} above {last}");
        last = bound;
    }
    assert!((1_000..=1_003).contains(&last), "{last}");
}

/// A sample of 5,000 microseconds behind equal samples of 1,000: the smoothed round trip is 875 + 625 = 1,500 and the deviation at least a quarter of the distance of 4,000, so the bound stands above the late sample, at 5,500 plus the at most 3 microseconds the deviation still held.
#[test]
fn one_late_sample_lifts_the_bound_above_itself() {
    let mut round_trip = RoundTrip::default();
    for _ in 0..60 {
        round_trip.sample(EPOCH, 1_000);
    }
    round_trip.sample(EPOCH, 5_000);
    let bound = round_trip.bound(EPOCH).expect("a sampled epoch");
    assert!((5_500..=5_503).contains(&bound), "{bound}");
}

/// A sample under another epoch starts the estimate from that sample: 100 microseconds give that epoch a bound of 100 + 4 * 50, whatever the earlier epoch's samples were, and the earlier epoch has no bound.
#[test]
fn a_sample_of_another_epoch_starts_the_estimate_again() {
    let mut round_trip = RoundTrip::default();
    round_trip.sample(EPOCH, 800);
    round_trip.sample(EPOCH, 400);
    round_trip.sample(EPOCH + 1, 100);
    assert_eq!(round_trip.bound(EPOCH + 1), Some(300));
    assert_eq!(round_trip.bound(EPOCH), None);
}

/// The largest sample saturates each term where its scaling would overflow, as a first sample and behind one.
#[test]
fn the_largest_sample_saturates() {
    let mut round_trip = RoundTrip::default();
    round_trip.sample(EPOCH, u64::MAX);
    assert_eq!(round_trip.bound(EPOCH), Some(u64::MAX));
    round_trip.sample(EPOCH, u64::MAX);
    assert_eq!(round_trip.bound(EPOCH), Some(u64::MAX));
}
