//! The derivation's cases on the fixture files: each of the seven lines equals the figure computed here by hand
//! from the fixture's own layout, with `low <= value <= high`.

use super::{ROWS, derive, latencies, median, quantile, rate};
use crate::measure::bounds::{P50, P90, P99};
use crate::tools::measure_raw_pair::raw::tests::{read, samples, taped, workload};
use crate::tools::measure_raw_pair::raw::{Part, Raw, Sample, Which};

fn fixture() -> (Raw, Raw) {
    let read = |which| read(which, &samples(which, 3)).expect("the fixture file reads");
    (read(Which::Volume), read(Which::Wire))
}

/// The value at `rank`, counted from 1, of the ascending latencies of the open part's reads or hits: class `c`
/// holds `base + 1000 * c + j` for `j` below its count, and the counts by class are 472, 577, 690 and 472.
fn mixed(base: u64, rank: u64) -> u64 {
    let mut before = 0;
    for (class, count) in [472u64, 577, 690, 472].into_iter().enumerate() {
        if rank <= before + count {
            return base + 1000 * class as u64 + (rank - before - 1);
        }
        before += count;
    }
    panic!("rank {rank} stands above the 2,211 rows");
}

/// NEAREST-RANK and DERIVED: the five latency lines. The volume's 2,211 reads have the nearest ranks 1,106,
/// 1,990 and 2,189 with the interval ranks (1,059, 1,153), (1,962, 2,018) and (2,179, 2,199); its 690 reads of
/// the large object the rank 684 with (678, 689); its 789 writes the rank 782 with (775, 787). The wire's
/// median is the value at rank 1,106 of its hits, at rank 345 of its 690 large hits and at rank 395 of its fills.
#[test]
fn each_latency_line_is_the_volume_s_quantile_plus_the_wire_s_median() {
    let (volume, wire) = fixture();
    let verdict = derive(&workload(), &volume, &wire);
    let hit_median = mixed(100, 1106);
    assert_eq!(hit_median, 2156);
    let (large_median, fill_median) = (2100 + 344, 5000 + 394);
    let expected = [
        (
            "hit-latency-p50",
            [mixed(1000, 1106), mixed(1000, 1059), mixed(1000, 1153)],
            hit_median,
        ),
        (
            "hit-latency-p90",
            [mixed(1000, 1990), mixed(1000, 1962), mixed(1000, 2018)],
            hit_median,
        ),
        (
            "hit-latency-p99",
            [mixed(1000, 2189), mixed(1000, 2179), mixed(1000, 2199)],
            hit_median,
        ),
        (
            "hit-latency-large-p99",
            [3000 + 683, 3000 + 677, 3000 + 688],
            large_median,
        ),
        (
            "fill-latency-p99",
            [9000 + 781, 9000 + 774, 9000 + 786],
            fill_median,
        ),
    ];
    for (line, (name, device, transport)) in verdict.lines().iter().zip(expected) {
        let figures = (line.name(), line.value(), line.low(), line.high());
        let [value, low, high] = device.map(|micros| u128::from(micros + transport));
        assert_eq!(figures, (name, value, low, high));
        assert!(low <= value && value <= high, "{name}");
    }
    assert_eq!(mixed(1000, 1106), 3056, "the 57th read of the large object");
    assert_eq!((mixed(1000, 1990), mixed(1000, 2189)), (4250, 4449));
    let text = verdict.text();
    let printed: Vec<&str> = text.lines().take(5).collect();
    let lines = [
        r#"MEASURE {"target": "io2.hit-latency-p50", "value": 5.212, "low": 5.165, "high": 5.259}"#,
        r#"MEASURE {"target": "io2.hit-latency-p90", "value": 6.406, "low": 6.378, "high": 6.434}"#,
        r#"MEASURE {"target": "io2.hit-latency-p99", "value": 6.605, "low": 6.595, "high": 6.615}"#,
        r#"MEASURE {"target": "io2.hit-latency-large-p99", "value": 6.127, "low": 6.121, "high": 6.132}"#,
        r#"MEASURE {"target": "io2.fill-latency-p99", "value": 15.175, "low": 15.168, "high": 15.180}"#,
    ];
    assert_eq!(printed, lines);
}

/// The body bytes of the rows `first..first + count` of a rate part over `section`, which the rows cycle through.
fn bytes(section: &[usize], first: u64, count: u64) -> u128 {
    let bodies = [8192u128, 15_743, 241_011, 8076];
    (first..first + count)
        .map(|k| bodies[section[k as usize % section.len()]])
        .sum()
}

/// DERIVED: a throughput line is the smaller of the volume's and the wire's body bytes a second at depth 4, with
/// the least and the greatest of the ten tenths of that part. Each part spans one second with its rows at equal
/// gaps, so a tenth holds a tenth of the rows: the wire's 500 hits stand below the volume's 1,000 reads, and the
/// volume's 400 writes below the wire's 800 fills.
#[test]
fn each_throughput_line_is_the_smaller_rate_with_the_least_and_greatest_tenth() {
    let (volume, wire) = fixture();
    let (verdict, taped) = (derive(&workload(), &volume, &wire), taped(3));
    let tenths = |section: &[usize], rows: u64| {
        let tenth = |at: u64| bytes(section, at * rows / 10, rows / 10) * 10;
        (0..10).map(tenth).collect::<Vec<u128>>()
    };
    let expected = [
        (
            "hit-throughput",
            bytes(&taped.saturation, 0, 500),
            tenths(&taped.saturation, 500),
        ),
        (
            "fill-throughput",
            bytes(&taped.load, 0, 400),
            tenths(&taped.load, 400),
        ),
    ];
    for (line, (name, value, tenths)) in verdict.lines()[5..].iter().zip(expected) {
        let (low, high) = (*tenths.iter().min().unwrap(), *tenths.iter().max().unwrap());
        assert_eq!(
            (line.name(), line.value(), line.low(), line.high()),
            (name, value, low, high)
        );
        assert!(low < value && value < high, "{name}: the tenths differ");
    }
    let bodies = workload().object_bytes().to_vec();
    let rates = |raw: &Raw, at: usize| rate(&raw.parts[at], &bodies, 1_000_000).unwrap()[0];
    assert_eq!(
        rates(&volume, 2),
        bytes(&taped.saturation, 0, 1000),
        "the volume's reads"
    );
    assert_eq!(
        rates(&wire, 4),
        bytes(&taped.load, 0, 800),
        "the wire's fills"
    );
    assert!(rates(&wire, 2) < rates(&volume, 2) && rates(&volume, 4) < rates(&wire, 4));
    assert_eq!(verdict.lines().len(), ROWS.len());
    let names: Vec<&str> = verdict.lines().iter().map(|line| line.name()).collect();
    assert_eq!(names, ROWS);
    let notes = [
        "volume: rows that are error count for no measure: open 0, read-1 0, read 0, write-1 0, write 0",
        "wire: rows that are lost count for no measure: open 0, hit-1 0, hit 0, fill-1 0, fill 0",
    ];
    assert_eq!(verdict.notes(), notes);
}

/// A row that is not `ok` counts for no line and is counted in its file's note: with every fill of the wire's
/// open part lost, the fill latency has no line and its note names the cause, and with the volume's first
/// read failed the large object's reads count one row fewer.
#[test]
fn a_row_that_is_not_ok_counts_for_no_line_and_is_counted_in_a_note() {
    let lost: String = samples(Which::Wire, 3)
        .lines()
        .enumerate()
        .map(|(at, line)| match at < 3002 {
            true => line.replace("\"fill\",0,\"ok\"", "\"fill\",0,\"lost\"") + "\n",
            false => format!("{line}\n"),
        })
        .collect();
    let wire = read(Which::Wire, &lost).unwrap();
    let volume = fixture().0;
    let verdict = derive(&workload(), &volume, &wire);
    let fills = latencies(&wire.parts[0], true, |_| true);
    assert_eq!(fills.len(), 789 - 193, "the fills of class 0 are lost");
    assert_eq!(
        verdict.lines().len(),
        7,
        "the other classes' fills still give a median"
    );
    assert!(
        verdict.notes()[1]
            .starts_with("wire: rows that are lost count for no measure: open 193, hit-1 0")
    );
    let all: String = samples(Which::Wire, 3).replace("\"ok\"", "\"lost\"");
    let none = read(Which::Wire, &all).unwrap();
    let verdict = derive(&workload(), &volume, &none);
    assert!(
        verdict.lines().is_empty(),
        "a wire with no counting row gives no line"
    );
    let notes = verdict.notes();
    assert_eq!(
        notes[0],
        "hit-latency-p50: the wire's open part holds no counting row"
    );
    assert_eq!(
        notes[5],
        "hit-throughput: a part at depth concurrency holds no counting row that ends in its saturation_s"
    );
    assert_eq!(notes.len(), ROWS.len() + 2);
    let few = [10u32, 20, 30];
    assert_eq!(
        (quantile(&few, P99), quantile(&[], P50)),
        (None, None),
        "three rows give no upper rank"
    );
    assert_eq!(
        (median(&few), median(&[7]), median(&[])),
        (Some(20), Some(7), None)
    );
    assert_eq!(
        quantile(&(1..=1000).collect::<Vec<u32>>(), P90).map(|[value, ..]| value),
        Some(900)
    );
}

/// A rate is taken over the part's first `saturation_s`, in which the part holds its depth: a row that ends at
/// or behind that span, in the part's drain, counts for no rate, and a part longer than the span keeps its rate.
#[test]
fn a_rate_counts_the_rows_that_end_inside_the_part_s_saturation_span() {
    let row = |end_us: u64, class: u8| Sample {
        end_us,
        latency_us: 1,
        class,
        above: false,
        ok: true,
    };
    let drained = Part {
        depth: 4,
        begin_us: 500,
        end_us: 2_000_500,
        samples: vec![
            row(500, 0),
            row(100_499, 1),
            row(100_500, 1),
            row(1_000_499, 3),
            row(1_000_500, 2),
            row(2_000_400, 2),
        ],
    };
    let bodies = [8192, 15_743, 241_011, 8076];
    let total = 8192 + 2 * 15_743 + 8076;
    assert_eq!(
        rate(&drained, &bodies, 1_000_000),
        Some([total, 0, 10 * 23_935]),
        "the first tenth holds the first two rows, and the rows of the large object end behind the span"
    );
    assert_eq!(rate(&drained, &bodies, 0), None, "a span of no length");
    let failed = Sample {
        ok: false,
        ..row(600, 0)
    };
    let none = Part {
        samples: vec![failed, row(1_000_500, 2)],
        ..drained
    };
    assert_eq!(
        rate(&none, &bodies, 1_000_000),
        None,
        "no counting row ends in the span"
    );
}
