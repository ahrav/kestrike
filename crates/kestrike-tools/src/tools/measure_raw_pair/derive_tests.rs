//! The derivation's cases on the fixture files: each of the seven lines equals the figure computed here by hand
//! from the fixture's own layout, with `low <= value <= high`.

use super::{
    ROWS, Roomless, kept, large, latencies, lost_slots, occupancy, occupied_slots, over_bound,
    quantile, ranked, rate, sized, slower, stands, started,
};
use crate::heap::limited;
use crate::measure::bounds::{self, P50, P90, P99, Quantile};
use crate::measure::judge::{Line, Verdict};
use crate::measure::sha256;
use crate::measure::workload::Workload;
use crate::tools::measure_raw_pair::allowance::Given;
use crate::tools::measure_raw_pair::allowance::tests::given;
use crate::tools::measure_raw_pair::raw::tests::{
    BEGIN_US, WORKLOAD, armed, drained, part, part_of, plan_text, read, read_for, sample, samples,
    samples_at, samples_for, stamped, tape_sha256, taped, taped_for, with_part, workload,
    workload_at, workload_for,
};
use crate::tools::measure_raw_pair::raw::{LOST_US, Part, Raw, Which};

/// The lines under the four values the cases pass: no part of a fixture file holds a figure near the caps
/// those values give, so each fixture line prints the figure its rows give.
pub(crate) fn derive(workload: &Workload, volume: &Raw, wire: &Raw) -> Verdict {
    let verdict = super::derive(workload, volume, wire, &given());
    verdict.expect("the lists of the rows' figures find memory")
}

fn fixture() -> (Raw, Raw) {
    let read = |which| read(which, &samples(which, 3)).expect("the fixture file reads");
    (read(Which::Volume), read(Which::Wire))
}

/// The lines of a fixture file, counted from 0, that hold the open part's 3,000 rows.
pub(crate) const OPEN_ROWS: std::ops::Range<usize> = 2..3002;

/// One line of a fixture file with `us` added to each of its stamps: the three of a row, or the begin or the
/// end of a part's opening or closing line.
fn later(line: &str, us: u64) -> String {
    let moved = |stamp: &str| us + stamp.parse::<u64>().expect("a stamp");
    match line.strip_prefix('[') {
        Some(row) => {
            let fields: Vec<&str> = row.splitn(4, ',').collect();
            let [intended, start, end] = [0, 1, 2].map(|at| moved(fields[at]));
            format!("[{intended},{start},{end},{}", fields[3])
        }
        None => {
            let (head, stamp, behind) = stamped(line);
            format!("{head}:{}{behind}", us + stamp)
        }
    }
}

/// The latency of a row of a fixture file, from its intended send to its end.
pub(crate) fn lasting(line: &str) -> u64 {
    let stamps: Vec<&str> = line.trim_start_matches('[').splitn(4, ',').collect();
    let stamp = |at: usize| stamps[at].parse::<u64>().expect("a stamp");
    stamp(2) - stamp(0)
}

/// The fixture file of `which` whose last open row starts `wait_us` later than the fixture's and lasts as long
/// from its start, and whose open part closes, and every part behind it stands, that much later.
pub(crate) fn waited(which: Which, wait_us: u64) -> String {
    let rewritten = |(at, line): (usize, &str)| match at + 1 {
        behind if behind > OPEN_ROWS.end => later(line, wait_us) + "\n",
        last if last == OPEN_ROWS.end => {
            let fields: Vec<&str> = line.trim_start_matches('[').splitn(4, ',').collect();
            let [start, end] = [1, 2].map(|at| wait_us + fields[at].parse::<u64>().unwrap());
            format!("[{},{start},{end},{}\n", fields[0], fields[3])
        }
        _ => format!("{line}\n"),
    };
    let text = samples(which, 3);
    text.lines().enumerate().map(rewritten).collect()
}

/// The volume's fixture file of seed 3 with each row of its open part failed that `fails` takes by its place
/// among the part's rows, counted from 0, and by its text.
pub(crate) fn failed(fails: impl Fn(usize, &str) -> bool) -> String {
    let rewritten = |(at, line): (usize, &str)| match at.checked_sub(OPEN_ROWS.start) {
        Some(row) if OPEN_ROWS.contains(&at) && fails(row, line) => {
            line.replace("\"ok\"", "\"error\"") + "\n"
        }
        _ => format!("{line}\n"),
    };
    let text = samples(Which::Volume, 3);
    text.lines().enumerate().map(rewritten).collect()
}

/// The wire's fixture file of seed 3 with each row of its open part that `loses` takes by its text lost. A lost
/// row ends a second behind its start, the wire's rule of a lost exchange, so the open part closes a second
/// later than the fixture's, and every part behind it stands a second later.
pub(crate) fn lost(loses: impl Fn(&str) -> bool) -> String {
    let rewritten = |(at, line): (usize, &str)| {
        if OPEN_ROWS.contains(&at) && loses(line) {
            let fields: Vec<&str> = line.split(',').collect();
            let end = LOST_US + fields[1].parse::<u64>().expect("a row's start");
            let [intended, start, op, class] = [0, 1, 3, 4].map(|at| fields[at]);
            format!("{intended},{start},{end},{op},{class},\"lost\"]\n")
        } else if at >= OPEN_ROWS.end {
            later(line, LOST_US) + "\n"
        } else {
            format!("{line}\n")
        }
    };
    let text = samples(Which::Wire, 3);
    text.lines().enumerate().map(rewritten).collect()
}

/// The fixture file of `which` and seed 3 for the workload of the depth `depth`, whose part `name` at that depth
/// holds its first `depth` rows alone, the part's depth of rows: each started at the part's begin, ended
/// `lasting_us` behind it and of the outcome `outcome`.
fn in_flight(which: Which, name: &str, depth: u64, (lasting_us, outcome): (u64, &str)) -> String {
    let text = samples_at(which, 3, (depth, 1));
    let (at, closed, begin) = part_of(&text, name, depth);
    let rewritten = |(index, line): (usize, &str)| match index.checked_sub(at + 1) {
        Some(row) if (row as u64) < depth => {
            let fields: Vec<&str> = line.split(',').collect();
            let (end, op, class) = (begin + lasting_us, fields[3], fields[4]);
            Some(format!(
                "[{begin},{begin},{end},{op},{class},\"{outcome}\"]\n"
            ))
        }
        Some(_) if index < closed => None,
        _ => Some(format!("{line}\n")),
    };
    text.lines().enumerate().filter_map(rewritten).collect()
}

/// The wire's fixture file of seed 3 whose part `hit`, at depth 4, holds four rows alone, each lost: started at
/// the part's begin and ended a second behind it, at the part's end. The four rows are the part's depth.
pub(crate) fn hit_part_lost() -> String {
    in_flight(Which::Wire, "hit", 4, (LOST_US, "lost"))
}

/// The fixture file of `which` and seed 3 with the first row of its part `name`, at depth 4, ended otherwise:
/// the volume's row failed with its stamps as they stand, and the wire's lost, which started at the part's begin
/// and ends a second behind it, at the part's end.
fn first_failed(which: Which, name: &str) -> String {
    let text = samples(which, 3);
    let at = part_of(&text, name, 4).0 + 1;
    let rewritten = |(index, line): (usize, &str)| match (index == at, which) {
        (false, _) => format!("{line}\n"),
        (true, Which::Volume) => line.replace("\"ok\"", "\"error\"") + "\n",
        (true, Which::Wire) => {
            let fields: Vec<&str> = line.split(',').collect();
            let end = LOST_US + fields[1].parse::<u64>().expect("a row's start");
            let [intended, start, op, class] = [0, 1, 3, 4].map(|at| fields[at]);
            format!("{intended},{start},{end},{op},{class},\"lost\"]\n")
        }
    };
    text.lines().enumerate().map(rewritten).collect()
}

/// The body sizes of the fixture workload's four classes.
const BODIES: [u64; 4] = [8192, 15_743, 241_011, 8076];

/// The words of a throughput line's note where the part `part` of the file `file` does not hold the bound by
/// record size: for each record size, how many of the rows that started inside the part's span ended
/// otherwise, and how many started there. The fixture's four classes hold four body sizes, so `counts` are
/// those of its classes.
fn unheld(file: &str, part: &str, counts: [[usize; 2]; 4]) -> String {
    let by_size = [0, 1, 2, 3].map(|class| {
        let [ended, started] = counts[class];
        format!("{} bytes: {ended} of {started}", BODIES[class])
    });
    format!(
        "of the rows the {file}'s part {part} started inside its saturation_s, by record size, {} ended \
         otherwise, where a record size of positive weight holds no such row or more than one in a thousand \
         of a record size's ended otherwise",
        by_size.join(", ")
    )
}

/// The words of a throughput line's note where the lost exchanges of the wire's part `part` held `held`
/// microseconds of its `slots` of slot time, above the twentieth of them that a line allows.
fn overheld(part: &str, held: u64, slots: u64) -> String {
    format!(
        "the lost exchanges of the wire's part {part} held {held} microseconds of its slot time inside its \
         saturation_s, above the {} allowed of {slots}",
        slots / 20
    )
}

/// The rows of each class among the first `rows` rows of a rate part over `section`, which the rows cycle
/// through, each with no row that ended otherwise.
fn by_class(section: &[usize], rows: usize) -> [[usize; 2]; 4] {
    let mut counts = [[0; 2]; 4];
    for k in 0..rows {
        counts[section[k % section.len()]][1] += 1;
    }
    counts
}

/// The reads and the hits of the open part by class.
pub(crate) const COUNTS: [u64; 4] = [472, 577, 690, 472];

/// The wire's median of its hits of `class`, which last `100 + 2000 * class + 2 * j` for `j` below the class's
/// count: the value at the nearest rank of one half.
pub(crate) fn hit_median(class: usize) -> u64 {
    100 + 2000 * class as u64 + 2 * (COUNTS[class].div_ceil(2) - 1)
}

/// The sum at `rank`, counted from 1, of the ascending sums of the volume's reads, of which `counts` count by
/// class: a read of class `c` lasts `1000 + 1000 * c + j` for `j` below the class's count and adds the wire's
/// median of the hits of its class, and a class's sums all stand below the next class's.
fn summed_of(counts: [u64; 4], rank: u64) -> u64 {
    let mut before = 0;
    for (class, count) in counts.into_iter().enumerate() {
        if rank <= before + count {
            return 1000 + 1000 * class as u64 + (rank - before - 1) + hit_median(class);
        }
        before += count;
    }
    panic!("rank {rank} stands above the reads");
}

/// [`summed_of`] for the fixture's 2,211 reads.
fn summed(rank: u64) -> u64 {
    summed_of(COUNTS, rank)
}

/// The classes of the open part's writes, in the tape's order.
fn written() -> Vec<usize> {
    let open = taped(3).open;
    open.iter().filter(|row| row.1).map(|row| row.2).collect()
}

/// The index `j` of the write or fill `k` of the open part, counted from 0 in the tape's order, on both files:
/// the write lasts `9000 + j` and the fill `5000 + 2 * j`.
fn index(k: usize) -> u64 {
    (k * 7 % 789) as u64
}

/// The nearest ranks of one half, nine tenths and 99 hundredths of `n` rows, counted from 1.
pub(crate) fn nearest(n: u64) -> [u64; 3] {
    [n.div_ceil(2), (9 * n).div_ceil(10), (99 * n).div_ceil(100)]
}

/// The count of each class's writes or fills of the open part with their median, p90 and p99, where the row
/// `k` of the operation lasts `base + step * index(k)`: the values at the nearest ranks of the class's rows.
pub(crate) fn above_figures(base: u64, step: u64) -> [(u64, [u64; 3]); 4] {
    let mut rows = [const { Vec::new() }; 4];
    for (k, class) in written().into_iter().enumerate() {
        rows[class].push(base + step * index(k));
    }
    rows.map(|mut sorted| {
        sorted.sort_unstable();
        let count = sorted.len() as u64;
        (count, nearest(count).map(|rank| sorted[rank as usize - 1]))
    })
}

/// The count and the median of the wire's fills of each class, which last `5000 + 2 * index(k)`.
pub(crate) fn fill_medians() -> [(u64, u64); 4] {
    above_figures(5000, 2).map(|(count, [median, ..])| (count, median))
}

/// The sums at the ranks 782, 775 and 787 of the ascending sums of the volume's 789 writes, each write's latency
/// plus the median of the fills of its class.
fn fills_summed() -> [u64; 3] {
    let medians = fill_medians();
    let kept = written().into_iter().enumerate();
    let mut sums: Vec<u64> = kept
        .map(|(k, class)| 9000 + index(k) + medians[class].1)
        .collect();
    sums.sort_unstable();
    [782, 775, 787].map(|rank: usize| sums[rank - 1])
}

const LINES: [&str; 7] = [
    r#"MEASURE {"target": "io2.hit-latency-p50", "value": 7.844, "low": 7.797, "high": 7.891}"#,
    r#"MEASURE {"target": "io2.hit-latency-p90", "value": 10.820, "low": 10.792, "high": 10.848}"#,
    r#"MEASURE {"target": "io2.hit-latency-p99", "value": 11.019, "low": 11.009, "high": 11.029}"#,
    r#"MEASURE {"target": "io2.hit-latency-large-p99", "value": 8.471, "low": 8.465, "high": 8.476}"#,
    r#"MEASURE {"target": "io2.fill-latency-p99", "value": 15.616, "low": 15.594, "high": 15.624}"#,
    r#"MEASURE {"target": "io2.hit-throughput", "value": 48443568, "low": 42239240, "high": 56059680}"#,
    r#"MEASURE {"target": "io2.fill-throughput", "value": 31073886, "low": 22721330, "high": 41351490}"#,
];

/// The seven lines that the derivation gives of the fixture files, each with its line feed.
pub(crate) fn printed() -> String {
    LINES.map(|line| format!("{line}\n")).concat()
}

/// NEAREST-RANK and DERIVED: the five latency lines, each a quantile of the sums of a volume row's latency and
/// the wire's median of the row's operation and class. The volume's 2,211 reads have the nearest ranks 1,106,
/// 1,990 and 2,189 with the interval ranks (1,059, 1,153), (1,962, 2,018) and (2,179, 2,199); its 690 reads of
/// the large object the rank 684 with (678, 689); its 789 writes the rank 782 with (775, 787). The hits' medians
/// by class are 570, 2,676, 4,788 and 6,570 microseconds, so the p90 and the p99 fall among the reads of the
/// last class with its own median: one median over the mix, 4,212, would give 4,250 + 4,212 for the p90
/// against 4,250 + 6,570. The large object is one class, so its line is its reads' p99 plus its hits' median.
/// The two files differ in their steps, so the wire's rows with the volume's medians give other figures.
#[test]
fn each_latency_line_is_a_quantile_of_the_volume_s_rows_plus_the_wire_s_median_of_their_class() {
    let (volume, wire) = fixture();
    let verdict = derive(&workload(), &volume, &wire);
    assert_eq!([0, 1, 2, 3].map(hit_median), [570, 2676, 4788, 6570]);
    let large_median = hit_median(2);
    let fills = fills_summed();
    let expected = [
        (ROWS[0], [summed(1106), summed(1059), summed(1153)]),
        (ROWS[1], [summed(1990), summed(1962), summed(2018)]),
        (ROWS[2], [summed(2189), summed(2179), summed(2199)]),
        (ROWS[3], [3683, 3677, 3688].map(|read| read + large_median)),
        (ROWS[4], fills),
    ];
    assert_eq!(verdict.lines().len(), 7);
    for (line, (name, sums)) in verdict.lines().iter().zip(expected) {
        let figures = (line.name(), line.value(), line.low(), line.high());
        let [value, low, high] = sums.map(u128::from);
        assert_eq!(figures, (name, value, low, high));
        assert!(low <= value && value <= high, "{name}");
    }
    assert_eq!(
        [summed(1106), summed(1990), summed(2189)],
        [7844, 10_820, 11_019],
        "the read at the rank plus the median of the hits of its class: 3,056 + 4,788, 4,250 + 6,570 and \
         4,449 + 6,570"
    );
    assert_eq!(
        fill_medians(),
        [(193, 5774), (202, 5796), (193, 5736), (201, 5844)],
        "the fills' medians by class, against 5,788 over the mix"
    );
    assert_eq!(
        fills,
        [15_616, 15_594, 15_624],
        "one median over the mix would give 9,781 + 5,788"
    );
    let mix_median = 4212;
    assert_ne!(summed(1990), 4250 + mix_median, "one median over the mix");
    let mirrored = 6100 + 2 * 250 + 4000 + 235;
    assert_eq!(
        (mirrored, summed(1990)),
        (10_835, 10_820),
        "the p90 of the wire's hits plus the volume's medians against the line"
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
/// the least and the greatest of the ten tenths of that part's span. Each part spans one second, the wire's
/// with its rows at equal gaps and the volume's with its batches of four rows at equal gaps, so a tenth holds
/// a tenth of the rows: the wire's 500 hits stand below the volume's 1,000 reads,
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
    let rates = |raw: &Raw, above: bool| rate(raw.rate(above), &bodies, 1_000_000).unwrap().0;
    assert_eq!(rates(&volume, false), bytes(&taped.saturation, 0, 1000));
    assert_eq!(rates(&wire, true), bytes(&taped.load, 0, 800));
    assert!(rates(&wire, false) < rates(&volume, false), "the hits");
    assert!(rates(&volume, true) < rates(&wire, true), "the fills");
    let selected = |part: &Part, above: bool| latencies(part, above, |_| true).unwrap().len();
    assert_eq!(
        [true, false].map(|above| selected(volume.rate(true), above)),
        [400, 0],
        "a rate part's writes carry keys of the population and are its one operation"
    );
    assert_eq!(
        [
            selected(&wire.parts()[1], false),
            selected(&wire.parts()[3], true)
        ],
        [250, 250],
        "the hits and the fills at depth 1"
    );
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
    let (volume, wire) = (taken(Which::Volume), taken(Which::Wire));
    let verdict = derive(&two, &volume, &wire);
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
    let (halved, hits) = rate(wire.rate(false), two.object_bytes(), 2_000_000).unwrap();
    assert_eq!(
        (halved, hits[0]),
        (bytes(&taped.saturation, 0, 500), expected[0].1),
        "the bytes counted and their rate a second"
    );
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
    assert_eq!(part.end_us() - part.begin_us(), 1_250_000);
    let verdict = derive(&workload(), &volume, &fixture().1);
    assert_eq!(verdict.text(), printed());
}

/// The names of a verdict's lines and its lines' three figures.
fn figures(verdict: &Verdict) -> Vec<(&'static str, [u128; 3])> {
    let figures = |line: &Line| (line.name(), [line.value(), line.low(), line.high()]);
    verdict.lines().iter().map(figures).collect()
}

/// The nearest rank of `q` among `n` rows with the two ranks of its 95 percent interval, as the measure module
/// gives them.
fn ranks_of(n: u64, q: Quantile) -> [u64; 3] {
    let ranks = bounds::ranks(n, q);
    let both = (ranks.low(), ranks.high());
    let (Some(low), Some(high)) = both else {
        panic!("{n} rows give both ranks");
    };
    [q.nearest_rank(n), low, high]
}

/// The words of a line's note where more than one in a thousand of the rows it reads on a side ended
/// otherwise: of the volume's rows `failed` of `read`, of the wire's `lost` of `sent`.
fn ended((failed, read): (u64, u64), (lost, sent): (u64, u64), ops: [&str; 2]) -> String {
    let [device, transport] = ops;
    format!(
        "{failed} of the volume's {read} {device} rows and {lost} of the wire's {sent} {transport} rows ended \
         otherwise, more than one in a thousand on a side"
    )
}

/// A lost row of the wire counts for no median, and a latency line stands where at most one in a thousand of
/// the hits or fills it reads were lost. With the two slowest hits of the last class lost, 2 of 2,211, that
/// class's median is the one of its 470 hits left, 6,568 against 6,570: the p90 and the p99, which fall among
/// the reads of that class, stand 2 lower and the p50 stays. With a third lost, 3 of 2,211, none of the three
/// hit quantiles is printed, and a note names both counts of each side; the large object's line, none of whose
/// hits is lost, stands. With the fills of class 0 lost, the fill line has no transport for that class and
/// more than one in a thousand of its fills lost, and its note names both; with every row of the open part
/// lost no latency line is left; and with the four rows of the part at depth 4 lost the hit throughput has no
/// line, by the bound by class and by the slot time the four held, all of the part's.
#[test]
fn a_lost_row_of_the_wire_counts_for_no_median_and_one_in_a_thousand_keeps_the_line() {
    let (volume, whole) = fixture();
    let whole = figures(&derive(&workload(), &volume, &whole));
    let derived = |text: String| derive(&workload(), &volume, &read(Which::Wire, &text).unwrap());
    let slowest = |us: u64| move |line: &str| line.contains("\"hit\",3,") && lasting(line) >= us;
    let verdict = derived(lost(slowest(7040)));
    let lower = |ranks: [u64; 3]| ranks.map(|rank| u128::from(summed(rank) - 2));
    assert_eq!(
        figures(&verdict)[..3],
        [
            whole[0],
            (ROWS[1], lower([1990, 1962, 2018])),
            (ROWS[2], lower([2189, 2179, 2199])),
        ]
    );
    assert_eq!(lower([1990, 1962, 2018]), [10_818, 10_790, 10_846]);
    assert_eq!(figures(&verdict)[3..], whole[3..]);
    let note = "wire: rows that are lost count for no measure: open 2, hit-1 0";
    assert!(verdict.notes()[1].starts_with(note));
    assert_eq!(verdict.notes().len(), 2);
    let verdict = derived(lost(slowest(7038)));
    assert_eq!(figures(&verdict), whole[3..], "three of 2,211 hits lost");
    let over = ended((0, 2211), (3, 2211), ["read", "hit"]);
    let named = ["p50", "p90", "p99"].map(|row| format!("hit-latency-{row}: no line: {over}"));
    assert_eq!(verdict.notes()[..3], named);
    assert_eq!(verdict.notes().len(), 5);
    let verdict = derived(lost(|line| line.contains("\"fill\",0,")));
    let six = [&whole[..4], &whole[5..]].concat();
    assert_eq!(
        figures(&verdict),
        six,
        "no fill line over the writes of the other classes"
    );
    let bare = |class: usize, writes: u64| {
        format!(
            "class {class} holds {writes} counting write rows on the volume and 0 counting fill rows on the \
             wire"
        )
    };
    let fills = ["write", "fill"];
    let over = ended((0, 789), (193, 789), fills);
    assert_eq!(
        verdict.notes()[0],
        format!("fill-latency-p99: no line: {}; {over}", bare(0, 193))
    );
    let note = "wire: rows that are lost count for no measure: open 193, hit-1 0";
    assert!(verdict.notes()[2].starts_with(note));
    assert_eq!(verdict.notes().len(), 3);
    let verdict = derived(lost(|line| line.contains("\"fill\"")));
    assert_eq!(figures(&verdict), six);
    let classes = fill_medians().map(|(writes, _)| writes);
    let classes: Vec<String> = (0..4).map(|class| bare(class, classes[class])).collect();
    let over = ended((0, 789), (789, 789), fills);
    assert_eq!(
        verdict.notes()[0],
        format!("fill-latency-p99: no line: {}; {over}", classes.join("; "))
    );
    assert!(verdict.notes()[2].contains("open 789, hit-1 0"));
    let verdict = derived(lost(|_| true));
    assert_eq!(figures(&verdict), whole[5..]);
    let notes = verdict.notes();
    let over = ended((0, 690), (690, 690), ["read", "hit"]);
    assert_eq!(
        notes[3],
        format!(
            "hit-latency-large-p99: no line: class 2 holds 690 counting read rows on the volume and 0 \
             counting hit rows on the wire; {over}"
        )
    );
    assert!(notes[0].starts_with("hit-latency-p50: no line: class 0 holds 472 counting read rows"));
    assert_eq!(notes.len(), 5 + 2);
    assert_eq!(
        notes[6],
        "wire: rows that are lost count for no measure: open 3000, hit-1 0, hit 0, fill-1 0, fill 0"
    );
    let verdict = derived(hit_part_lost());
    let names: Vec<&str> = verdict.lines().iter().map(|line| line.name()).collect();
    assert_eq!(names, [&ROWS[..5], &ROWS[6..]].concat());
    assert_eq!(
        verdict.notes()[..3],
        [
            format!(
                "hit-throughput: no line: {}; {}",
                unheld("wire", "hit", [[1, 1], [1, 1], [0, 0], [2, 2]]),
                overheld("hit", 4_000_000, 4_000_000)
            )
            .as_str(),
            "volume: rows that are error count for no measure: open 0, read-1 0, read 0, write-1 0, write 0",
            "wire: rows that are lost count for no measure: open 0, hit-1 0, hit 4, fill-1 0, fill 0",
        ]
    );
}

/// A failed row of the volume gives no sum, and a latency line stands where at most one in a thousand of the
/// reads or writes it reads failed. With the two slowest reads of the last class failed, 2 of 2,211, the three
/// hit quantiles are those of the 2,209 reads left, at the nearest ranks 1,105, 1,989 and 2,187 with the
/// interval ranks the measure module gives for that count. With a third failed, 3 of 2,211, none of the three
/// is printed, and a note names both counts of each side. One failed write, 1 of 789, leaves the fill line
/// out, and the reads' lines stand. With every row but the first three failed no latency line is left.
#[test]
fn a_failed_row_of_the_volume_gives_no_sum_and_one_in_a_thousand_keeps_the_line() {
    let (whole, wire) = fixture();
    let whole = figures(&derive(&workload(), &whole, &wire));
    let derived = |text: String| derive(&workload(), &read(Which::Volume, &text).unwrap(), &wire);
    let slowest =
        |us: u64| move |_: usize, line: &str| line.contains("\"read\",3,") && lasting(line) >= us;
    let verdict = derived(failed(slowest(4470)));
    let left = |q: Quantile| {
        ranks_of(2209, q).map(|rank| u128::from(summed_of([472, 577, 690, 470], rank)))
    };
    assert_eq!(
        figures(&verdict)[..3],
        [
            (ROWS[0], left(P50)),
            (ROWS[1], left(P90)),
            (ROWS[2], left(P99)),
        ]
    );
    assert_eq!(
        [left(P50)[0], left(P90)[0], left(P99)[0]],
        [7843, 10_819, 11_017],
        "3,055 + 4,788, 4,249 + 6,570 and 4,447 + 6,570, against 7,844, 10,820 and 11,019"
    );
    assert_eq!(nearest(2209), [1105, 1989, 2187]);
    assert_eq!(figures(&verdict)[3..], whole[3..]);
    let note = "volume: rows that are error count for no measure: open 2, read-1 0";
    assert!(verdict.notes()[0].starts_with(note));
    assert_eq!(verdict.notes().len(), 2);
    let verdict = derived(failed(slowest(4469)));
    assert_eq!(figures(&verdict), whole[3..], "three of 2,211 reads failed");
    let over = ended((3, 2211), (0, 2211), ["read", "hit"]);
    let named = ["p50", "p90", "p99"].map(|row| format!("hit-latency-{row}: no line: {over}"));
    assert_eq!(verdict.notes()[..3], named);
    let first = taped(3).open.iter().position(|row| row.1);
    let first = first.expect("the first write of the open part");
    let verdict = derived(failed(|row, _| row == first));
    assert_eq!(figures(&verdict), [&whole[..4], &whole[5..]].concat());
    let over = ended((1, 789), (0, 789), ["write", "fill"]);
    assert_eq!(
        verdict.notes()[0],
        format!("fill-latency-p99: no line: {over}")
    );
    let verdict = derived(failed(|row, _| row >= 3));
    let kept = taped(3).open[..3].iter().filter(|row| !row.1).count() as u64;
    let over = ended((2211 - kept, 2211), (0, 2211), ["read", "hit"]);
    assert_eq!(
        verdict.notes()[0],
        format!("hit-latency-p50: no line: {over}"),
        "the reads among the three rows that are left"
    );
    assert_eq!(figures(&verdict), whole[5..]);
}

/// More than one in a thousand: one of a thousand operations is inside the bound and two are over it, one of
/// 999 is over it, and no operation read is inside it.
#[test]
fn the_bound_on_a_latency_line_is_one_operation_in_a_thousand() {
    let inside = [(0, 0), (0, 1), (1, 1000), (2, 2211), (33_554, 33_554_432)];
    let over = [
        (1, 999),
        (2, 1000),
        (2, 1999),
        (3, 2211),
        (1, 789),
        (1, 690),
    ];
    for (ended, read) in inside {
        assert!(!over_bound(ended, read), "{ended} of {read}");
    }
    for (ended, read) in over {
        assert!(over_bound(ended, read), "{ended} of {read}");
    }
}

/// A quantile needs a value at both ranks of its 95 percent interval, and a nearest rank needs one row: three
/// rows give no upper rank for a p99, and no row gives no value.
#[test]
fn a_quantile_needs_both_ranks_of_its_interval_and_a_nearest_rank_one_row() {
    let three = [10u64, 20, 30];
    assert_eq!(
        (quantile(&three, P99), quantile::<u64>(&[], P50)),
        (None, None),
        "three rows give no upper rank"
    );
    assert_eq!(
        (ranked(&three, P50), ranked(&three, P99), ranked(&[7], P50)),
        (Some(20), Some(30), Some(7))
    );
    assert_eq!(ranked::<u64>(&[], P50), None);
    let thousand: Vec<u64> = (1..=1000).collect();
    assert_eq!(quantile(&thousand, P90).map(|[value, ..]| value), Some(900));
}

/// A row that waited longer for its start than a `u32` of microseconds holds is read on both files, and its
/// latency counts with the wait: it is the greatest of its operation's, 2^32 + 1 microseconds longer than the
/// fixture's. The row is a read of one of the first two classes, whose sums stand below every rank a hit line
/// reads: with its sum the greatest, each of those ranks holds the next sum, a microsecond longer, and the
/// other four lines stand. Its hit stood above its class's median and stays above it.
#[test]
fn a_row_that_waited_more_than_an_hour_for_its_start_counts_with_its_wait() {
    let wait = u64::from(u32::MAX) + 2;
    let (_, above, class) = taped(3).open[2999];
    assert!(!above && class < 2, "the last open row");
    let read = |which| read(which, &waited(which, wait)).expect("the long wait is read");
    let (volume, wire) = (read(Which::Volume), read(Which::Wire));
    for (raw, which) in [(&volume, Which::Volume), (&wire, Which::Wire)] {
        let text = samples(which, 3);
        let fixture = lasting(text.lines().nth(3001).expect("the last open row"));
        let longest = latencies(raw.open(), above, |_| true).unwrap().pop();
        assert_eq!(longest, Some(fixture + wait), "{which:?}");
        assert!(fixture + wait > u64::from(u32::MAX));
    }
    let (whole, moved) = (fixture(), derive(&workload(), &volume, &wire));
    let whole = derive(&workload(), &whole.0, &whole.1);
    let (whole, moved) = (figures(&whole), figures(&moved));
    let next = |(name, sums): (&'static str, [u128; 3])| (name, sums.map(|sum| sum + 1));
    assert_eq!(moved[..3], [whole[0], whole[1], whole[2]].map(next));
    assert_eq!(moved[3..], whole[3..]);
}

/// A latency line is left out where a class with a counting row on the volume has no counting row of the
/// line's operation on the wire. With every hit of class 0 lost, the 472 reads of that class have no
/// transport: none of the three hit quantiles is printed over the 1,739 reads that remain, and one note for
/// each names the class, the operations and both counts. The large object's line, which counts its class
/// alone, the fill line and the throughput lines keep their figures. More than one in a thousand of the hits
/// the three lines read are lost as well, which each note names behind the class. Where the volume's reads of
/// that class all failed too, no class with a counting read lacks its transport, and the three lines are left
/// out by the failed and the lost rows alone.
#[test]
fn a_latency_line_is_left_out_where_a_class_with_rows_on_the_volume_has_no_transport() {
    let (volume, wire) = fixture();
    let whole = figures(&derive(&workload(), &volume, &wire));
    let text = lost(|line| line.contains("\"hit\",0,"));
    let lossy = read(Which::Wire, &text).unwrap();
    let verdict = derive(&workload(), &volume, &lossy);
    assert_eq!(figures(&verdict), whole[3..], "no hit quantile is printed");
    let over = ended((0, 2211), (472, 2211), ["read", "hit"]);
    let bare = format!(
        "no line: class 0 holds 472 counting read rows on the volume and 0 counting hit rows on the wire; \
         {over}"
    );
    assert_eq!(
        verdict.notes(),
        [
            format!("hit-latency-p50: {bare}"),
            format!("hit-latency-p90: {bare}"),
            format!("hit-latency-p99: {bare}"),
            format!(
                "volume: rows that are error count for no measure: {}",
                "open 0, read-1 0, read 0, write-1 0, write 0"
            ),
            format!(
                "wire: rows that are lost count for no measure: {}",
                "open 472, hit-1 0, hit 0, fill-1 0, fill 0"
            ),
        ]
    );
    let unread = failed(|_, line| line.contains("\"read\",0,"));
    let unread = read(Which::Volume, &unread).unwrap();
    let verdict = derive(&workload(), &unread, &lossy);
    assert_eq!(figures(&verdict), whole[3..]);
    let over = ended((472, 2211), (472, 2211), ["read", "hit"]);
    let named = ["p50", "p90", "p99"].map(|row| format!("hit-latency-{row}: no line: {over}"));
    assert_eq!(verdict.notes()[..3], named);
    assert_eq!(verdict.notes().len(), 5);
    let larges = lost(|line| line.contains("\"hit\",2,"));
    let verdict = derive(&workload(), &volume, &read(Which::Wire, &larges).unwrap());
    assert_eq!(
        figures(&verdict),
        whole[4..],
        "the large object's line and the three of the mix, which holds its class"
    );
}

/// A rate is taken over the part's first `saturation_s`, in which the part holds its depth: a row that ends at
/// or behind that span, in the part's drain, counts for no rate, and a part longer than the span keeps its rate.
/// Over a span of two seconds the same rows give the bytes of all six over two seconds. A failed row that ends
/// inside the span, beside rows that count, adds no byte to the rate or to its tenth.
#[test]
fn a_rate_counts_the_rows_that_end_inside_the_part_s_saturation_span() {
    let row = |end_us: u64, class: u8| sample(end_us, 1, class, false, true);
    let rows = vec![
        row(500, 0),
        row(100_499, 1),
        row(100_500, 1),
        row(1_000_499, 3),
        row(1_000_500, 2),
        row(2_000_400, 2),
    ];
    let drained = part("read", 4, (500, 2_000_500), rows);
    let bodies = [8192, 15_743, 241_011, 8076];
    let total = 8192 + 2 * 15_743 + 8076;
    assert_eq!(
        rate(&drained, &bodies, 1_000_000),
        Some((total, [total, 0, 10 * 23_935])),
        "the first tenth holds the first two rows, and the rows of the large object end behind the span"
    );
    assert_eq!(
        rate(&drained, &bodies, 2_000_000),
        Some((529_776, [264_888, 0, 1_205_055])),
        "529,776 bytes in two seconds, and the large object's 241,011 bytes in a tenth of 0.2 seconds"
    );
    assert_eq!(rate(&drained, &bodies, 0), None, "a span of no length");
    let failed = |class: u8| sample(600, 1, class, false, false);
    let span = (500, 2_000_500);
    let none = part("read", 4, span, vec![failed(0), row(1_000_500, 2)]);
    assert_eq!(
        rate(&none, &bodies, 1_000_000),
        None,
        "no counting row ends in the span"
    );
    let rows = vec![row(500, 0), failed(2), row(100_500, 1), row(900_000, 3)];
    let mixed = part("read", 4, span, rows);
    assert_eq!(
        rate(&mixed, &bodies, 1_000_000),
        Some((32_011, [32_011, 0, 157_430])),
        "the failed row of the large object, in the first tenth, counts no byte: 8,192 + 15,743 + 8,076"
    );
}

/// A throughput line takes its three figures from the part that counts fewer body bytes, also where the whole
/// bytes a second of the two parts are equal. Over 120 seconds the wire's ten hits of 8,076 bytes in one tenth
/// give 673 bytes a second with the tenths 0 and 6,730; the volume's nine such reads and one of 8,192 bytes,
/// one in each tenth, count 116 bytes more and give 673 as well, with the tenths 673 and 682. The line holds
/// the tenths of the part with fewer bytes, whichever file it stands in, and the volume's where both count the
/// same.
#[test]
fn a_throughput_line_takes_its_tenths_from_the_part_that_counts_fewer_bytes() {
    let bodies = [8192, 15_743, 241_011, 8076];
    let window = 120_000_000;
    let row = |end_us: u64, class: u8| sample(end_us, 1, class, false, true);
    let bunched = |name: &'static str| {
        let rows = (0..10).map(|k| row(1_000_000 + k, 3)).collect();
        part(name, 4, (0, window), rows)
    };
    let spread = |name: &'static str, first: u8| {
        let class = |k: u64| if k == 0 { first } else { 3 };
        let rows = (0..10).map(|k| row(k * 12_000_000 + 1, class(k)));
        part(name, 4, (0, window), rows.collect())
    };
    assert_eq!(
        rate(&bunched("hit"), &bodies, window),
        Some((80_760, [673, 0, 6730]))
    );
    assert_eq!(
        rate(&spread("read", 0), &bodies, window),
        Some((80_876, [673, 673, 682]))
    );
    assert_eq!(
        slower(&spread("read", 0), &bunched("hit"), &bodies, window),
        Some([673, 0, 6730]),
        "the wire counts 116 bytes fewer"
    );
    assert_eq!(
        slower(&bunched("read"), &spread("hit", 0), &bodies, window),
        Some([673, 0, 6730]),
        "the volume counts 116 bytes fewer"
    );
    assert_eq!(
        slower(&spread("read", 3), &bunched("hit"), &bodies, window),
        Some([673, 673, 673]),
        "both count 80,760 bytes, and the line is the volume's"
    );
    let empty = part("hit", 4, (0, window), Vec::new());
    assert_eq!(slower(&spread("read", 0), &empty, &bodies, window), None);
    assert_eq!(slower(&empty, &bunched("hit"), &bodies, window), None);
}

/// A throughput line stands on a part's counts by class where each class of positive weight holds a row and no
/// more than one in a thousand of the rows of one class ended otherwise. One of a class's thousand rows is
/// inside the bound and one of 999 over it, whatever the other classes hold: a failure in one class is not
/// spread over the rows of the mix. A class of positive weight with no row breaks the bound, and a class of no
/// weight with none holds it.
#[test]
fn the_bound_on_a_throughput_line_holds_class_by_class() {
    let weights = [3, 1, 0, 2];
    let held = [
        [[0, 5], [0, 1], [0, 0], [0, 9]],
        [[0, 5], [1, 1000], [0, 0], [2, 2000]],
        [[0, 5], [0, 1], [0, 4], [0, 9]],
    ];
    let broken = [
        ([[0, 5], [1, 999], [0, 0], [0, 9]], "one of a class's 999"),
        (
            [[0, 100_000], [1, 10], [0, 0], [0, 9]],
            "one of a class's ten among 100,000 of the mix",
        ),
        (
            [[0, 5], [0, 0], [0, 0], [0, 9]],
            "no row of a class of weight",
        ),
        ([[0, 0], [0, 0], [0, 0], [0, 0]], "no row at all"),
        (
            [[0, 5], [0, 1], [1, 4], [0, 9]],
            "a failed row of a class of no weight",
        ),
    ];
    for counts in held {
        assert!(stands(&counts, &weights, &BODIES), "{counts:?}");
    }
    for (counts, what) in broken {
        assert!(!stands(&counts, &weights, &BODIES), "{what}");
    }
}

/// The bound on a throughput line holds by class for each rate part the line reads, the volume's and the
/// wire's at depth 4. With the first read of the volume's part failed, one of its class's rows among the
/// part's 1,000, `hit-throughput` has no line and a note with the part's counts by class; with the first hit
/// of the wire's part lost it has none either, and the note names the slot time that hit held behind the
/// counts; with both, the note names both parts, the volume's first. The
/// other six lines stand as the fixture's. The first write and the first fill do the same to
/// `fill-throughput`. Four hits alone that all ended well, of three of the four classes, leave
/// `hit-throughput` out as well: a class of positive weight holds no row.
#[test]
fn a_throughput_line_is_left_out_where_a_rate_part_breaks_the_bound_by_class() {
    let (volume, wire) = fixture();
    let whole = figures(&derive(&workload(), &volume, &wire));
    let taped = taped(3);
    let failed = |which, name| read(which, &first_failed(which, name)).unwrap();
    let first = |section: &[usize], rows: usize| {
        let mut counts = by_class(section, rows);
        counts[section[0]][0] = 1;
        counts
    };
    for (row, [(device, reads), (transport, hits)], section) in [
        (
            "hit-throughput",
            [("read", 1000), ("hit", 500)],
            &taped.saturation,
        ),
        (
            "fill-throughput",
            [("write", 400), ("fill", 800)],
            &taped.load,
        ),
    ] {
        let others: Vec<_> = whole.iter().filter(|(name, _)| *name != row).collect();
        let on_volume = unheld("volume", device, first(section, reads));
        // The wire's lost row holds one of the part's four slots through its one second, above the twentieth
        // of the slot time a line allows, so its part breaks both bounds.
        let on_wire = unheld("wire", transport, first(section, hits));
        let on_wire = format!("{on_wire}; {}", overheld(transport, 1_000_000, 4_000_000));
        let (device, transport) = (
            failed(Which::Volume, device),
            failed(Which::Wire, transport),
        );
        for (volume, wire, causes) in [
            (&device, &wire, on_volume.clone()),
            (&volume, &transport, on_wire.clone()),
            (&device, &transport, format!("{on_volume}; {on_wire}")),
        ] {
            let verdict = derive(&workload(), volume, wire);
            let printed = figures(&verdict);
            assert_eq!(printed.iter().collect::<Vec<_>>(), others, "{row}");
            assert_eq!(verdict.notes()[0], format!("{row}: no line: {causes}"));
            assert_eq!(verdict.notes().len(), 3);
        }
    }
    let text = in_flight(Which::Wire, "hit", 4, (999_999, "ok"));
    let verdict = derive(&workload(), &volume, &read(Which::Wire, &text).unwrap());
    let names: Vec<&str> = verdict.lines().iter().map(|line| line.name()).collect();
    assert_eq!(
        names,
        [&ROWS[..5], &ROWS[6..]].concat(),
        "no line where a record size holds no row"
    );
    let counts = [[0, 1], [0, 1], [0, 0], [0, 2]];
    assert_eq!(
        verdict.notes(),
        [
            format!("hit-throughput: no line: {}", unheld("wire", "hit", counts)).as_str(),
            "volume: rows that are error count for no measure: open 0, read-1 0, read 0, write-1 0, write 0",
            "wire: rows that are lost count for no measure: open 0, hit-1 0, hit 0, fill-1 0, fill 0",
        ]
    );
}

/// The bound by class reads the rows that started inside the part's span, whenever they ended. A write more
/// in the volume's last part that started a microsecond ahead of the end of the part's second and failed
/// breaks the bound, one of its class's rows; the same write started at the end of that second stands outside
/// the span, and the seven lines are the fixture's. Three writes more start with it there and end well: the
/// raw volume case leaves the part's depth of four in flight behind a row that starts at the span's end, and
/// the reader takes no volume's part that holds fewer. The counts of [`started`] are those the note holds.
#[test]
fn the_bound_by_class_reads_the_rows_that_started_inside_the_part_s_span() {
    let (whole, wire) = fixture();
    let load = taped(3).load;
    let class = load[400 % load.len()];
    let text = drained(1, 100, 10_021_140);
    let inside = format!("[10021039,10021039,10021139,\"write\",{class},\"ok\"]");
    assert!(text.contains(&inside), "the write behind the part's 400");
    let derived = |row: &str| {
        let volume = read(Which::Volume, &text.replace(&inside, row)).unwrap();
        let counts = started(volume.rate(true), 4, 1_000_000);
        (derive(&workload(), &volume, &wire), counts)
    };
    let (verdict, counts) = derived(&inside.replace("\"ok\"", "\"error\""));
    let mut expected = by_class(&load, 401);
    expected[class][0] = 1;
    assert_eq!(counts, expected);
    assert_eq!(
        verdict.notes()[0],
        format!(
            "fill-throughput: no line: {}",
            unheld("volume", "write", expected)
        )
    );
    let mut outside = format!("[10021040,10021040,10021140,\"write\",{class},\"error\"]");
    for k in 401..404 {
        let class = load[k % load.len()];
        let row = format!("\n[10021040,10021040,10021140,\"write\",{class},\"ok\"]");
        outside.push_str(&row);
    }
    let (verdict, counts) = derived(&outside);
    assert_eq!(counts, by_class(&load, 400));
    assert_eq!(
        figures(&verdict),
        figures(&derive(&workload(), &whole, &wire))
    );
    assert_eq!(verdict.lines().len(), 7);
}

/// A throughput line has no value where a part holds the bound by class and no counting row that ends inside
/// its span. The volume's part `read` holds its depth of reads alone, the least depth at which they are of
/// every class: each started at the part's begin and ended well at the end of its second, which counts for no
/// rate.
#[test]
fn a_part_that_holds_the_bound_and_ends_no_row_inside_its_span_gives_no_line() {
    let section = taped(3).saturation;
    let covers = |depth: &usize| (0..4).all(|class| section[..*depth].contains(&class));
    let depth = (1..=section.len()).find(covers);
    let depth = depth.expect("the saturation section holds every class") as u64;
    let workload = workload_at(depth, 1);
    let text = in_flight(Which::Volume, "read", depth, (1_000_000, "ok"));
    let volume = read_for(Which::Volume, &text, &workload).unwrap();
    let wire = samples_at(Which::Wire, 3, (depth, 1));
    let wire = read_for(Which::Wire, &wire, &workload).unwrap();
    assert!(stands(
        &started(volume.rate(false), 4, 1_000_000),
        &[1; 4],
        &BODIES
    ));
    let verdict = derive(&workload, &volume, &wire);
    let names: Vec<&str> = verdict.lines().iter().map(|line| line.name()).collect();
    assert_eq!(names, [&ROWS[..5], &ROWS[6..]].concat());
    assert_eq!(
        verdict.notes()[0],
        "hit-throughput: a part at depth concurrency holds no counting row that ends in its saturation_s"
    );
    assert_eq!(verdict.notes().len(), 3);
}

/// The wire's fixture file of seed 3 for the workload of depth 8 whose rate parts span six seconds, with
/// other rows in its part `hit`: one lost exchange for each of `lost`, started that many microseconds behind
/// the part's begin and ended a second and `late_us` microseconds later, at the turn that found the loss, and
/// 63,000 quick ones, seven at a time for 100 microseconds
/// each, through 900,000 microseconds from 8 microseconds behind the span's fifth second. The rows stand in
/// the order of their starts and take the classes of the tape's section in that order. A lost row that ends
/// behind the span closes the part at its end, and every part behind it stands that much later.
pub(crate) fn lossy(lost: &[u64], late_us: u64) -> String {
    let text = samples_at(Which::Wire, 3, (8, 6));
    let (at, closed, begin) = part_of(&text, "hit", 8);
    // The fixture's part cycles through the 64 rows of the tape's section, so its first 64 rows name them.
    let named = text.lines().skip(at + 1).take(64);
    let classes: Vec<&str> = named.filter_map(|line| line.split(',').nth(4)).collect();
    assert_eq!(
        classes.len(),
        64,
        "the part holds a row for each row of the section"
    );
    let lost = lost
        .iter()
        .map(|start| (*start, start + LOST_US + late_us, "lost"));
    let mut rows: Vec<(u64, u64, &str)> = lost.collect();
    for turn in 0..9_000 {
        let start = 5_000_008 + turn * 100;
        rows.extend([(start, start + 100, "ok"); 7]);
    }
    rows.sort_by_key(|(start, ..)| *start);
    let over = rows.iter().map(|(_, end, _)| end.saturating_sub(6_000_000));
    let over = over.max().unwrap_or(0);
    let kept = text.lines().take(at + 1);
    let mut made: String = kept.map(|line| format!("{line}\n")).collect();
    for (row, (start, end, outcome)) in rows.iter().enumerate() {
        let (start, end, class) = (begin + start, begin + end, classes[row % 64]);
        made.push_str(&format!(
            "[{start},{start},{end},\"hit\",{class},\"{outcome}\"]\n"
        ));
    }
    let behind = text.lines().skip(closed);
    made.extend(behind.map(|line| later(line, over) + "\n"));
    made
}

/// The bound by count does not hold the slot time of a lost exchange, which keeps one of the part's slots for
/// the wire case's loss time of a second. At depth 8 over a span of six seconds the part's slot time is
/// 48,000,000 microseconds, and a throughput line allows the lost exchanges a twentieth of it, 2,400,000.
///
/// Forty lost exchanges, eight at a time through the span's first five seconds, hold 40,000,000 microseconds.
/// The 63,000 quick hits of the sixth second keep each record size's lost rows under one in a thousand, so
/// the bound by count passes the part, and its rate would stand as the kind's ceiling: `hit-throughput`
/// prints no line, its note names the lost and the allowed slot time, and `fill-throughput` stands. The
/// lossless control prints both lines. So does a part at the bound: two lost exchanges inside the span, a
/// third that starts 400,000 microseconds ahead of the span's end, which holds that much of it, and two more
/// that start at the span's end and a microsecond behind it and hold none of it. Each of the five ends 500
/// microseconds behind its loss
/// time, at the turn that found it, and holds the loss time all the same. With the third started a
/// microsecond sooner the part holds 2,400,001 microseconds and prints no line. The slot time is the part's
/// own depth times the span: a lost exchange in a part of depth 1 holds all of that part's slot time, and a
/// third of it at depth 3.
#[test]
fn a_throughput_line_is_left_out_where_lost_exchanges_held_more_than_a_twentieth_of_the_slots() {
    let workload = workload_at(8, 6);
    let (window_us, slots) = (6_000_000, 48_000_000);
    let volume = samples_at(Which::Volume, 3, (8, 6));
    let volume = read_for(Which::Volume, &volume, &workload).expect("the volume's file reads");
    let derived = |lost: &[u64], late_us: u64| {
        let wire = lossy(lost, late_us);
        let wire = read_for(Which::Wire, &wire, &workload).expect("the wire's file reads");
        let part = wire.rate(false);
        let counts = started(part, 4, window_us);
        assert!(
            stands(&counts, &[1; 4], &BODIES),
            "the bound by count: {counts:?}"
        );
        let verdict = derive(&workload, &volume, &wire);
        let names: Vec<&str> = verdict.lines().iter().map(|line| line.name()).collect();
        (
            lost_slots(part, window_us),
            names,
            verdict.notes()[0].clone(),
        )
    };
    let left_out = |held: u64| {
        format!(
            "hit-throughput: no line: {}",
            overheld("hit", held, 48_000_000)
        )
    };
    let others = [&ROWS[..5], &ROWS[6..]].concat();
    let rounds = (0..5).flat_map(|round| (0..8).map(move |slot| round * LOST_US + slot));
    let forty: Vec<u64> = rounds.collect();
    assert_eq!(
        derived(&forty, 0),
        ((40_000_000, slots), others.clone(), left_out(40_000_000))
    );
    let (held, names, _) = derived(&[], 0);
    assert_eq!((held, names), ((0, slots), ROWS.to_vec()));
    let (held, names, _) = derived(&[0, 1, 5_600_000, 6_000_000, 6_000_001], 500);
    assert_eq!((held, names), ((2_400_000, slots), ROWS.to_vec()));
    let above = derived(&[0, 1, 5_599_999, 6_000_000, 6_000_001], 500);
    assert_eq!(above, ((2_400_001, slots), others, left_out(2_400_001)));
    let alone = |depth: u64| {
        let lost = sample(BEGIN_US + LOST_US, LOST_US, 0, false, false);
        part("hit-1", depth, (BEGIN_US, BEGIN_US + LOST_US), vec![lost])
    };
    assert_eq!(lost_slots(&alone(1), LOST_US), (1_000_000, 1_000_000));
    assert_eq!(lost_slots(&alone(3), LOST_US), (1_000_000, 3_000_000));
}

/// The slot time that the rows of a wire's rate part occupied is the sum of each row's time in flight inside
/// the part's window, a row cut at the window's two ends, of the part's depth times the window. Each part
/// here begins at 5,000,000 and is read over a window of 1,000,000 microseconds, to 6,000,000, its rows
/// worked by hand:
///
/// - A part of depth 2 that holds its depth for the whole window. One slot holds a row from 5,000,000 to
///   5,400,000 and one from there to 6,000,000, 400,000 and 600,000 microseconds; the other a row from
///   5,000,000 to 5,500,000 and one from there to 6,000,000, 500,000 each: 2,000,000 of 2 times 1,000,000.
/// - That part with a gap of 200,000 in its second slot, whose second row starts at 5,700,000 and holds
///   300,000: 1,800,000, the whole less the gap.
/// - A part of depth 1 whose rows cross the window's two ends. A row from 4,900,000 to 5,250,000 holds
///   250,000 inside the window, a row from 5,300,000 to 5,700,000 its 400,000, a lost row from 5,800,000 to
///   7,000,000 holds 200,000 inside, and a row from 6,000,000 to 6,100,000 none: 850,000 of 1 times
///   1,000,000. No accepted file holds a row that starts ahead of its part's begin; the sum cuts one as it
///   cuts a row that ends behind the window.
///
/// A sum of whole rows gives the third part 2,050,000, one cut at the window's end alone 950,000, and one
/// of the rows that ended ok alone 650,000. The wire's fixture's four rate parts each hold their rows at equal
/// gaps
/// over exactly their second, each row for half its gap, 250 rows of 2,000 microseconds, 500 of 1,000, 250
/// of 2,000 and 800 of 625: 500,000 each, of the part's depth, 1 or 4, times 1,000,000, in the sentences word
/// for word and the file's order.
#[test]
fn the_rows_of_a_wire_s_rate_part_occupy_their_time_in_flight_inside_its_window() {
    let row = |start_us: u64, end_us: u64| sample(end_us, end_us - start_us, 0, false, true);
    let held = |second_us: u64| {
        let rows = vec![
            row(5_000_000, 5_400_000),
            row(5_000_000, 5_500_000),
            row(5_400_000, 6_000_000),
            row(second_us, 6_000_000),
        ];
        occupied_slots(&part("hit", 2, (5_000_000, 6_000_000), rows), 1_000_000)
    };
    assert_eq!(held(5_500_000), (2_000_000, 2_000_000));
    assert_eq!(held(5_700_000), (1_800_000, 2_000_000));
    let crossing = vec![
        row(4_900_000, 5_250_000),
        row(5_300_000, 5_700_000),
        sample(7_000_000, 1_200_000, 0, false, false),
        row(6_000_000, 6_100_000),
    ];
    let crossing = part("hit-1", 1, (5_000_000, 7_000_000), crossing);
    assert_eq!(occupied_slots(&crossing, 1_000_000), (850_000, 1_000_000));
    let (_, wire) = fixture();
    let sentence = |name: &str, depth: u64| {
        format!(
            "slots: the wire's part {name}: 500000 of {depth} times 1000000 slot-microseconds occupied inside its saturation_s, the time its rows were in flight there, an observation that enters no line and no record"
        )
    };
    assert_eq!(
        occupancy(&workload(), &wire),
        [("hit-1", 1), ("hit", 4), ("fill-1", 1), ("fill", 4)]
            .map(|(name, depth)| sentence(name, depth))
    );
}

/// The derivation takes the volume's file first and the wire's second. With the two exchanged it would print
/// the wire's rows plus the volume's medians under the lines' names, and with one file twice one file's rows
/// plus its own medians: each such call ends before a figure is read.
#[test]
fn the_derivation_ends_where_the_files_stand_out_of_their_places() {
    let (volume, wire) = fixture();
    let ends = |first: &Raw, second: &Raw| {
        std::panic::catch_unwind(|| derive(&workload(), first, second)).is_err()
    };
    assert!(ends(&wire, &volume), "the two files exchanged");
    assert!(ends(&volume, &volume), "the volume's file twice");
    assert!(ends(&wire, &wire), "the wire's file twice");
    assert!(!ends(&volume, &wire), "the pair in its places");
}

/// The fixture file of `which` and seed 3 with every open row started `wait_us` later than the fixture's and
/// lasting as long from its start, and with the open part's close and every part behind it that much later.
/// Each open row keeps its intended send, so each latency of the open part is `wait_us` longer.
pub(crate) fn held_back(which: Which, wait_us: u64) -> String {
    let rewritten = |(at, line): (usize, &str)| match at {
        row if OPEN_ROWS.contains(&row) => {
            let fields: Vec<&str> = line.trim_start_matches('[').splitn(4, ',').collect();
            let [start, end] = [1, 2].map(|at| wait_us + fields[at].parse::<u64>().unwrap());
            format!("[{},{start},{end},{}\n", fields[0], fields[3])
        }
        behind if behind >= OPEN_ROWS.end => later(line, wait_us) + "\n",
        _ => format!("{line}\n"),
    };
    let text = samples(which, 3);
    text.lines().enumerate().map(rewritten).collect()
}

/// A sum of two latencies is taken whole. With every open row of both files started 2^62 microseconds behind
/// the fixture's start, each latency is 2^62 longer and each sum of a latency line 2^63, inside 64 bits; with
/// 2^63 on both files each sum stands 2^64 above the fixture's, past the greatest `u64`. Each latency line
/// holds the exact sum at its rank, with the two sums of its interval apart from it, and prints it; the
/// throughput lines stand as the fixture's.
#[test]
fn a_sum_of_two_latencies_that_passes_64_bits_is_taken_whole() {
    let (volume, wire) = fixture();
    let whole = figures(&derive(&workload(), &volume, &wire));
    for wait in [1u64 << 62, 1 << 63] {
        let held = |which| read(which, &held_back(which, wait)).expect("the long waits are read");
        let verdict = derive(&workload(), &held(Which::Volume), &held(Which::Wire));
        let longer = 2 * u128::from(wait);
        let moved = |(at, (name, sums)): (usize, &(&'static str, [u128; 3]))| match at < 5 {
            true => (*name, sums.map(|sum| sum + longer)),
            false => (*name, *sums),
        };
        let expected: Vec<_> = whole.iter().enumerate().map(moved).collect();
        assert_eq!(
            figures(&verdict),
            expected,
            "a wait of {wait} on both files"
        );
        let past =
            |(_, sums): &(&str, [u128; 3])| sums.iter().all(|sum| *sum > u128::from(u64::MAX));
        assert_eq!(expected[..5].iter().all(past), wait == 1 << 63);
        if wait == 1 << 63 {
            assert_eq!(
                verdict.text().lines().nth(1),
                Some(
                    "MEASURE {\"target\": \"io2.hit-latency-p90\", \"value\": 18446744073709562.436, \"low\": \
                     18446744073709562.408, \"high\": 18446744073709562.464}"
                ),
                "10,820, 10,792 and 10,848 microseconds above 2^64"
            );
        }
    }
}

/// The fixture workload with the body of its second class set to the large object's: two classes of one
/// record size.
pub(crate) fn doubled() -> Workload {
    let text = WORKLOAD.replace("[8192,15743,241011,8076]", "[8192,241011,241011,8076]");
    Workload::read(text.as_bytes()).expect("the workload of two large classes reads")
}

/// `text`, a file of the fixture workload and seed 3, as a raw case writes it for [`doubled`]: the rows stand,
/// since a tape row's class follows the weights and no size, and the header names that workload's digest, its
/// plan's and its tape's, with the second class's 30 DATA datagrams on the wire.
pub(crate) fn doubled_of(text: &str) -> String {
    let (plain, doubled) = (workload(), doubled());
    let digest = |text: String| sha256::hex(text.as_bytes());
    let plans = [plan_text(4, 1), plan_text(4, 1).replace("15743", "241011")].map(digest);
    let text = text
        .replacen(plain.sha256(), doubled.sha256(), 1)
        .replacen(&plans[0], &plans[1], 1)
        .replacen(&tape_sha256(&plain, 3), &tape_sha256(&doubled, 3), 1);
    text.replacen(
        "\"data_datagrams\":[2,2,30,1]",
        "\"data_datagrams\":[2,30,30,1]",
        1,
    )
}

/// A record size is a body size, and the classes of one body size are one record size. In the workload whose
/// second class holds the large object's body, the large object's line counts the 577 and the 690 reads of the
/// two classes and adds one median, over their 1,267 hits: the read at the rank 1,255, of 3,677 microseconds,
/// plus the hit at the rank 634, of 4,212, where a median for each class would add the third class's 4,788.
/// The three hit quantiles and the fill line take each class's median and stand as the fixture's. The bound on
/// a throughput line takes the rows and the weights of the two classes together: a class with no row whose
/// record size holds rows stands, one failed row of a record size's 1,200 stands where it is one of its
/// class's 600, and one of 800 does not. The note of a part that breaks the bound holds the counts of the
/// three record sizes. Counts for other classes than the workload's end the call.
#[test]
fn the_classes_of_one_body_size_are_one_record_size() {
    let doubled = doubled();
    let taken = |text: &str, which| read_for(which, &doubled_of(text), &doubled).expect("reads");
    let volume = taken(&samples(Which::Volume, 3), Which::Volume);
    let wire = taken(&samples(Which::Wire, 3), Which::Wire);
    let verdict = derive(&doubled, &volume, &wire);
    let reads = latencies(volume.open(), false, large(&doubled)).unwrap();
    let hits = latencies(wire.open(), false, large(&doubled)).unwrap();
    assert_eq!((reads.len(), hits.len()), (1267, 1267));
    let median = ranked(&hits, P50).expect("the hits of the large object");
    let ranks = ranks_of(1267, P99);
    assert_eq!((ranks[0], reads[1254], median), (1255, 3677, 4212));
    let sums = ranks.map(|rank| u128::from(reads[rank as usize - 1] + median));
    assert_eq!(figures(&verdict)[3], (ROWS[3], sums));
    assert_eq!(
        sums[0], 7889,
        "a median for each class would give 3,677 + 4,788"
    );
    let whole = fixture();
    let whole = figures(&derive(&workload(), &whole.0, &whole.1));
    assert_eq!(figures(&verdict)[..3], whole[..3]);
    assert_eq!(figures(&verdict)[4], whole[4]);
    let (sizes, weights) = ([8192, 241_011, 241_011, 8076], [1; 4]);
    for (counts, held, what) in [
        (
            [[0, 5], [0, 0], [0, 7], [0, 9]],
            true,
            "a class with no row",
        ),
        (
            [[0, 5], [1, 600], [0, 600], [0, 9]],
            true,
            "one of a record size's 1,200 rows",
        ),
        (
            [[0, 5], [1, 400], [0, 400], [0, 9]],
            false,
            "one of a record size's 800 rows",
        ),
        (
            [[0, 5], [0, 0], [0, 0], [0, 9]],
            false,
            "no row of a record size of weight",
        ),
    ] {
        assert_eq!(stands(&counts, &weights, &sizes), held, "{what}");
    }
    assert_eq!(
        sized(&[[0, 5], [1, 600], [2, 600], [0, 9]], &[1, 2, 3, 0], &sizes),
        [
            (8192, [0, 5], 1),
            (241_011, [3, 1200], 5),
            (8076, [0, 9], 0)
        ]
    );
    let failed = taken(&first_failed(Which::Volume, "read"), Which::Volume);
    let saturation = taped(3).saturation;
    let mut counts = by_class(&saturation, 1000);
    counts[saturation[0]][0] = 1;
    assert_eq!(started(failed.rate(false), 4, 1_000_000), counts);
    let together = [0, 1].map(|at| counts[1][at] + counts[2][at]);
    let by_size = [(8192, counts[0]), (241_011, together), (8076, counts[3])]
        .map(|(body, [ended, started])| format!("{body} bytes: {ended} of {started}"));
    assert_eq!(
        derive(&doubled, &failed, &wire).notes()[0],
        format!(
            "hit-throughput: no line: of the rows the volume's part read started inside its saturation_s, by \
             record size, {} ended otherwise, where a record size of positive weight holds no such row or \
             more than one in a thousand of a record size's ended otherwise",
            by_size.join(", ")
        )
    );
    let short = std::panic::catch_unwind(|| stands(&[[0, 1]], &[1, 1], &[8192, 8076]));
    let long = std::panic::catch_unwind(|| stands(&[[0, 1], [1, 1]], &[1], &[8192]));
    assert!(short.is_err() && long.is_err(), "counts of other classes");
}

/// The derivation holds the bound on a throughput line by record size, and a line stands where a class of
/// one record size alone would break it. In the workload whose second class holds the large object's body,
/// the volume's part `read` is given 600 rows of the second class, the first of them failed, 600 of the
/// third and one of each other class, each started and ended inside the part's second: one failed row in a
/// class's 600 is more than one in a thousand, and one in the record size's 1,200 is not. `derive` prints
/// `hit-throughput` with no note of the row, and the line's value is the wire's part's, which counts fewer
/// bytes: its 500 hits over the saturation section's classes at that workload's body sizes.
#[test]
fn a_rate_part_with_one_failed_row_in_a_record_size_s_1200_gives_its_throughput_line() {
    let doubled = doubled();
    let taken = |which| read_for(which, &doubled_of(&samples(which, 3)), &doubled).expect("reads");
    let (volume, wire) = (taken(Which::Volume), taken(Which::Wire));
    let begin_us = volume.rate(false).begin_us();
    let classes = [0u8, 3].into_iter().chain([1; 600]).chain([2; 600]);
    let rows = classes
        .zip(begin_us + 1..)
        .enumerate()
        .map(|(at, (class, end_us))| sample(end_us, 1, class, false, at != 2));
    let read = part("read", 4, (begin_us, begin_us + 1_000_000), rows.collect());
    let volume = with_part(volume, 2, read);
    assert_eq!(
        started(volume.rate(false), 4, 1_000_000),
        [[0, 1], [1, 600], [0, 600], [0, 1]]
    );
    let verdict = derive(&doubled, &volume, &wire);
    let saturation = taped(3).saturation;
    let bodies = [8192u128, 241_011, 241_011, 8076];
    let hits: u128 = (0..500)
        .map(|k| bodies[saturation[k % saturation.len()]])
        .sum();
    let line = &verdict.lines()[5];
    assert_eq!((line.name(), line.value()), ("hit-throughput", hits));
    let named = |note: &&String| note.starts_with("hit-throughput");
    assert_eq!(verdict.notes().iter().find(named), None);
}

/// The derivation reaches the record for a volume's file of either arm of the raw volume case. A run that held
/// a read gives the default run's seven lines and, behind the arm's note, its notes: the held reads
/// are no rows. A run that wrote nothing gives the default run's five lines of the hit and neither line of the
/// fill, each with its note: its open part holds no write, and the derivation asks no write part of a file
/// that holds none.
#[test]
fn an_arm_s_file_gives_the_lines_its_rows_hold_and_no_line_of_a_write_it_lacks() {
    let (default, wire) = fixture();
    let default = derive(&workload(), &default, &wire);
    let lines = |held: Option<(u64, u64)>, reads_only: bool| {
        let volume = read(Which::Volume, &armed(held, reads_only)).expect("the arm's file reads");
        derive(&workload(), &volume, &wire)
    };
    let held = lines(Some((7, 2)), false);
    assert_eq!(
        (held.text(), &held.notes()[1..]),
        (default.text(), default.notes())
    );
    let reads = lines(None, true);
    let whole = default.text();
    let hits = whole.lines().filter(|line| !line.contains(".fill-"));
    let hits: String = hits.map(|line| format!("{line}\n")).collect();
    assert_eq!((reads.text(), reads.lines().len()), (hits, 5));
    let notes = [
        "volume: the file's run wrote nothing, an arm of the raw volume case",
        "fill-latency-p99: the volume's open part holds 0 counting rows of the line, too few for a value with \
         its 95 percent ranks",
        "fill-throughput: no line: the volume's file is of a run that wrote nothing and holds no write part",
        "volume: rows that are error count for no measure: open 0, read-1 0, read 0",
        "wire: rows that are lost count for no measure: open 0, hit-1 0, hit 0, fill-1 0, fill 0",
    ];
    assert_eq!(reads.notes(), notes);
}

/// Standard error names the arm of the volume's run, which no line carries a mark of: the first note of a file
/// of an arm says what its run did, and the default run's file gets no note of an arm.
#[test]
fn the_first_note_names_the_arm_of_the_volume_s_run() {
    let (default, wire) = fixture();
    let notes = |volume: &Raw| derive(&workload(), volume, &wire).notes().to_vec();
    let (held, wrote) = ("held one read through its open part", "wrote nothing");
    let both = format!("{held} and {wrote}");
    let arms = [
        (Some((7, 2)), false, held),
        (None, true, wrote),
        (Some((1, 0)), true, &both),
    ];
    for (counts, reads_only, did) in arms {
        let volume = read(Which::Volume, &armed(counts, reads_only)).unwrap();
        let named = format!("volume: the file's run {did}, an arm of the raw volume case");
        assert_eq!(notes(&volume)[0], named);
    }
    let plain = notes(&default);
    assert!(plain.iter().all(|note| !note.contains("an arm of")));
}

/// A rate part named `name` at the depth `depth`, of the write or the fill where `above` is set, that spans
/// one second
/// and holds in its tenth `k` `large[k]` counting rows of the large object and one of each other class, each
/// started and ended inside the tenth. A tenth of `n` large rows counts `n * 241,011 + 32,011` body bytes, ten
/// times that a second.
pub(crate) fn tenthed(name: &'static str, depth: u64, above: bool, large: [u64; 10]) -> Part {
    let mut rows = Vec::new();
    for (tenth, large) in large.into_iter().enumerate() {
        let classes = [0, 1, 3].into_iter().chain((0..large).map(|_| 2));
        let ends = BEGIN_US + 100_000 * tenth as u64..;
        rows.extend(
            classes
                .zip(ends)
                .map(|(class, end_us)| sample(end_us, 0, class, above, true)),
        );
    }
    part(name, depth, (BEGIN_US, BEGIN_US + 1_000_000), rows)
}

/// A throughput line prints no figure above its row's cap, whichever file's part is the slower, and a note
/// names the three figures and the cap. Under the cases' four values the hits' cap is 454,865,233 body bytes a
/// second and the fills' 453,357,029. A part of 250 large rows a tenth counts 602,847,610 bytes a second in
/// each tenth and one of 300 counts 723,353,110: where the wire's part is the slower, where the volume's is,
/// and for the fills, the line prints the cap for its value, its low and its high. A volume's part whose first
/// tenth holds 100 large rows, 241,331,110 bytes a second, keeps that tenth as its low under the cap, beside a
/// value of 675,150,910 and a high of 723,353,110 that print as the cap. A high alone above the cap is capped
/// as well, and another sustained rate gives another cap.
#[test]
fn a_throughput_line_prints_no_figure_above_its_row_s_cap() {
    let (volume, wire) = fixture();
    let made = |device: [u64; 10], transport: [u64; 10], above: bool| {
        let (names, at) = (
            if above {
                ["write", "fill"]
            } else {
                ["read", "hit"]
            },
            2 + 2 * usize::from(above),
        );
        let volume = with_part(volume.clone(), at, tenthed(names[0], 4, above, device));
        let wire = with_part(wire.clone(), at, tenthed(names[1], 4, above, transport));
        let verdict = derive(&workload(), &volume, &wire);
        let line = figures(&verdict)[5 + usize::from(above)];
        let notes: Vec<String> = verdict.notes().to_vec();
        (
            line,
            notes.into_iter().find(|note| note.contains("the cap of")),
        )
    };
    let capped = |name: &'static str, figures: [u128; 3], cap: u128| {
        let [value, low, high] = figures;
        format!(
            "{name}: the value {value}, the low {low} and the high {high} bytes a second are the part's \
             figures, and each one above the cap of {cap}, the wire's limit at the sustained rate, prints \
             as the cap"
        )
    };
    let hits = ("hit-throughput", [454_865_233; 3]);
    let note = capped("hit-throughput", [602_847_610; 3], 454_865_233);
    assert_eq!(
        made([300; 10], [250; 10], false),
        (hits, Some(note.clone()))
    );
    assert_eq!(made([250; 10], [300; 10], false), (hits, Some(note)));
    let fills = ("fill-throughput", [453_357_029; 3]);
    let note = capped("fill-throughput", [602_847_610; 3], 453_357_029);
    assert_eq!(made([300; 10], [250; 10], true), (fills, Some(note)));
    let mut slow = [300; 10];
    slow[0] = 100;
    let low = ("hit-throughput", [454_865_233, 241_331_110, 454_865_233]);
    let whole = [675_150_910, 241_331_110, 723_353_110];
    let note = capped("hit-throughput", whole, 454_865_233);
    assert_eq!(made(slow, [300; 10], false), (low, Some(note)));
    // A part under the cap prints its figures, with no note: 100 large rows a tenth.
    let under = ("hit-throughput", [241_331_110; 3]);
    assert_eq!(made([300; 10], [100; 10], false), (under, None));
    // A high alone above the cap is capped and noted: nine tenths of 100 large rows and one of 300 give
    // a value of 289,533,310 under the cap.
    let mut peaked = [100; 10];
    peaked[9] = 300;
    let high = ("hit-throughput", [289_533_310, 241_331_110, 454_865_233]);
    let whole = [289_533_310, 241_331_110, 723_353_110];
    let note = capped("hit-throughput", whole, 454_865_233);
    assert_eq!(made(peaked, [300; 10], false), (high, Some(note)));
    // The cap follows the sustained rate an order gives: at 1 Gbit a second the hits' is 121,297,395 and the
    // fills' 120,895,207.
    let slower = Given {
        sustained_bits: 1_000_000_000,
        ..given()
    };
    let (mut volume, mut wire) = (volume.clone(), wire.clone());
    for (at, names, above) in [(2, ["read", "hit"], false), (4, ["write", "fill"], true)] {
        volume = with_part(volume, at, tenthed(names[0], 4, above, [300; 10]));
        wire = with_part(wire, at, tenthed(names[1], 4, above, [100; 10]));
    }
    let verdict = super::derive(&workload(), &volume, &wire, &slower).unwrap();
    assert_eq!(figures(&verdict)[5], ("hit-throughput", [121_297_395; 3]));
    assert_eq!(figures(&verdict)[6], ("fill-throughput", [120_895_207; 3]));
}

/// A list of the rows' figures takes its room as it grows, by a reservation that can fail, and one that finds
/// no memory ends the derivation with the members it holds, where a growth that cannot fail would end the
/// process. A list of four numbers of 8 bytes asks at its fifth for the room of eight: under an allocator
/// that refuses a request of those 64 bytes the fifth is refused and the list holds its four, and under one
/// that takes them it holds the fifth. The fixture's 2,211 hits, 577 and 690 of them in two of the four
/// classes, ask at a list's 513th latency for the room of 1,024: under an allocator that refuses those
/// 8,192 bytes the hits' list and the classes' lists end at 512 members. The sums of the first latency
/// line, 2,211 of 16 bytes, ask at the 2,049th for the room of 4,096: under an allocator that refuses those
/// 65,536 bytes the derivation ends at 2,048 members, and under one that takes them it gives the fixture's
/// lines.
#[test]
fn a_list_of_the_rows_figures_that_finds_no_memory_ends_the_derivation() {
    let mut list = vec![0u64, 1, 2, 3];
    assert_eq!(limited(63, || kept(&mut list, 4)), Err(Roomless(4)));
    assert_eq!(list, [0, 1, 2, 3]);
    assert_eq!(limited(64, || kept(&mut list, 4)), Ok(()));
    assert_eq!(list, [0, 1, 2, 3, 4]);
    let (volume, wire) = fixture();
    let hits = limited(8191, || latencies(wire.open(), false, |_| true));
    assert_eq!(hits, Err(Roomless(512)));
    let classes = limited(8191, || super::by_class(wire.open(), false, 4));
    assert_eq!(classes, Err(Roomless(512)));
    let (workload, given) = (workload(), given());
    let derived = |limit: usize| {
        let verdict = limited(limit, || super::derive(&workload, &volume, &wire, &given));
        verdict.map(|verdict| verdict.text())
    };
    assert_eq!(derived(65_535), Err(Roomless(2048)));
    assert_eq!(derived(65_536), Ok(printed()));
    assert_eq!(
        Roomless(2048).to_string(),
        "a list of the rows' figures finds no memory for more rows than its 2048"
    );
}
