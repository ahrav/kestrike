//! Counts the delta blocks a tenure's suffix seals when fills arrive at a stream's rate, and the fills a delta region
//! admits before the log refuses `Exhausted`.

use super::delta::{Cause, Record};
use super::delta_tests::{remove, wide};
use super::suffix::{SuffixLimits, SuffixLog, SuffixRefusal};
use super::suffix_tests::{opened, take};
use crate::storage::seeded::SplitMix64;

const NANOS: f64 = 1e9;

/// Fills arrive as a Poisson process at `fills_a_second`. Each appends an INSERT of one extent and, with `evicts`, the
/// REMOVE of one evicted object. The log holds `region` delta blocks and seals its open block `flush_ns` after the
/// block's first record. The stream ends after `fills` fills or at the log's first refusal.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pace {
    pub fills_a_second: f64,
    pub evicts: bool,
    pub flush_ns: u64,
    pub region: u64,
    pub fills: u64,
    pub seed: u64,
}

/// One [`stream`] reports the fills the log admitted, the blocks written, the last admitted fill's stream time in
/// seconds, and any refusal that ended the stream.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Sealed {
    pub fills: u64,
    pub blocks: u64,
    pub seconds: f64,
    pub refused: Option<SuffixRefusal>,
}

/// Seals the open block when its flush time is at or before `at`, writes every sealed block and returns the count
/// written.
fn written(log: &mut SuffixLog, at: u64) -> u64 {
    log.flush_due(at);
    let mut blocks = 0;
    while let Some((lsn, _)) = take(log) {
        log.written(lsn);
        blocks += 1;
    }
    blocks
}

/// Runs `pace` through [`SuffixLog`] and writes each sealed block at once.
pub(crate) fn stream(pace: &Pace) -> Sealed {
    let limits = SuffixLimits {
        flush_ns: pace.flush_ns,
        queue_blocks: 64,
        oldest_ns: u64::MAX,
        uncertified: 1 << 40,
    };
    let mut log = opened((limits, pace.region), (0, pace.region), 0);
    let mut draws = SplitMix64::new(pace.seed);
    let mut read = Sealed {
        fills: 0,
        blocks: 0,
        seconds: 0.0,
        refused: None,
    };
    let mut now = 0.0f64;
    for fill in 0..pace.fills {
        let unit = (draws.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
        now += -(1.0 - unit).ln() / pace.fills_a_second * NANOS;
        let at = now as u64;
        read.blocks += written(&mut log, at);
        let slot = (fill % (1 << 20)) as usize;
        let mut appended = log.append(at, &Record::Insert(wide(slot, fill % (1 << 30), 1)));
        if pace.evicts && appended.is_ok() {
            let evicted = wide(
                (slot + (1 << 19)) % (1 << 20),
                (fill + (1 << 29)) % (1 << 30),
                1,
            );
            appended = log.append(at, &remove(&evicted, Cause::Evict));
        }
        if let Err(refusal) = appended {
            read.refused = Some(refusal);
            break;
        }
        read.fills += 1;
        read.seconds = now / NANOS;
    }
    read
}

/// The renewal model estimates blocks a second. Each block opens on a fill, collects the fills of the next `flush_ns`
/// and seals; a block that reaches `cap` fills seals at its byte limit.
pub(crate) fn renewal(fills_a_second: f64, flush_ns: u64, cap: f64) -> f64 {
    let fills_a_block = (1.0 + fills_a_second * flush_ns as f64 / NANOS).min(cap);
    fills_a_second / fills_a_block
}

fn setting<T: std::str::FromStr>(name: &str, default: T) -> T {
    let read = std::env::var(name).ok().and_then(|text| text.parse().ok());
    read.unwrap_or(default)
}

fn listed(name: &str, default: &str) -> Vec<f64> {
    let text = std::env::var(name).unwrap_or_else(|_| default.to_owned());
    (text.split(',').filter(|field| !field.is_empty()))
        .map(|field| field.parse().expect("a number"))
        .collect()
}

/// For each rate of `OUTSIDE_BOUND_RATES` and each flush interval of `OUTSIDE_BOUND_FLUSH_NS`, prints the blocks a
/// second that [`SuffixLog`] seals over `OUTSIDE_BOUND_FILLS` fills and the renewal model's estimate. For a region of
/// `OUTSIDE_BOUND_REGION` blocks it prints the fills admitted and the stream time in seconds of the last one.
pub(crate) fn hours() {
    let evicts: bool = setting("OUTSIDE_BOUND_EVICTS", true);
    let fills: u64 = setting("OUTSIDE_BOUND_FILLS", 400_000);
    let region: u64 = setting("OUTSIDE_BOUND_REGION", 65_536);
    let seed: u64 = setting("OUTSIDE_BOUND_SEED", 1);
    let flushes = listed(
        "OUTSIDE_BOUND_FLUSH_NS",
        "100000,1000000,10000000,100000000,1000000000",
    );
    let packed = stream(&Pace {
        fills_a_second: 1_000.0,
        evicts,
        flush_ns: u64::MAX - 1,
        region: 1 << 20,
        fills,
        seed,
    });
    let cap = packed.fills as f64 / packed.blocks.max(1) as f64;
    println!(
        "BOUND cap evicts={evicts} fills={} blocks={} fills_a_block={cap:.3}",
        packed.fills, packed.blocks
    );
    for rate in listed("OUTSIDE_BOUND_RATES", "11,211,875,1066,2475,36305") {
        for &flush in &flushes {
            let flush_ns = flush as u64;
            let long = stream(&Pace {
                fills_a_second: rate,
                evicts,
                flush_ns,
                region: 1 << 40,
                fills,
                seed,
            });
            let ended = stream(&Pace {
                fills_a_second: rate,
                evicts,
                flush_ns,
                region,
                fills: u64::MAX,
                seed,
            });
            let a_second = long.blocks as f64 / long.seconds;
            println!(
                "BOUND rate={rate} evicts={evicts} flush_ns={flush_ns} seed={seed} fills={} blocks={} seconds={:.1} blocks_a_second={a_second:.3} fills_a_block={:.3} renewal={:.3} region={region} admitted={} ended_s={:.1} refused={:?}",
                long.fills,
                long.blocks,
                long.seconds,
                long.fills as f64 / long.blocks.max(1) as f64,
                renewal(rate, flush_ns, cap),
                ended.fills,
                ended.seconds,
                ended.refused,
            );
        }
    }
}

#[test]
fn outside_probe_prints_the_hours_a_delta_region_lasts() {
    if std::env::var_os("OUTSIDE_PROBE").is_some() {
        hours();
    }
}

#[test]
fn outside_probe_a_short_flush_seals_a_block_a_fill_and_the_region_ends_the_tenure() {
    for evicts in [false, true] {
        let read = stream(&Pace {
            fills_a_second: 100.0,
            evicts,
            flush_ns: 1,
            region: 64,
            fills: 1_000,
            seed: 1,
        });
        assert_eq!((read.fills, read.blocks), (64, 64), "{evicts}");
        assert_eq!(read.refused, Some(SuffixRefusal::Exhausted), "{evicts}");
    }
}

#[test]
fn outside_probe_a_long_flush_packs_each_block_to_its_bytes() {
    let packed = |evicts| {
        stream(&Pace {
            fills_a_second: 2_000.0,
            evicts,
            flush_ns: 1_000_000_000,
            region: 1_024,
            fills: u64::MAX,
            seed: 1,
        })
    };
    let (alone, paired) = (packed(false), packed(true));
    assert_eq!(alone.refused, Some(SuffixRefusal::Exhausted));
    assert_eq!(paired.refused, Some(SuffixRefusal::Exhausted));
    assert!((23_900..24_000).contains(&paired.fills), "{paired:?}");
    assert!((42_100..42_300).contains(&alone.fills), "{alone:?}");
}

#[test]
fn outside_probe_the_blocks_a_second_follow_the_renewal_count_under_the_byte_limit() {
    for (rate, flush_ns) in [(1_000.0, 1_000_000), (200.0, 10_000_000), (50.0, 100_000)] {
        let read = stream(&Pace {
            fills_a_second: rate,
            evicts: true,
            flush_ns,
            region: 1 << 40,
            fills: 200_000,
            seed: 1,
        });
        let counted = read.blocks as f64 / read.seconds;
        let expected = renewal(rate, flush_ns, 23.4);
        assert!(
            (counted / expected - 1.0).abs() < 0.02,
            "{rate} {flush_ns}: {counted} {expected}"
        );
    }
}
