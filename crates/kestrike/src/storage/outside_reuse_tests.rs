//! The tests use `Recency` as the reference for `Sketch` at rate `1.0` and that full-rate sketch as the reference for sampling.

use std::collections::VecDeque;

use super::outside_reuse::Sketch;
use super::outside_small::Small;
use super::seeded::SplitMix64;

/// `Recency` supplies independent hit counts for each capacity. Callers must use a consistent unit charge per key because hits retain the stored charge.
struct Recency {
    size: u64,
    held: VecDeque<(u64, u64)>,
    units: u64,
}

impl Recency {
    fn hit(&mut self, key: u64, units: u64) -> bool {
        let found = self.held.iter().position(|&(held, _)| held == key);
        if let Some(at) = found {
            let entry = self.held.remove(at).expect("a held key");
            self.held.push_back(entry);
            return true;
        }
        self.held.push_back((key, units));
        self.units += units;
        while self.units > self.size {
            let (_, gone) = self.held.pop_front().expect("a held key");
            self.units -= gone;
        }
        false
    }
}

fn units_of(key: u64) -> u64 {
    1 + key % 7
}

fn fits(sketch: &Sketch, requests: u64) -> Vec<u64> {
    (sketch.read().shares.iter())
        .map(|share| (share.1 * requests as f64).round() as u64)
        .collect()
}

#[test]
fn a_rate_of_one_reads_each_request_at_the_units_asked_for_since_its_keys_last_request() {
    let mut sketch = Sketch::new(1.0, 0, &[4, 5, 9, 10]);
    sketch.count();
    for (key, units) in [(1, 2), (2, 3), (1, 2), (3, 4), (2, 3), (9, 20), (9, 20)] {
        sketch.record(key, units);
    }
    assert_eq!(sketch.read().requests, (7, 7));
    assert_eq!(fits(&sketch, 7), [0, 1, 2, 2]);
}

#[test]
fn a_rate_of_one_reads_the_hits_of_a_recency_cache_at_every_size() {
    let sizes = [8, 40, 160, 640];
    let mut caches: Vec<Recency> = (sizes.iter())
        .map(|&size| Recency {
            size,
            held: VecDeque::new(),
            units: 0,
        })
        .collect();
    let mut sketch = Sketch::new(1.0, 0, &sizes);
    sketch.count();
    let mut draws = SplitMix64::new(11);
    let mut hits = [0u64; 4];
    let requests = 40_000u64;
    for _ in 0..requests {
        let wide = draws.below(4) == 0;
        let key = draws.below(if wide { 2_000 } else { 60 });
        for (cache, hits) in caches.iter_mut().zip(&mut hits) {
            *hits += u64::from(cache.hit(key, units_of(key)));
        }
        sketch.record(key, units_of(key));
    }
    assert_eq!(fits(&sketch, requests), hits);
    assert!(
        hits[0] > 0 && hits[0] < hits[3] && hits[3] < requests,
        "{hits:?}"
    );
}

fn skewed() -> (Vec<(u64, u64)>, u64) {
    let keys = 40_000u64;
    let weights: Vec<f64> = (1..=keys).map(|rank| (rank as f64).powf(-0.9)).collect();
    let sum: f64 = weights.iter().sum();
    let mut through = 0.0;
    let cdf: Vec<f64> = (weights.iter())
        .map(|weight| {
            through += weight / sum;
            through
        })
        .collect();
    let mut draws = SplitMix64::new(5);
    let requests = (0..600_000)
        .map(|_| {
            let unit = (draws.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
            let rank = (cdf.partition_point(|&sum| sum < unit) as u64).min(keys - 1);
            let key = (rank * 7919) % keys;
            (key, units_of(key))
        })
        .collect();
    (requests, (0..keys).map(units_of).sum())
}

#[test]
fn a_sample_reads_the_whole_streams_shares_within_three_in_a_hundred_at_sizes_250_of_its_keys_deep()
{
    let (requests, total) = skewed();
    for (rate, parts, held) in [
        (0.1, &[4, 16, 64][..], 3_000..5_000),
        (0.4, &[1, 4][..], 800..1_300),
    ] {
        let sizes: Vec<u64> = parts.iter().map(|part| total * part / 64).collect();
        let (mut whole, mut sample) = (Sketch::new(1.0, 0, &sizes), Sketch::new(rate, 0, &sizes));
        let (mut all, mut some) = (Small::new(1.0, 0, &sizes), Small::new(rate, 0, &sizes));
        for (at, &(key, units)) in requests.iter().enumerate() {
            if at == 200_000 {
                whole.count();
                sample.count();
                all.count();
                some.count();
            }
            whole.record(key, units);
            sample.record(key, units);
            all.record(key, units);
            some.record(key, units);
        }
        let (whole, sample) = (whole.read(), sample.read());
        for (whole, sample) in whole.shares.iter().zip(&sample.shares) {
            assert!(
                (whole.2 - sample.2).abs() < 0.03,
                "{rate} {whole:?} {sample:?}"
            );
        }
        let last = sizes.len() - 1;
        assert!(whole.shares[0].2 > 0.1, "{whole:?}");
        assert!(whole.shares[last].2 > whole.shares[0].2 + 0.1, "{whole:?}");
        assert!(held.contains(&sample.most), "{rate} {}", sample.most);
        let (all, some) = (all.read(), some.read());
        for (all, some) in all.iter().zip(&some) {
            assert!((all.2 - some.2).abs() < 0.03, "{rate} {all:?} {some:?}");
        }
        assert!(all[0].2 > whole.shares[0].2 + 0.02, "{all:?} {whole:?}");
    }
}

#[test]
fn a_miniature_keeps_a_hit_member_past_newer_ones_where_the_recency_count_drops_it() {
    let (mut small, mut sketch) = (Small::new(1.0, 0, &[3]), Sketch::new(1.0, 0, &[3]));
    small.count();
    sketch.count();
    for key in [1, 2, 3, 1, 4, 2, 5, 1, 2] {
        small.record(key, 1);
        sketch.record(key, 1);
    }
    assert_eq!((small.read()[0].1 * 9.0).round() as u64, 3);
    assert_eq!(fits(&sketch, 9), [2]);
}

#[test]
fn the_stack_holds_its_limit_and_a_key_that_left_reads_as_a_miss() {
    let mut sketch = Sketch::new(1.0, 0, &[10, 100]);
    sketch.count();
    for key in 0..500 {
        sketch.record(key, 1);
    }
    sketch.record(0, 1);
    sketch.record(499, 1);
    let read = sketch.read();
    assert_eq!((read.most, read.left[0]), (100, 401));
    assert_eq!(fits(&sketch, 502), [1, 1]);
}
