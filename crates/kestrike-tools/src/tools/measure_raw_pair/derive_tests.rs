//! The derivation's cases on the fixture files: each of the seven lines equals the figure computed here by hand
//! from the fixture's own layout, with `low <= value <= high`.

use super::{ROWS, derive, latencies, median, quantile, rate};
use crate::measure::bounds::{P50, P90, P99};
use crate::tools::measure_raw_pair::raw::tests::{
    drained, read, read_for, samples, samples_for, taped, taped_for, workload, workload_for,
};
use crate::tools::measure_raw_pair::raw::{Part, Raw, Sample, Which};

fn fixture() -> (Raw, Raw) {
    let read = |which| read(which, &samples(which, 3)).expect("the fixture file reads");
    (read(Which::Volume), read(Which::Wire))
}

/// The value at `rank`, counted from 1, of the ascending latencies of the open part's reads or hits. Class `c`
/// holds `base + class_step * c + step * j` for `j` below its count, the counts by class are 472, 577, 690 and
/// 472, and a class's values all stand below the next class's.
fn mixed((base, class_step, step): (u64, u64, u64), rank: u64) -> u64 {
    let mut before = 0;
    for (class, count) in [472u64, 577, 690, 472].into_iter().enumerate() {
        if rank <= before + count {
            return base + class_step * class as u64 + step * (rank - before - 1);
        }
        before += count;
    }
    panic!("rank {rank} stands above the 2,211 rows");
}

/// The volume's reads last `1000 + 1000 * c + j`, the wire's hits `100 + 2000 * c + 2 * j`.
const READS: (u64, u64, u64) = (1000, 1000, 1);
const HITS: (u64, u64, u64) = (100, 2000, 2);

const LINES: [&str; 7] = [
    r#"MEASURE {"target": "io2.hit-latency-p50", "value": 7.268, "low": 7.221, "high": 7.315}"#,
    r#"MEASURE {"target": "io2.hit-latency-p90", "value": 8.462, "low": 8.434, "high": 8.490}"#,
    r#"MEASURE {"target": "io2.hit-latency-p99", "value": 8.661, "low": 8.651, "high": 8.671}"#,
    r#"MEASURE {"target": "io2.hit-latency-large-p99", "value": 8.471, "low": 8.465, "high": 8.476}"#,
    r#"MEASURE {"target": "io2.fill-latency-p99", "value": 15.569, "low": 15.562, "high": 15.574}"#,
    r#"MEASURE {"target": "io2.hit-throughput", "value": 48443568, "low": 42239240, "high": 56059680}"#,
    r#"MEASURE {"target": "io2.fill-throughput", "value": 31073886, "low": 22721330, "high": 41351490}"#,
];

/// The seven lines of the fixture files as the tool prints them.
pub(crate) fn printed() -> String {
    LINES.map(|line| format!("{line}\n")).concat()
}

/// NEAREST-RANK and DERIVED: the five latency lines. The volume's 2,211 reads have the nearest ranks 1,106,
/// 1,990 and 2,189 with the interval ranks (1,059, 1,153), (1,962, 2,018) and (2,179, 2,199); its 690 reads of
/// the large object the rank 684 with (678, 689); its 789 writes the rank 782 with (775, 787). The wire's
/// median is the value at rank 1,106 of its hits, at rank 345 of its 690 large hits and at rank 395 of its
/// fills. The two files differ in their steps, so the wire's quantile plus the volume's median gives other
/// figures: for p90, 6,600 + 3,056 against 4,250 + 4,212.
#[test]
fn each_latency_line_is_the_volume_s_quantile_plus_the_wire_s_median() {
    let (volume, wire) = fixture();
    let verdict = derive(&workload(), &volume, &wire);
    let hit_median = mixed(HITS, 1106);
    assert_eq!(hit_median, 4212, "the 57th hit of the large object");
    let (large_median, fill_median) = (4100 + 2 * 344, 5000 + 2 * 394);
    let read = |rank| mixed(READS, rank);
    let expected = [
        (ROWS[0], [read(1106), read(1059), read(1153)], hit_median),
        (ROWS[1], [read(1990), read(1962), read(2018)], hit_median),
        (ROWS[2], [read(2189), read(2179), read(2199)], hit_median),
        (ROWS[3], [3000 + 683, 3000 + 677, 3000 + 688], large_median),
        (ROWS[4], [9000 + 781, 9000 + 774, 9000 + 786], fill_median),
    ];
    assert_eq!(verdict.lines().len(), 7);
    for (line, (name, device, transport)) in verdict.lines().iter().zip(expected) {
        let figures = (line.name(), line.value(), line.low(), line.high());
        let [value, low, high] = device.map(|micros| u128::from(micros + transport));
        assert_eq!(figures, (name, value, low, high));
        assert!(low <= value && value <= high, "{name}");
    }
    assert_eq!((read(1106), read(1990), read(2189)), (3056, 4250, 4449));
    assert_eq!(
        (mixed(HITS, 1990) + read(1106), read(1990) + hit_median),
        (9656, 8462),
        "the mirror image of the p90 line against the line"
    );
    assert_eq!(verdict.text(), printed());
}

/// The body bytes of the rows `first..first + count` of a rate part over `section`, which the rows cycle through.
fn bytes(section: &[usize], first: u64, count: u64) -> u128 {
    let bodies = [8192u128, 15_743, 241_011, 8076];
    (first..first + count)
        .map(|k| bodies[section[k as usize % section.len()]])
        .sum()
}

/// DERIVED: a throughput line is the smaller of the volume's and the wire's body bytes a second at depth 4, with
/// the least and the greatest of the ten tenths of that part's span. Each part spans one second with its rows at
/// equal gaps, so a tenth holds a tenth of the rows: the wire's 500 hits stand below the volume's 1,000 reads,
/// and the volume's 400 writes below the wire's 800 fills.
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
        let figures = (line.name(), line.value(), line.low(), line.high());
        assert_eq!(figures, (name, value, low, high));
        assert!(low < value && value < high, "{name}: the tenths differ");
    }
    let bodies = workload().object_bytes().to_vec();
    let rates = |raw: &Raw, above: bool| rate(raw.rate(above), &bodies, 1_000_000).unwrap()[0];
    assert_eq!(rates(&volume, false), bytes(&taped.saturation, 0, 1000));
    assert_eq!(rates(&wire, true), bytes(&taped.load, 0, 800));
    assert!(rates(&wire, false) < rates(&volume, false), "the hits");
    assert!(rates(&volume, true) < rates(&wire, true), "the fills");
    let names: Vec<&str> = verdict.lines().iter().map(|line| line.name()).collect();
    assert_eq!(names, ROWS);
    let notes = [
        "volume: rows that are error count for no measure: open 0, read-1 0, read 0, write-1 0, write 0",
        "wire: rows that are lost count for no measure: open 0, hit-1 0, hit 0, fill-1 0, fill 0",
    ];
    assert_eq!(verdict.notes(), notes);
}

/// A rate is a figure a second: for the workload whose rate parts span two seconds, the same rows over twice the
/// span give half the bytes a second, on each line and in each tenth.
#[test]
fn a_rate_is_taken_a_second_over_the_workload_s_saturation_span() {
    let two = workload_for(2);
    let taken = |which| read_for(which, &samples_for(which, 3, 2), &two).unwrap();
    let verdict = derive(&two, &taken(Which::Volume), &taken(Which::Wire));
    let taped = taped_for(3, 2);
    let expected = [
        ("hit-throughput", bytes(&taped.saturation, 0, 500) / 2),
        ("fill-throughput", bytes(&taped.load, 0, 400) / 2),
    ];
    for (line, (name, value)) in verdict.lines()[5..].iter().zip(expected) {
        assert_eq!((line.name(), line.value()), (name, value));
        assert!(line.low() < value && value < line.high(), "{name}");
    }
    let first_tenth = bytes(&taped.saturation, 0, 50) * 10 / 2;
    let hits = rate(
        taken(Which::Wire).rate(false),
        two.object_bytes(),
        2_000_000,
    )
    .unwrap();
    assert!(hits[1] <= first_tenth && first_tenth <= hits[2]);
    assert_eq!(verdict.lines().len(), 7);
}

/// A rate part that drains behind its span, as a real part does, gives the lines of the part that closes at its
/// span's end: the volume's last part holds one write more, which ends 200 milliseconds behind the part's
/// second, and closes at 1.25 seconds. The span of a rate is the workload's `saturation_s`, whatever the part's
/// own length.
#[test]
fn a_part_that_drains_behind_its_span_gives_the_same_lines() {
    let volume = read(Which::Volume, &drained(1, 200_001, 10_271_040)).unwrap();
    let part = volume.rate(true);
    assert_eq!(part.end_us - part.begin_us, 1_250_000);
    let verdict = derive(&workload(), &volume, &fixture().1);
    assert_eq!(verdict.text(), printed());
}

/// A row that is not `ok` counts for no line and is counted in its file's note. With the wire's fills of class 0
/// lost the other fills still give a median; with every fill of its open part lost the fill latency has no line
/// and a note names the cause; with one read of the large object failed on the volume, the large object's reads
/// count one row fewer; and with every wire row lost no line is left.
#[test]
fn a_row_that_is_not_ok_counts_for_no_line_and_is_counted_in_a_note() {
    let volume = fixture().0;
    let lost = |from: &str, to: &str| {
        let text: String = samples(Which::Wire, 3)
            .lines()
            .enumerate()
            .map(|(at, line)| match at < 3002 {
                true => line.replace(from, to) + "\n",
                false => format!("{line}\n"),
            })
            .collect();
        read(Which::Wire, &text).unwrap()
    };
    let some = lost("\"fill\",0,\"ok\"", "\"fill\",0,\"lost\"");
    let verdict = derive(&workload(), &volume, &some);
    assert_eq!(latencies(some.open(), true, |_| true).len(), 789 - 193);
    assert_eq!(verdict.lines().len(), 7, "the other classes' fills");
    let note = "wire: rows that are lost count for no measure: open 193, hit-1 0";
    assert!(verdict.notes()[1].starts_with(note));
    let fills: String = samples(Which::Wire, 3)
        .lines()
        .enumerate()
        .map(|(at, line)| match at < 3002 && line.contains("\"fill\"") {
            true => line.replace("\"ok\"", "\"lost\"") + "\n",
            false => format!("{line}\n"),
        })
        .collect();
    let verdict = derive(&workload(), &volume, &read(Which::Wire, &fills).unwrap());
    let names: Vec<&str> = verdict.lines().iter().map(|line| line.name()).collect();
    assert_eq!(
        names,
        [ROWS[0], ROWS[1], ROWS[2], ROWS[3], ROWS[5], ROWS[6]]
    );
    assert_eq!(
        verdict.notes()[0],
        "fill-latency-p99: the wire's open part holds no counting row"
    );
    assert!(verdict.notes()[2].contains("open 789, hit-1 0"));
    let large = "[17000,17002,20000,\"read\",2,\"ok\"]";
    let text = samples(Which::Volume, 3);
    assert_eq!(
        text.lines().nth(10),
        Some(large),
        "the first read of the large object"
    );
    let failed = text.replacen(large, &large.replace("\"ok\"", "\"error\""), 1);
    let failed = read(Which::Volume, &failed).unwrap();
    let larges = |sample: &Sample| sample.class == 2;
    assert_eq!(latencies(failed.open(), false, larges).len(), 689);
    let verdict = derive(&workload(), &failed, &fixture().1);
    assert_eq!(verdict.lines().len(), 7);
    let note = "volume: rows that are error count for no measure: open 1, read-1 0";
    assert!(verdict.notes()[0].starts_with(note));
    let all: String = samples(Which::Wire, 3).replace("\"ok\"", "\"lost\"");
    let verdict = derive(&workload(), &volume, &read(Which::Wire, &all).unwrap());
    assert!(verdict.lines().is_empty(), "a wire with no counting row");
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
    assert_eq!(
        notes[8],
        "wire: rows that are lost count for no measure: open 3000, hit-1 250, hit 500, fill-1 250, fill 800"
    );
    let few: String = samples(Which::Volume, 3)
        .lines()
        .enumerate()
        .map(|(at, line)| match (5..3002).contains(&at) {
            true => line.replace("\"ok\"", "\"error\"") + "\n",
            false => format!("{line}\n"),
        })
        .collect();
    let verdict = derive(
        &workload(),
        &read(Which::Volume, &few).unwrap(),
        &fixture().1,
    );
    assert_eq!(
        verdict.notes()[0],
        "hit-latency-p50: the volume's open part holds too few counting rows for a value with its 95 percent ranks"
    );
    let three = [10u32, 20, 30];
    assert_eq!(
        (quantile(&three, P99), quantile(&[], P50)),
        (None, None),
        "three rows give no upper rank"
    );
    assert_eq!(
        (median(&three), median(&[7]), median(&[])),
        (Some(20), Some(7), None)
    );
    let thousand: Vec<u32> = (1..=1000).collect();
    assert_eq!(quantile(&thousand, P90).map(|[value, ..]| value), Some(900));
}

/// A rate is taken over the part's first `saturation_s`, in which the part holds its depth: a row that ends at
/// or behind that span, in the part's drain, counts for no rate, and a part longer than the span keeps its rate.
/// Over a span of two seconds the same rows give the bytes of all six over two seconds.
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
    assert_eq!(
        rate(&drained, &bodies, 2_000_000),
        Some([264_888, 0, 1_205_055]),
        "529,776 bytes in two seconds, and the large object's 241,011 bytes in a tenth of 0.2 seconds"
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
