//! The record's cases: one JSON object with both headers and each part's figures, read back with the measure
//! reader and compared with the fixture's layout.

use crate::heap::limited;
use crate::measure::reader::{Value, parse};
use crate::measure::workload::Workload;
use crate::tools::measure_raw_pair::allowance::Given;
use crate::tools::measure_raw_pair::allowance::tests::given;
use crate::tools::measure_raw_pair::derive::tests::derive;
use crate::tools::measure_raw_pair::derive::tests::{
    COUNTS, OPEN_ROWS, above_figures, doubled, doubled_of, failed, fill_medians, held_back,
    hit_part_lost, lasting, lossy, lost, nearest, tenthed, waited,
};
use crate::tools::measure_raw_pair::derive::{ROWS, Roomless};
use crate::tools::measure_raw_pair::raw::tests::{
    COMMIT, PATCHES, UNASKED, armed, counted, drained, overdue, paged, part, read, read_for,
    read_named, samples, samples_at, silent, taped, unstated, with_part, workload, workload_at,
};
use crate::tools::measure_raw_pair::raw::{Counts, Part, Raw, Sample, Snapshot, Which};

/// The record of the two files under the four values the cases pass and the fixture's reference: the
/// fixture headers' commit and patch set.
fn text(workload: &Workload, volume: &Raw, wire: &Raw) -> String {
    let text = super::text(workload, volume, wire, &given(), (COMMIT, PATCHES));
    text.expect("the lists of a part's latencies find memory")
}

fn member<'v>(value: &'v Value, key: &str) -> &'v Value {
    let Value::Object(members) = value else {
        panic!("{key} is asked of no object");
    };
    let found = members.iter().find(|(name, _)| name == key);
    &found.unwrap_or_else(|| panic!("no member {key}")).1
}

fn fixture() -> (Raw, Raw) {
    let fixture = |which| read(which, &samples(which, 3)).unwrap();
    (fixture(Which::Volume), fixture(Which::Wire))
}

/// The record of the two files, parsed: its member `volume` and its member `wire`.
fn recorded(volume: &Raw, wire: &Raw) -> (Value, Value) {
    let record = text(&workload(), volume, wire);
    let value = parse(record.as_bytes()).expect("the record is one JSON value");
    (
        member(&value, "volume").clone(),
        member(&value, "wire").clone(),
    )
}

fn parts(file: &Value) -> &[Value] {
    let Value::Array(parts) = member(file, "parts") else {
        panic!("parts is no array");
    };
    parts
}

/// The names of the members of one operation's object in one part.
fn keys(file: &Value, part: usize, op: &str) -> Vec<String> {
    let Value::Object(held) = member(member(&parts(file)[part], "ops"), op) else {
        panic!("{op} is no object");
    };
    held.iter().map(|(key, _)| key.clone()).collect()
}

/// The figures of one operation in one part: `[ok, failed, p50_us, p90_us, p99_us, bytes_per_s]`.
fn figures(file: &Value, part: usize, op: &str, failed: &str) -> [Value; 6] {
    let held = member(member(&parts(file)[part], "ops"), op);
    ["ok", failed, "p50_us", "p90_us", "p99_us", "bytes_per_s"].map(|key| member(held, key).clone())
}

/// The large object's figures of the open part's reads or hits: `[ok, failed, p50_us, p99_us]`.
fn large(file: &Value, op: &str, failed: &str) -> [Value; 4] {
    let held = member(member(member(&parts(file)[0], "ops"), op), "large");
    ["ok", failed, "p50_us", "p99_us"].map(|key| member(held, key).clone())
}

/// The figures by class of one operation of a file's open part: `[ok, failed, p50_us, p90_us, p99_us]` for
/// each class.
fn classes(file: &Value, op: &str, failed: &str) -> Vec<[Value; 5]> {
    let Value::Array(classes) = member(member(member(&parts(file)[0], "ops"), op), "classes")
    else {
        panic!("classes is no array");
    };
    let keys = ["ok", failed, "p50_us", "p90_us", "p99_us"];
    let figures = |class: &Value| keys.map(|key| member(class, key).clone());
    classes.iter().map(figures).collect()
}

/// The figures by class of the open part's reads or hits, where class `c` holds `counting[c]` counting rows
/// that last `base + class_step * c + step * j` for `j` below that count, and `failed[c]` rows that do not
/// count: the counts and the values at the nearest ranks of the counting rows.
fn below(
    (base, class_step, step): (u64, u64, u64),
    counting: [u64; 4],
    failed: [u64; 4],
) -> [[Value; 5]; 4] {
    [0, 1, 2, 3].map(|class| {
        let lasts = |rank: u64| base + class_step * class as u64 + step * (rank - 1);
        let [p50, p90, p99] = nearest(counting[class]).map(lasts);
        held([counting[class], failed[class], p50, p90, p99].map(Some))
    })
}

/// Whole numbers as the record holds them, with `null` for `None`.
fn held<const N: usize>(numbers: [Option<u64>; N]) -> [Value; N] {
    numbers.map(|number| number.map_or(Value::Null, Value::Integer))
}

/// The body bytes of the first `rows` rows of a rate part over `section`, which the rows cycle through.
fn bytes(section: &[usize], rows: usize) -> u64 {
    let bodies = [8192u64, 15_743, 241_011, 8076];
    (0..rows).map(|k| bodies[section[k % section.len()]]).sum()
}

/// The record holds the kind, each file's header as written and five parts in the file's order. The open part
/// holds both operations with no rate, its reads and hits with the large object's counts, median and p99, and
/// each operation of either file with each class's counts, median, p90 and p99: the device's and the
/// transport's, the wire's medians being the ones the latency lines add. A rate
/// part holds its one operation with its rate: every rate row of the wire's fixture lasts half its gap, and
/// every row of a batch of the volume's half of the batch's rows' gaps, the four gaps of a part at depth 4,
/// so a read of that part lasts 2,000 microseconds and a write 5,000. Each part
/// carries its rows' body bytes in one second, at depth 1 and at depth 4, on both files. A write that ends
/// behind its part's second counts for no rate.
#[test]
fn the_record_holds_both_headers_and_each_part_s_figures() {
    let (volume, wire) = fixture();
    let record = text(&workload(), &volume, &wire);
    assert!(
        record.ends_with("}\n") && record.lines().count() == 1,
        "one line"
    );
    // The reference is the record's last member.
    let reference =
        format!(",\"reference\":{{\"commit\":\"{COMMIT}\",\"patches\":\"{PATCHES}\"}}}}\n");
    assert!(record.starts_with("{\"kind\":\"io2\",\"volume\":{") && record.ends_with(&reference));
    let other = super::text(&workload(), &volume, &wire, &given(), (PATCHES, COMMIT)).unwrap();
    let (body, swapped) = (
        record.strip_suffix(&reference),
        other.len() - reference.len(),
    );
    assert_eq!(body, Some(&other[..swapped]), "no other member moves");
    let value = parse(record.as_bytes()).expect("the record is one JSON value");
    assert_eq!(member(&value, "kind"), &Value::Text("io2".to_owned()));
    let (device, transport) = (member(&value, "volume"), member(&value, "wire"));
    for (file, raw) in [(device, &volume), (transport, &wire)] {
        let header = parse(raw.header().as_bytes()).unwrap();
        assert_eq!(member(file, "header"), &header);
    }
    let open = |numbers: [u64; 5]| {
        let [ok, failed, p50, p90, p99] = numbers.map(Some);
        held([ok, failed, p50, p90, p99, None])
    };
    assert_eq!(
        [
            figures(device, 0, "read", "error"),
            figures(device, 0, "write", "error"),
            figures(transport, 0, "hit", "lost"),
            figures(transport, 0, "fill", "lost"),
        ],
        [
            open([2211, 0, 3056, 4250, 4449]),
            open([789, 0, 9394, 9710, 9781]),
            open([2211, 0, 4212, 6600, 6998]),
            open([789, 0, 5788, 6420, 6562]),
        ]
    );
    assert_eq!(
        [
            large(device, "read", "error"),
            large(transport, "hit", "lost")
        ],
        [[690, 0, 3344, 3683], [690, 0, 4788, 5466]].map(|numbers| held(numbers.map(Some)))
    );
    let (reads, hits) = ((1000, 1000, 1), (100, 2000, 2));
    let by_class = [
        (
            classes(device, "read", "error"),
            below(reads, COUNTS, [0; 4]),
        ),
        (
            classes(transport, "hit", "lost"),
            below(hits, COUNTS, [0; 4]),
        ),
    ];
    for (recorded, expected) in by_class {
        assert_eq!(recorded, expected);
    }
    assert_eq!(
        [
            &classes(device, "read", "error")[2],
            &classes(transport, "hit", "lost")[2],
            &classes(transport, "hit", "lost")[3],
        ],
        [
            &held([690, 0, 3344, 3620, 3683].map(Some)),
            &held([690, 0, 4788, 5340, 5466].map(Some)),
            &held([472, 0, 6570, 6948, 7034].map(Some)),
        ],
        "the large object's class holds its median and p99, and the last class the median the p90 adds"
    );
    let above = |base: u64, step: u64| {
        let figures = above_figures(base, step);
        figures.map(|(count, [p50, p90, p99])| held([count, 0, p50, p90, p99].map(Some)))
    };
    assert_eq!(classes(device, "write", "error"), above(9000, 1));
    assert_eq!(classes(transport, "fill", "lost"), above(5000, 2));
    assert_eq!(
        above(5000, 2).map(|[_, _, median, ..]| median),
        held([5774, 5796, 5736, 5844].map(Some)),
        "the fills' medians the fill line adds"
    );
    let plain = ["ok", "error", "p50_us", "p90_us", "p99_us", "bytes_per_s"];
    assert_eq!(
        keys(device, 0, "read"),
        [&plain[..], &["large", "classes"]].concat()
    );
    assert_eq!(
        keys(device, 0, "write"),
        [&plain[..], &["classes"]].concat(),
        "no large figures for the writes"
    );
    let lossy = ["ok", "lost", "p50_us", "p90_us", "p99_us", "bytes_per_s"];
    assert_eq!(
        keys(transport, 0, "hit"),
        [&lossy[..], &["large", "classes"]].concat()
    );
    assert_eq!(
        keys(transport, 0, "fill"),
        [&lossy[..], &["classes"]].concat()
    );
    let taped = taped(3);
    let rated = |rows: u64, lasts: u64, section: &[usize]| {
        let bytes = bytes(section, rows as usize);
        held([rows, 0, lasts, lasts, lasts, bytes].map(Some))
    };
    let (saturation, load) = (&taped.saturation, &taped.load);
    let names = |which: Which| which.parts().map(|name| Value::Text(name.to_owned()));
    for (file, which, rows, batch) in [
        (device, Which::Volume, [250, 1000, 250, 400], 4),
        (transport, Which::Wire, [250, 500, 250, 800], 1),
    ] {
        let [below, above] = which.ops();
        let failed = which.failed();
        let expected = [
            (below, rated(rows[0], 2000, saturation)),
            (below, rated(rows[1], batch * 500_000 / rows[1], saturation)),
            (above, rated(rows[2], 2000, load)),
            (above, rated(rows[3], batch * 500_000 / rows[3], load)),
        ];
        for (at, (op, expected)) in expected.into_iter().enumerate() {
            let part = at + 1;
            assert_eq!(figures(file, part, op, failed), expected, "{op} {part}");
            assert_eq!(keys(file, part, op).len(), 6);
            let Value::Object(ops) = member(&parts(file)[part], "ops") else {
                panic!("ops is no object");
            };
            assert_eq!(ops.len(), 1, "a rate part holds its one operation");
        }
        let named = |key: &str| -> Vec<Value> {
            let held = parts(file).iter().map(|part| member(part, key).clone());
            held.collect()
        };
        assert_eq!(named("part"), names(which));
        assert_eq!(named("depth"), [0, 1, 4, 1, 4].map(Value::Integer));
        let begins = [1000, 6_021_010, 7_021_020, 8_021_030, 9_021_040];
        let ends = [6_021_000, 7_021_010, 8_021_020, 9_021_030, 10_021_040];
        assert_eq!(named("begin_us"), begins.map(Value::Integer));
        assert_eq!(
            named("end_us"),
            ends.map(Value::Integer),
            "each part's span as its file states it: six seconds and 20 milliseconds, then a second each"
        );
    }
    let whole = figures(device, 4, "write", "error")[5].clone();
    let longer = read(Which::Volume, &drained(1, 200_001, 10_271_040)).unwrap();
    let rated = figures(&recorded(&longer, &wire).0, 4, "write", "error");
    assert_eq!(
        (&rated[0], &rated[5]),
        (&Value::Integer(401), &whole),
        "a write that ends behind the part's second counts for no rate"
    );
}

/// A row that is not `ok` is counted under its file's word for it and gives no figure, for an operation, for
/// the large object and for a class. On the volume, the ten reads of the large object that last 3,680
/// microseconds or longer and the two of the first class that last 1,470 or longer are failed; on the wire,
/// the ten hits of the large object that last 5,460 or longer and the 236 of the last class that last 6,572 or
/// longer are lost. The large object's counts are its own, not its operation's, and each class's quantiles are
/// those of its counting rows.
#[test]
fn a_row_that_is_not_ok_is_counted_for_its_operation_its_size_and_its_class() {
    let slow = |op: &'static str, class: u8, us: u64| {
        let rows = format!("\"{op}\",{class},");
        move |line: &str| line.contains(&rows) && lasting(line) >= us
    };
    let (larges, firsts) = (slow("read", 2, 3680), slow("read", 0, 1470));
    let volume = failed(|_, line| larges(line) || firsts(line));
    let (larges, lasts) = (slow("hit", 2, 5460), slow("hit", 3, 6572));
    let wire = lost(|line| larges(line) || lasts(line));
    let volume = read(Which::Volume, &volume).unwrap();
    let wire = read(Which::Wire, &wire).unwrap();
    let (device, transport) = recorded(&volume, &wire);
    assert_eq!(
        figures(&device, 0, "read", "error")[..2],
        held([2199, 12].map(Some))
    );
    assert_eq!(
        large(&device, "read", "error"),
        held([680, 10, 3339, 3673].map(Some)),
        "the ranks 340 and 674 of the 680 reads left"
    );
    assert_eq!(
        figures(&transport, 0, "hit", "lost")[..2],
        held([1965, 246].map(Some))
    );
    assert_eq!(
        large(&transport, "hit", "lost"),
        held([680, 10, 4778, 5446].map(Some))
    );
    let hits = below((100, 2000, 2), [472, 577, 680, 236], [0, 0, 10, 236]);
    assert_eq!(classes(&transport, "hit", "lost"), hits);
    assert_eq!(hits[3], held([236, 236, 6334, 6524, 6566].map(Some)));
    let reads = below((1000, 1000, 1), [470, 577, 680, 472], [2, 0, 10, 0]);
    assert_eq!(classes(&device, "read", "error"), reads);
    assert_eq!(reads[0], held([470, 2, 1234, 1422, 1465].map(Some)));
}

/// An operation none of whose rows count holds its counts and `null` for each quantile and for its rate, and the
/// record stays one JSON value: with every row of the wire's open part lost, for its hits, their large object,
/// each class and its fills; and with the four rows of the wire's part at depth 4 lost, for that part's rate.
#[test]
fn an_operation_with_no_counting_row_holds_its_counts_and_no_figure() {
    let (volume, _) = fixture();
    let wire = read(Which::Wire, &lost(|_| true)).unwrap();
    let (_, transport) = recorded(&volume, &wire);
    let none = |lost: u64| held([Some(0), Some(lost), None, None, None, None]);
    assert_eq!(figures(&transport, 0, "hit", "lost"), none(2211));
    assert_eq!(figures(&transport, 0, "fill", "lost"), none(789));
    assert_eq!(
        large(&transport, "hit", "lost"),
        held([Some(0), Some(690), None, None])
    );
    let hits = COUNTS.map(|count| held([Some(0), Some(count), None, None, None]));
    assert_eq!(classes(&transport, "hit", "lost"), hits);
    let fills = fill_medians().map(|(count, _)| held([Some(0), Some(count), None, None, None]));
    assert_eq!(classes(&transport, "fill", "lost"), fills);
    let wire = read(Which::Wire, &hit_part_lost()).unwrap();
    let (_, transport) = recorded(&volume, &wire);
    assert_eq!(
        figures(&transport, 2, "hit", "lost"),
        none(4),
        "a rate part whose rows are all lost holds no rate"
    );
}

/// A part that holds no row of its operation still names it, with both counts 0 and no figure: the volume's
/// part `read-1` with its opening and its closing line alone. The seven lines stand, since no line reads a
/// part at depth 1.
#[test]
fn a_part_with_no_row_names_its_operation_with_no_figure() {
    let (whole, wire) = fixture();
    let text = samples(Which::Volume, 3);
    let opens = |line: &str| line.starts_with("{\"part\":\"read-1\",\"depth\"");
    let opening = text.lines().position(opens).expect("the part's opening");
    let kept = |(at, _): &(usize, &str)| !(opening + 1..=opening + 250).contains(at);
    let emptied: String = text
        .lines()
        .enumerate()
        .filter(kept)
        .map(|(_, line)| format!("{line}\n"))
        .collect();
    let volume = read(Which::Volume, &emptied).unwrap();
    let (device, _) = recorded(&volume, &wire);
    assert_eq!(
        figures(&device, 1, "read", "error"),
        held([Some(0), Some(0), None, None, None, None])
    );
    assert_eq!(keys(&device, 1, "read").len(), 6);
    let Value::Object(ops) = member(&parts(&device)[1], "ops") else {
        panic!("ops is no object");
    };
    assert_eq!(ops.len(), 1, "its one operation");
    let lines = |volume: &Raw| derive(&workload(), volume, &wire).text();
    assert_eq!(lines(&volume), lines(&whole));
    assert_eq!(lines(&volume).lines().count(), 7);
}

/// The open part of each file holds, under `lag_us`, the largest start of one of its rows behind its intended
/// send, and no rate part holds the member. The fixture's open rows start two microseconds behind their
/// intended sends in both files. A last open row that starts 40 microseconds later on the volume gives 42
/// under `volume` with the wire's 2 unmoved, and one that starts 70 later on the wire gives 72 under `wire`
/// with the volume's unmoved: the device's figure and the transport's stand apart.
#[test]
fn the_open_part_of_each_file_holds_its_largest_start_behind_an_intended_send() {
    let lag = |file: &Value, part: usize| {
        let Value::Object(held) = &parts(file)[part] else {
            panic!("a part is no object");
        };
        let found = held.iter().find(|(key, _)| key == "lag_us");
        found.map(|(_, value)| value.clone())
    };
    let (volume, wire) = fixture();
    let late = |which: Which, wait_us: u64| read(which, &waited(which, wait_us)).unwrap();
    for (volume, wire, expected) in [
        (&volume, &wire, [2, 2]),
        (&late(Which::Volume, 40), &wire, [42, 2]),
        (&volume, &late(Which::Wire, 70), [2, 72]),
    ] {
        let (device, transport) = recorded(volume, wire);
        let held = [lag(&device, 0), lag(&transport, 0)];
        assert_eq!(held, expected.map(|us| Some(Value::Integer(us))));
        for file in [&device, &transport] {
            let behind: Vec<_> = (1..5).map(|part| lag(file, part)).collect();
            assert_eq!(behind, [None, None, None, None], "no rate part holds it");
        }
    }
}

/// Each rate part of the wire holds, under `lost_share`, the share of its slot time that its lost exchanges
/// held, as a number of three decimals rounded up, and neither an open part nor a part of the volume holds the
/// member. The fixture's wire loses no exchange, and its four rate parts read 0.000. With the four slots of its
/// part `hit` held by four lost exchanges through the part's one second, that part reads 1.000 and the three
/// others stay. At depth 8 over six seconds, forty lost exchanges hold 40,000,000 of the part's 48,000,000
/// microseconds, five sixths, which reads 0.834, and a part at the twentieth a throughput line allows reads
/// 0.050 where a part a microsecond above it reads 0.051.
#[test]
fn each_rate_part_of_the_wire_holds_the_share_of_its_slot_time_that_lost_exchanges_held() {
    let shares = |file: &Value| -> Vec<Option<String>> {
        let share = |part: &Value| {
            let Value::Object(held) = part else {
                panic!("a part is no object");
            };
            let found = held.iter().find(|(key, _)| key == "lost_share");
            found.map(|(_, value)| match value {
                Value::Decimal(share) => share.clone(),
                other => panic!("{other:?} is no number of three decimals"),
            })
        };
        parts(file).iter().map(share).collect()
    };
    let read_as = |shares: [&str; 4]| -> Vec<Option<String>> {
        let shares = shares.into_iter().map(|share| Some(share.to_owned()));
        std::iter::once(None).chain(shares).collect()
    };
    let (volume, wire) = fixture();
    let (device, transport) = recorded(&volume, &wire);
    assert_eq!(shares(&device), [None, None, None, None, None]);
    assert_eq!(shares(&transport), read_as(["0.000"; 4]));
    let lost = read(Which::Wire, &hit_part_lost()).unwrap();
    let (_, transport) = recorded(&volume, &lost);
    assert_eq!(
        shares(&transport),
        read_as(["0.000", "1.000", "0.000", "0.000"])
    );

    let deep = workload_at(8, 6);
    let volume = samples_at(Which::Volume, 3, (8, 6));
    let volume = read_for(Which::Volume, &volume, &deep).unwrap();
    let rounds = (0..5).flat_map(|round| (0..8).map(move |slot| round * 1_000_000 + slot));
    let forty: Vec<u64> = rounds.collect();
    for (lost, share) in [
        (&forty[..], "0.834"),
        (&[0, 1, 5_600_000], "0.050"),
        (&[0, 1, 5_599_999], "0.051"),
    ] {
        let wire = read_for(Which::Wire, &lossy(lost, 0), &deep).unwrap();
        let record = text(&deep, &volume, &wire);
        let value = parse(record.as_bytes()).expect("the record is one JSON value");
        let transport = member(&value, "wire");
        assert_eq!(
            shares(transport),
            read_as(["0.000", share, "0.000", "0.000"])
        );
    }
}

/// The large object's two figures give its line, also where two classes hold its body: for the workload whose
/// second class holds the large object's body, the record's `large` member of the reads holds their p99 over
/// both classes, 3,677 microseconds, the one of the hits their median over both, 4,212, and the printed line
/// is their sum.
#[test]
fn the_large_object_s_figures_give_its_line_where_two_classes_hold_its_body() {
    let doubled = doubled();
    let taken = |which| read_for(which, &doubled_of(&samples(which, 3)), &doubled).unwrap();
    let (volume, wire) = (taken(Which::Volume), taken(Which::Wire));
    let record = text(&doubled, &volume, &wire);
    let value = parse(record.as_bytes()).expect("the record is one JSON value");
    let reads = large(member(&value, "volume"), "read", "error");
    let hits = large(member(&value, "wire"), "hit", "lost");
    assert_eq!(reads, held([1267, 0, 3056, 3677].map(Some)));
    assert_eq!(hits[..3], held([1267, 0, 4212].map(Some)));
    let verdict = derive(&doubled, &volume, &wire);
    let line = &verdict.lines()[3];
    assert_eq!(
        (line.name(), line.value()),
        ("hit-latency-large-p99", 3677 + 4212)
    );
}

/// The record takes the volume's file first and the wire's second. With the two exchanged it would hold the
/// wire's header and parts under `volume`: such a call, and one with one file twice, ends before a figure is
/// read.
#[test]
fn the_record_ends_where_the_files_stand_out_of_their_places() {
    let (volume, wire) = fixture();
    let ends = |first: &Raw, second: &Raw| {
        std::panic::catch_unwind(|| text(&workload(), first, second)).is_err()
    };
    assert!(ends(&wire, &volume), "the two files exchanged");
    assert!(ends(&volume, &volume), "the volume's file twice");
    assert!(ends(&wire, &wire), "the wire's file twice");
    assert!(!ends(&volume, &wire), "the pair in its places");
}

/// The record names the arm of the volume's run. For a run that held a read it is the default run's record
/// with two additions: the held read's byte in the volume's header, which stands as written, and the held
/// reads by outcome in the volume's open part, behind its `lag_us`. For a run that wrote nothing the volume
/// holds its header's `reads_only`, its three parts, the default run's figures of the reads and no row of a
/// write. The default run's record names neither.
#[test]
fn the_record_names_the_arm_of_the_volume_s_run() {
    let (default, wire) = fixture();
    let plain = text(&workload(), &default, &wire);
    assert!(!plain.contains("held_read") && !plain.contains("reads_only"));
    let holding = read(Which::Volume, &armed(Some((7, 2)), false)).unwrap();
    let large = "\"large_commands\":1,";
    let named = plain
        .replacen(
            large,
            &format!("{large}\"held_read_offset_bytes\":1073741824,"),
            1,
        )
        .replacen(
            "\"lag_us\":2,",
            "\"lag_us\":2,\"held_read\":{\"ok\":7,\"error\":2},",
            1,
        );
    assert_eq!(text(&workload(), &holding, &wire), named);
    let reads = read(Which::Volume, &armed(None, true)).unwrap();
    let record = text(&workload(), &reads, &wire);
    assert!(record.contains(&format!("{large}\"reads_only\":true,\"install_patches\"")));
    let ((volume, _), (whole, _)) = (recorded(&reads, &wire), recorded(&default, &wire));
    assert_eq!(
        parts(&volume)[1..],
        parts(&whole)[1..3],
        "the two read parts"
    );
    let reads_of = |file: &Value| member(member(&parts(file)[0], "ops"), "read").clone();
    assert_eq!(reads_of(&volume), reads_of(&whole));
    let none = held([Some(0), Some(0), None, None, None, None]);
    assert_eq!(figures(&volume, 0, "write", "error"), none);
}

/// The members a rate part of the wire holds for the regime's rule, as the record writes them, from their
/// texts: the two snapshots, the differences, the tenths and the word or `null`, with the cap and the reasons.
fn readings(
    bounds: [&str; 3],
    tenths: &str,
    cap: u64,
    (regime, reasons): (&str, &[&str]),
) -> String {
    let [begin, end, differences] = bounds;
    let reasons: Vec<String> = reasons
        .iter()
        .map(|reason| format!("\"{reason}\""))
        .collect();
    format!(
        "\"counters\":{{\"begin\":{begin},\"end\":{end},\"differences\":{differences}}},\
         \"tenths_bytes_per_s\":{tenths},\"cap_bytes_per_s\":{cap},\"regime\":{regime},\"reasons\":[{}]",
        reasons.join(",")
    )
}

/// Each rate part of the wire holds the readings the regime's rule reads, the two controls as the two
/// throughput parts, and the open part and the volume's parts none. The fixture's ports' counters stand still:
/// each part holds both snapshots as its two lines hold them and a rise of zero for each count, which each
/// snapshot holds. A part's ten tenths are its rows' body bytes of each tenth of its second over a tenth of
/// a second, in the window's order: the fixture's rows stand at equal gaps, a tenth of them in each tenth. The
/// tenths' bytes sum to the bytes the part's rate counts, and the least and the greatest tenth of the part
/// `hit`, the slower of the two hit parts, are the low and the high of the line `hit-throughput`. The caps are
/// the hits' and the fills', and no part names a regime: the controls for their depth, and `hit` and `fill`
/// for a count that did not rise and tenths that differ by more than a twentieth of their rate. The member
/// `allowance` holds the four values as given and each direction's cap, peak's term and threshold,
/// rounded down. The member `reference`, with the fixture's commit and patch set, follows `allowance` and
/// closes the record.
#[test]
fn each_rate_part_of_the_wire_holds_the_readings_of_the_regime_s_rule() {
    let (volume, wire) = fixture();
    let record = text(&workload(), &volume, &wire);
    let transport = recorded(&volume, &wire).1;
    let taped = taped(3);
    let still = r#"{"client":[0,0,0,0,0],"owner":[0,0,0,0,0]}"#;
    let depth = |name: &str| {
        format!(
            "the part {name} is a control: with one exchange in flight its depth, and not the allowance, \
             can hold its rate"
        )
    };
    let mut held = Vec::new();
    let parts = [
        ("hit-1", &taped.saturation, 250, 454_865_233),
        ("hit", &taped.saturation, 500, 454_865_233),
        ("fill-1", &taped.load, 250, 453_357_029),
        ("fill", &taped.load, 800, 453_357_029),
    ];
    for (at, (name, section, rows, cap)) in parts.into_iter().enumerate() {
        let counted: Vec<u64> = (1..=10)
            .map(|tenth| {
                bytes(section, tenth * rows / 10) - bytes(section, (tenth - 1) * rows / 10)
            })
            .collect();
        // The tenths' bytes sum to the bytes the record's rate counts over the part's one second.
        let op = if at < 2 { "hit" } else { "fill" };
        let rate = figures(&transport, at + 1, op, "lost")[5].clone();
        assert_eq!(rate, Value::Integer(counted.iter().sum()), "{name}");
        let tenths: Vec<u64> = counted.iter().map(|bytes| bytes * 10).collect();
        let (least, greatest) = (tenths.iter().min().unwrap(), tenths.iter().max().unwrap());
        let counter = if name.starts_with("hit") {
            "bw_in"
        } else {
            "bw_out"
        };
        let reasons = match name.ends_with("-1") {
            true => vec![depth(name)],
            false => vec![
                format!(
                    "the client port's {counter}_allowance_exceeded did not rise between the part's bounds"
                ),
                format!(
                    "the tenths differ by {} bytes a second, more than 1/20 of the part's rate of {}",
                    greatest - least,
                    bytes(section, rows)
                ),
            ],
        };
        assert!(20 * (greatest - least) > bytes(section, rows), "{name}");
        let reasons: Vec<&str> = reasons.iter().map(String::as_str).collect();
        let tenths = format!("{tenths:?}").replace(' ', "");
        let read = readings([still, still, still], &tenths, cap, ("null", &reasons));
        assert_eq!(record.matches(&read).count(), 1, "{name}: {read}");
        held.push((*least, *greatest));
    }
    assert_eq!(record.matches("\"counters\":").count(), 4);
    let verdict = derive(&workload(), &volume, &wire);
    let line = &verdict.lines()[5];
    let hit = (u128::from(held[1].0), u128::from(held[1].1));
    assert_eq!(
        (line.name(), (line.low(), line.high())),
        ("hit-throughput", hit)
    );
    let stated = "\"allowance\":{\"rule\":\"regime-by-counter-and-tenths\",\
                  \"sustained_bits_per_s\":3750000000,\"peak_bits_per_s\":15000000000,\"share\":[1,20],\
                  \"hit\":{\"cap_bytes_per_s\":454865233,\"peak_bytes_per_s\":1819460932,\
                  \"threshold_bytes_per_s\":909730466},\
                  \"fill\":{\"cap_bytes_per_s\":453357029,\"peak_bytes_per_s\":1813428116,\
                  \"threshold_bytes_per_s\":906714058}}";
    let reference =
        format!(",\"reference\":{{\"commit\":\"{COMMIT}\",\"patches\":\"{PATCHES}\"}}}}\n");
    // `allowance` stands ahead of the paired figures, and the reference ends the record.
    let closed = |record: &str, stated: &str| {
        record.contains(&[stated, ",\"paired\":{"].concat()) && record.ends_with(&reference)
    };
    assert!(closed(&record, stated), "{record}");
    // The four values are the ones given: another name, other rates and another share stand as given,
    // with the terms of those rates.
    let other = Given {
        sustained_bits: 1_000_000_000,
        peak_bits: 1_500_000_000,
        share: (3, 7),
        rule: "another rule".to_owned(),
    };
    let record = super::text(&workload(), &volume, &wire, &other, (COMMIT, PATCHES)).unwrap();
    let stated = "\"allowance\":{\"rule\":\"another rule\",\
                  \"sustained_bits_per_s\":1000000000,\"peak_bits_per_s\":1500000000,\"share\":[3,7],\
                  \"hit\":{\"cap_bytes_per_s\":121297395,\"peak_bytes_per_s\":181946093,\
                  \"threshold_bytes_per_s\":90973046},\
                  \"fill\":{\"cap_bytes_per_s\":120895207,\"peak_bytes_per_s\":181342811,\
                  \"threshold_bytes_per_s\":90671405}}";
    assert!(closed(&record, stated), "{record}");
    let caps = |cap: u64| {
        record
            .matches(&format!("\"cap_bytes_per_s\":{cap},\"regime\""))
            .count()
    };
    assert_eq!((caps(121_297_395), caps(120_895_207)), (2, 2));
    // A part with no counting row has no tenths: `null`, and no ten zeros.
    let lost = read(Which::Wire, &hit_part_lost()).unwrap();
    let record = text(&workload(), &volume, &lost);
    let reasons = [
        "the client port's bw_in_allowance_exceeded did not rise between the part's bounds",
        "the part holds no counting row that ends inside its saturation_s, so it has no rate and no tenths",
    ];
    let read = readings(
        [still, still, still],
        "null",
        454_865_233,
        ("null", &reasons),
    );
    assert_eq!(record.matches(&read).count(), 1, "{read}");
}

/// A part's rate and its tenths are taken over the workload's `saturation_s`, whatever the part spans: under a
/// span of two seconds a part whose rows end inside its first second, 250 large rows and one of each other
/// class in each tenth of that second, counts two such tenths in each of its first five tenths of the two
/// seconds, 602,847,610 bytes a second, and none in the five behind them, and its rate is half that,
/// 301,423,805. The share's reason names that rate, and no count of bytes.
#[test]
fn a_part_s_rate_and_tenths_stand_over_the_workload_s_span() {
    let longer = workload_at(4, 2);
    let fixture = |which| read_for(which, &samples_at(which, 3, (4, 2)), &longer).unwrap();
    let (volume, wire) = (fixture(Which::Volume), fixture(Which::Wire));
    let port = |bw_in: u64| Some([bw_in, 0, 0, 0, 0]);
    let bound = |client: Counts| Snapshot {
        client,
        owner: None,
    };
    let risen = [bound(port(7)), bound(port(12))];
    let made = counted(tenthed("hit", 4, false, [250; 10]), risen);
    let record = super::text(
        &longer,
        &volume,
        &with_part(wire, 2, made),
        &given(),
        (COMMIT, PATCHES),
    );
    let record = record.unwrap();
    let texts = [
        r#"{"client":[7,0,0,0,0],"owner":null}"#,
        r#"{"client":[12,0,0,0,0],"owner":null}"#,
        r#"{"client":[5,0,0,0,0],"owner":[null,null,null,null,null]}"#,
    ];
    let tenths = "[602847610,602847610,602847610,602847610,602847610,0,0,0,0,0]";
    let spread = "the tenths differ by 602847610 bytes a second, more than 1/20 of the part's rate of \
                  301423805";
    let read = readings(texts, tenths, 454_865_233, ("null", &[spread]));
    assert!(record.contains(&read), "{read}");
    assert!(record.contains("\"bytes_per_s\":301423805}"));
}

/// The record names a made part's regime from the part's own readings, or says in words why it names none, and
/// holds the part's rate uncapped. A part of 250 large rows a tenth counts 602,847,610 body bytes a second in
/// each tenth, above the hits' cap of 454,865,233 and under their threshold; one of 400 counts 964,364,110, at
/// or above the threshold; and tenths of 377 and of 378 large rows, 908,931,580 and 911,341,690, straddle it.
/// With the client port's inbound bandwidth count risen from 7 to 12 the first part names `baseline` and the
/// second `peak`; the third names none. A count that stands lower behind the part has no difference, beside
/// both of its snapshots as read, and a snapshot that holds none of a port is written as missing with each
/// difference of that port: no difference is written as zero for either. A
/// control, made at its depth of 1, names none and says that its rate stands above the cap, and no more than
/// its one reason where its rate stands under the cap and its greatest tenth above it; a part of fills reads
/// the outbound count and the fills' cap. A control is told by its place: in a record of files run at a
/// concurrency of 1, whose four rate parts all have the depth 1, `hit-1` and `fill-1` alone carry the
/// control's reason, and `hit` and `fill` the reason of a count that did not rise.
#[test]
fn the_record_names_a_made_part_s_regime_or_says_why_it_names_none() {
    let (volume, wire) = fixture();
    let made = |at: usize, part: Part, bounds: [Snapshot; 2]| {
        let wire = with_part(wire.clone(), at, counted(part, bounds));
        let transport = recorded(&volume, &wire).1;
        let op = if at > 2 { "fill" } else { "hit" };
        let rate = figures(&transport, at, op, "lost")[5].clone();
        (text(&workload(), &volume, &wire), rate)
    };
    let port = |bw_in: u64, bw_out: u64| Some([bw_in, bw_out, 1, 2, 3]);
    let bound = |client: Counts, owner: Counts| Snapshot { client, owner };
    let risen = [bound(port(7, 0), None), bound(port(12, 0), port(5, 5))];
    let stated = [
        r#"{"client":[7,0,1,2,3],"owner":null}"#,
        r#"{"client":[12,0,1,2,3],"owner":[5,5,1,2,3]}"#,
        r#"{"client":[5,0,0,0,0],"owner":[null,null,null,null,null]}"#,
    ];
    let tenths = |rate: u64| format!("{:?}", [rate; 10]).replace(' ', "");
    let hit = |large: [u64; 10]| tenthed("hit", 4, false, large);
    let (record, rate) = made(2, hit([250; 10]), risen);
    let read = readings(
        stated,
        &tenths(602_847_610),
        454_865_233,
        ("\"baseline\"", &[]),
    );
    assert!(record.contains(&read), "{read}");
    assert_eq!(
        rate,
        Value::Integer(602_847_610),
        "the rate stands uncapped"
    );
    let (record, _) = made(2, hit([400; 10]), risen);
    let read = readings(stated, &tenths(964_364_110), 454_865_233, ("\"peak\"", &[]));
    assert!(record.contains(&read), "{read}");
    let mut straddling = [377; 10];
    straddling[5..].fill(378);
    let (record, _) = made(2, hit(straddling), risen);
    let straddle = "the tenths straddle the threshold of 909730466 bytes a second, rounded down: the \
                    least, 908931580, stands under it and the greatest, 911341690, at or above it";
    let rates = "[908931580,908931580,908931580,908931580,908931580,911341690,911341690,911341690,\
                 911341690,911341690]";
    let read = readings(stated, rates, 454_865_233, ("null", &[straddle]));
    assert!(record.contains(&read), "{read}");
    // A reset count and a missing snapshot: no difference of the count, and no zero in its place.
    let reset = [bound(port(9, 4), port(1, 1)), bound(port(3, 6), port(1, 0))];
    let texts = [
        r#"{"client":[9,4,1,2,3],"owner":[1,1,1,2,3]}"#,
        r#"{"client":[3,6,1,2,3],"owner":[1,0,1,2,3]}"#,
        r#"{"client":[null,2,0,0,0],"owner":[0,null,0,0,0]}"#,
    ];
    let lower = "the client port's bw_in_allowance_exceeded stands lower behind the part than ahead of it, \
                 3 under 9, so its difference is missing";
    let (record, _) = made(2, hit([250; 10]), reset);
    let read = readings(texts, &tenths(602_847_610), 454_865_233, ("null", &[lower]));
    assert!(record.contains(&read), "{read}");
    let unread = [bound(None, port(1, 1)), bound(port(3, 6), None)];
    let texts = [
        r#"{"client":null,"owner":[1,1,1,2,3]}"#,
        r#"{"client":[3,6,1,2,3],"owner":null}"#,
        r#"{"client":[null,null,null,null,null],"owner":[null,null,null,null,null]}"#,
    ];
    let missing = "the client port's bw_in_allowance_exceeded is missing ahead of the part, so its \
                   difference is missing";
    let (record, _) = made(2, hit([250; 10]), unread);
    let read = readings(
        texts,
        &tenths(602_847_610),
        454_865_233,
        ("null", &[missing]),
    );
    assert!(record.contains(&read), "{read}");
    // A control above the cap, and a part of fills, whose direction is outbound.
    let control = [
        "the part hit-1 is a control: with one exchange in flight its depth, and not the allowance, can \
         hold its rate",
        "its rate stands 147982377 bytes a second above the cap of 454865233, which refutes nothing",
    ];
    let (record, rate) = made(1, tenthed("hit-1", 1, false, [250; 10]), risen);
    let read = readings(
        stated,
        &tenths(602_847_610),
        454_865_233,
        ("null", &control),
    );
    assert!(record.contains(&read), "{read}");
    assert_eq!(rate, Value::Integer(602_847_610));
    // A control whose rate stands under the cap and whose greatest tenth above it: nine tenths of 100 large
    // rows, 241,331,110 bytes a second each, and one of 250 give a rate of 277,482,760, and no excess.
    let mut uneven = [100; 10];
    uneven[0] = 250;
    let (record, rate) = made(1, tenthed("hit-1", 1, false, uneven), risen);
    let rates = "[602847610,241331110,241331110,241331110,241331110,241331110,241331110,241331110,\
                 241331110,241331110]";
    let read = readings(stated, rates, 454_865_233, ("null", &control[..1]));
    assert!(record.contains(&read), "{read}");
    assert_eq!(rate, Value::Integer(277_482_760));
    // At a concurrency of 1 every rate part has the depth 1, and the first of each operation is its control.
    let single = workload_at(1, 1);
    let run = |which| read_for(which, &samples_at(which, 3, (1, 1)), &single).unwrap();
    let record = super::text(
        &single,
        &run(Which::Volume),
        &run(Which::Wire),
        &given(),
        (COMMIT, PATCHES),
    );
    let record = record.unwrap();
    let count = |text: &str| record.matches(text).count();
    assert_eq!(count(" is a control: "), 2);
    for (control, counter) in [("hit-1", "bw_in"), ("fill-1", "bw_out")] {
        assert_eq!(count(&format!("the part {control} is a control: ")), 1);
        let still = format!(
            "the client port's {counter}_allowance_exceeded did not rise between the part's bounds"
        );
        assert_eq!(count(&still), 1, "{counter}");
    }
    let outbound = [bound(port(7, 0), port(0, 0)), bound(port(7, 2), port(0, 0))];
    let texts = [
        r#"{"client":[7,0,1,2,3],"owner":[0,0,1,2,3]}"#,
        r#"{"client":[7,2,1,2,3],"owner":[0,0,1,2,3]}"#,
        r#"{"client":[0,2,0,0,0],"owner":[0,0,0,0,0]}"#,
    ];
    let (record, _) = made(4, tenthed("fill", 4, true, [250; 10]), outbound);
    let read = readings(
        texts,
        &tenths(602_847_610),
        453_357_029,
        ("\"baseline\"", &[]),
    );
    assert!(record.contains(&read), "{read}");
}

/// Each part of the volume holds its two readings of the statistics page, `page_open` and `page_close`,
/// behind its other members and ahead of its operations, and no part of the wire holds either. For a file
/// that holds no page line each of the ten members states that, in the failed form. For a file with both
/// readings at every part the record is that record with each pair of members replaced by the part's own: the
/// stamps of the fixture's page lines, 6 and 5 microseconds ahead of the part's begin and 1 and 2 behind its
/// end, the sequence numbers 1 to 10 in the file's order, the counters with reads and writes apart, the four
/// exceeded times and each histogram's bins, with no member for a queue length and none that is a difference
/// of two readings. For a file whose first reading did not return each member holds its reason, and each part
/// behind the first holds its look as `page_look` behind them. For that file in the form the case wrote
/// ahead of the member `state`, the first unit's form, the record states no reading and no look of the file
/// and names the file's form under `page_lines` with the rule's word, `first-unit-form`.
#[test]
fn each_part_of_the_volume_holds_its_readings_of_the_statistics_page() {
    let (bare, wire) = fixture();
    let plain = text(&workload(), &bare, &wire);
    let unheld = r#""page_open":{"failed":"the file holds no page line"},"page_close":{"failed":"the file holds no page line"},"ops":"#;
    assert_eq!(plain.matches(unheld).count(), 5);
    let (volume, transport) = plain.split_once(",\"wire\":").unwrap();
    assert_eq!(volume.matches("\"page_").count(), 10);
    assert!(!transport.contains("page"));
    let spans = [
        (1000, 6_021_000),
        (6_021_010, 7_021_010),
        (7_021_020, 8_021_020),
        (8_021_030, 9_021_030),
        (9_021_040, 10_021_040),
    ];
    let page = |asked_us: u64, sequence: usize| {
        format!(
            r#"{{"asked_us":{asked_us},"returned_us":{},"sequence":{sequence},"read":{{"ops":11,"bytes":13,"time_us":15}},"write":{{"ops":12,"bytes":14,"time_us":16}},"exceeded":{{"volume_iops_us":17,"volume_throughput_us":18,"instance_iops_us":19,"instance_throughput_us":20}},"read_latency":[[0,128,5],[128,256,7]],"write_latency":[[256,512,9]]}}"#,
            asked_us + 1
        )
    };
    let mut expected = plain.clone();
    for (place, (begin_us, end_us)) in spans.into_iter().enumerate() {
        let members = format!(
            "\"page_open\":{},\"page_close\":{},\"ops\":",
            page(begin_us - 6, 2 * place + 1),
            page(end_us + 1, 2 * place + 2)
        );
        expected = expected.replacen(unheld, &members, 1);
    }
    let held = read(Which::Volume, &paged(&samples(Which::Volume, 3))).unwrap();
    assert_eq!(text(&workload(), &held, &wire), expected);
    // The file whose first reading did not return holds its rows a second on, behind that reading's
    // deadline: `late` is the record of those rows without page lines.
    let unanswered = "the reading asked at 994 did not return inside 1000000 microseconds";
    let words = ["not ended", "ended", "ended", "ended"];
    let stated = silent(&overdue(), ("unanswered", unanswered), words);
    let quiet = read(Which::Volume, &stated).unwrap();
    let late = text(
        &workload(),
        &read(Which::Volume, &overdue()).unwrap(),
        &wire,
    );
    let mut expected = late.clone();
    for (place, (begin_us, _)) in spans.into_iter().enumerate() {
        let (open, look) = match place {
            0 => (unanswered, String::new()),
            _ => (
                UNASKED,
                format!(
                    "\"page_look\":{{\"at_us\":{},\"command\":\"{}\"}},",
                    begin_us + 1_000_000 - 3,
                    words[place - 1]
                ),
            ),
        };
        let members = format!(
            "\"page_open\":{{\"failed\":\"{open}\"}},\"page_close\":{{\"failed\":\"{UNASKED}\"}},{look}\"ops\":"
        );
        expected = expected.replacen(unheld, &members, 1);
    }
    assert_eq!(text(&workload(), &quiet, &wire), expected);
    // The same file with no `state` in its failed lines, the form the case wrote ahead of that member: each
    // of the ten members states the reader's one reason, no part holds a look, and the volume names the
    // file's form between its header and its parts. No other record of this case holds that member.
    let unread = "the file's failed page lines hold no state, the form the raw volume case wrote ahead of that member, and no reading is read from it";
    let members = format!(
        "\"page_open\":{{\"failed\":\"{unread}\"}},\"page_close\":{{\"failed\":\"{unread}\"}},\"ops\":"
    );
    let named = ",\"page_lines\":\"first-unit-form\",\"parts\":[";
    let older = late
        .replace(unheld, &members)
        .replacen(",\"parts\":[", named, 1);
    let read_older = read(Which::Volume, &unstated(&stated)).unwrap();
    assert_eq!(text(&workload(), &read_older, &wire), older);
    for record in [&plain, &expected, &text(&workload(), &held, &wire)] {
        assert!(!record.contains("page_lines"));
    }
}

/// A volume's file of the first unit's form whose every reading returned a page holds no line that shows
/// its form, so the call names it. The record of a file so named is the record of the same rows with no
/// page line, with each page member in the failed form under the reader's reason for a named file and the
/// rule's word between the volume's header and its parts: no stamp, no sequence number, no counter and no
/// bin of the file's readings stands in the volume's member, and no part holds a look. So it is for the
/// file of a run that wrote nothing, whose three parts hold six members. The same file read with no name
/// is a second unit's for the reader, and its record keeps the page values and holds no `page_lines`.
///
/// The case rejects a reader that takes the call's name for nothing, under which the named file's record
/// states the page values and no word.
#[test]
fn a_file_that_the_call_names_as_the_first_unit_s_form_states_no_reading_where_every_read_returned()
{
    let wire = fixture().1;
    let unheld = r#""page_open":{"failed":"the file holds no page line"},"page_close":{"failed":"the file holds no page line"},"ops":"#;
    let reason = "the call names the file as the first unit's form, the form the raw volume case wrote ahead of the member state, and no reading is read from it";
    let members = format!(
        "\"page_open\":{{\"failed\":\"{reason}\"}},\"page_close\":{{\"failed\":\"{reason}\"}},\"ops\":"
    );
    let named = ",\"page_lines\":\"first-unit-form\",\"parts\":[";
    for (rows, parts) in [(samples(Which::Volume, 3), 5), (armed(None, true), 3)] {
        let bare = text(&workload(), &read(Which::Volume, &rows).unwrap(), &wire);
        assert_eq!(bare.matches(unheld).count(), parts);
        let expected = bare
            .replace(unheld, &members)
            .replacen(",\"parts\":[", named, 1);
        let held = paged(&rows);
        let record = text(&workload(), &read_named(&held).unwrap(), &wire);
        assert_eq!(record, expected);
        let (volume, _) = record.split_once(",\"wire\":").unwrap();
        for value in [
            "asked_us",
            "returned_us",
            "sequence",
            "exceeded",
            "read_latency",
            "page_look",
        ] {
            assert!(!volume.contains(value), "{value}");
        }
        assert_eq!(volume.matches("{\"failed\":").count(), 2 * parts);
        let unnamed = text(&workload(), &read(Which::Volume, &held).unwrap(), &wire);
        assert!(unnamed.contains("\"sequence\":1,") && !unnamed.contains("page_lines"));
    }
}

/// A list of a part's latencies takes its room as it grows, by a reservation that can fail. The record's
/// first list is of the 2,211 reads of the volume's open part, which asks at its 513th latency for the room
/// of 1,024: under an allocator that refuses a request of those 8,192 bytes no record is made and the
/// refusal names the 512 members the list holds, where a growth that cannot fail would end the process.
#[test]
fn a_list_of_latencies_that_finds_no_memory_ends_the_record() {
    let (volume, wire) = fixture();
    let (workload, given) = (workload(), given());
    let recorded = limited(8191, || {
        super::text(&workload, &volume, &wire, &given, (COMMIT, PATCHES))
    });
    assert_eq!(recorded, Err(Roomless(512)));
}

/// `text`, a wire's fixture file of seed 3, with the latencies of the open part's rows that ended `ok` run
/// the other way: of a class's `n` hits the one that lasts `100 + 2000 * c + 2 * j` lasts
/// `100 + 2000 * c + 2 * (n - 1 - j)`, and of the 789 fills the one that lasts `5000 + 2 * j` lasts
/// `5000 + 2 * (788 - j)`. Each class's hits and the fills together hold the latencies they held, so the
/// figures of the file's hits and of its fills stand, and a position's exchange is short where its read or
/// write is long.
fn against(text: &str) -> String {
    let turned = |line: &str| {
        let fields: Vec<&str> = line.split(',').collect();
        let intended = fields[0].trim_start_matches('[').parse::<u64>();
        let (least, rows) = match (fields[3], fields[4].parse::<usize>()) {
            ("\"hit\"", Ok(class)) => (100 + 2000 * class as u64, COUNTS[class]),
            _ => (5000, 789),
        };
        let end = intended.expect("a stamp") + 2 * least + 2 * (rows - 1) - lasting(line);
        let [intended, start, op, class] = [0, 1, 3, 4].map(|at| fields[at]);
        format!("{intended},{start},{end},{op},{class},\"ok\"]\n")
    };
    let rewritten = |(at, line): (usize, &str)| match line.ends_with(",\"ok\"]") {
        true if OPEN_ROWS.contains(&at) => turned(line),
        _ => format!("{line}\n"),
    };
    text.lines().enumerate().map(rewritten).collect()
}

/// The member `paired` of the two files' record, parsed: the word under `by`, the value under `unpaired`
/// and, for each row in the member's order, the row's name with its `[us, paired, left_out]`.
fn paired(volume: &Raw, wire: &Raw) -> (Value, Value, Vec<(String, [Value; 3])>) {
    let text = super::paired(&workload(), volume, wire).expect("the paired sums find memory");
    let value = parse(text.as_bytes()).expect("the member is one JSON value");
    let Value::Object(rows) = member(&value, "rows") else {
        panic!("rows is no object");
    };
    let stated = |(name, row): &(String, Value)| {
        let figures = ["us", "paired", "left_out"].map(|key| member(row, key).clone());
        (name.clone(), figures)
    };
    let (by, unpaired) = (member(&value, "by"), member(&value, "unpaired"));
    (
        by.clone(),
        unpaired.clone(),
        rows.iter().map(stated).collect(),
    )
}

/// The five latency rows as `paired` states them: the kind's first five rows by name, each with its
/// `[us, paired, left_out]`, `None` for a `null`.
fn rows(figures: [[Option<u64>; 3]; 5]) -> Vec<(String, [Value; 3])> {
    let named = ROWS[..5].iter().zip(figures);
    named
        .map(|(name, figures)| ((*name).to_owned(), held(figures)))
        .collect()
}

/// The pairing's word, which each pair states under `by`.
fn by_position() -> Value {
    Value::Text("tape-position".to_owned())
}

/// What `paired` states of the hits and of the large object for the volume's fixture file beside the wire's
/// file [`against`] it, where the volume's file holds every read and each read and hit ended `ok`.
const HITS: [[Option<u64>; 3]; 4] = [
    [Some(7845), Some(2211), Some(0)],
    [Some(10_821), Some(2211), Some(0)],
    [Some(11_020), Some(2211), Some(0)],
    [Some(8472), Some(690), Some(0)],
];

/// DERIVED, by the tape's position and not by rank: each of the five latency rows states the sum at the
/// nearest rank of its quantile over the sums of the two latencies at one tape position, with the positions
/// paired and those left out, and the member stands between `allowance` and `reference`. The wire's file is
/// the fixture's [`against`] the volume's. At one position a read of class `c` lasts `1000 + 1000 * c + j`
/// and its hit `100 + 2000 * c + 2 * (n - 1 - j)`, `j` counting the class's `n` rows, so the position's sum
/// is `1100 + 3000 * c + 2 * (n - 1) - j`: a class's sums are the `n` whole numbers from
/// `1100 + 3000 * c + n - 1` up, below the next class's. The classes hold 472, 577, 690 and 472 reads, and
/// their sums begin at 1,571, 4,676, 7,789 and 10,571. The 2,211 sums have the nearest ranks 1,106, 1,990
/// and 2,189: the 57th sum of the third class, 7,845, and the 251st and the 450th of the fourth, 10,821 and
/// 11,020. The large object's 690 sums have the rank 684: 7,789 + 683. A write lasts `9000 + j` and its fill
/// `5000 + 2 * (788 - j)`, so the 789 sums are the whole numbers from 14,788 up, and the rank 782 gives
/// 15,569. Each file's own quantiles are the fixture pair's: the reads' median of 3,056 and the hits' of
/// 4,212 sum to 7,268, so a figure made of the two files' quantiles is not the median of the sums.
#[test]
fn each_latency_row_states_the_sum_at_its_rank_over_the_positions_that_ended_ok_in_both_files() {
    let (volume, plain) = fixture();
    let wire = read(Which::Wire, &against(&samples(Which::Wire, 3))).unwrap();
    let [p50, p90, p99, large] = HITS;
    let fill = [Some(15_569), Some(789), Some(0)];
    assert_eq!(
        paired(&volume, &wire),
        (
            by_position(),
            Value::Null,
            rows([p50, p90, p99, large, fill])
        )
    );
    let (device, transport) = recorded(&volume, &wire);
    let plain = recorded(&volume, &plain).1;
    for op in ["hit", "fill"] {
        let stated = |file: &Value| figures(file, 0, op, "lost");
        assert_eq!(
            stated(&transport),
            stated(&plain),
            "the {op}s' figures stand"
        );
    }
    let medians = [
        &figures(&device, 0, "read", "error")[2],
        &figures(&transport, 0, "hit", "lost")[2],
    ];
    assert_eq!(medians, [&Value::Integer(3056), &Value::Integer(4212)]);
    let record = text(&workload(), &volume, &wire);
    let Value::Object(members) = parse(record.as_bytes()).expect("the record is one JSON value")
    else {
        panic!("the record is no object");
    };
    let names: Vec<&str> = members.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        ["kind", "volume", "wire", "allowance", "paired", "reference"]
    );
    let member = super::paired(&workload(), &volume, &wire).unwrap();
    assert!(
        record.contains(&format!(",\"paired\":{member},\"reference\":{{")),
        "the record holds the member as the rule's one function writes it"
    );
}

/// A position whose row ended otherwise in either file is left out and counted once, whichever file it is.
/// On the volume the read of the first class that lasts 1,000 microseconds and the ten reads of the fourth
/// class that last 4,462 or longer are failed. On the wire the 15 hits of the fourth class at the positions
/// of that class's last 15 reads, ten of them the failed ones, and the fill at the position of the shortest
/// write are lost, and the latencies of the rest run [`against`] the volume's. The hits' rows pair 2,195
/// positions and leave 16 out, where the volume's outcomes alone would leave 11 out and the wire's alone 15.
/// The sums left are 471 of the first class, from 1,571, the second's 577, the third's 690 and 457 of the
/// fourth, from 10,586, so the ranks 1,098, 1,976 and 2,174 give the 50th sum of the third class, 7,838,
/// and the 238th and the 436th of the fourth, 10,823 and 11,021. The large object's row loses none. The
/// fills' row leaves its greatest sum out, 15,576: the rank 781 of the 788 left gives 14,788 + 780.
#[test]
fn a_position_that_ended_ok_in_one_file_alone_is_left_out_and_counted() {
    let slow = |op: &'static str, class: u8, us: u64| {
        let rows = format!("\"{op}\",{class},");
        move |line: &str| line.contains(&rows) && lasting(line) >= us
    };
    let fourth = slow("read", 3, 4462);
    let first = |line: &str| line.contains("\"read\",0,") && lasting(line) == 1000;
    let volume = failed(|_, line| fourth(line) || first(line));
    let fourth = slow("hit", 3, 7014);
    let shortest = |line: &str| line.contains("\"fill\",") && lasting(line) == 5000;
    let wire = against(&lost(|line| fourth(line) || shortest(line)));
    let volume = read(Which::Volume, &volume).unwrap();
    let wire = read(Which::Wire, &wire).unwrap();
    let ended = |part: &Part| part.samples().iter().filter(|row| !row.ok()).count();
    assert_eq!((ended(volume.open()), ended(wire.open())), (11, 16));
    assert_eq!(
        paired(&volume, &wire),
        (
            by_position(),
            Value::Null,
            rows([
                [Some(7838), Some(2195), Some(16)],
                [Some(10_823), Some(2195), Some(16)],
                [Some(11_021), Some(2195), Some(16)],
                [Some(8472), Some(690), Some(0)],
                [Some(15_568), Some(788), Some(1)],
            ])
        )
    );
}

/// The volume's file of a run that wrote nothing holds the reads of the open section alone, and its row `i`
/// is paired with the wire's row at the tape's read `i`: the hits' rows state the figures of the default
/// run's pair, whose reads last the same, and the fills' row states no figure, with none of its 789
/// positions paired. A pairing by each file's own index would add a fill's latency to a read's from the
/// tape's first write on. A run that held a read pairs as the default run does: its held reads are no rows
/// and enter neither count.
#[test]
fn a_file_of_a_run_that_wrote_nothing_pairs_each_read_at_its_tape_position() {
    let wire = read(Which::Wire, &against(&samples(Which::Wire, 3))).unwrap();
    let [p50, p90, p99, large] = HITS;
    let reads = read(Which::Volume, &armed(None, true)).unwrap();
    assert_eq!(reads.open().samples().len(), 2211);
    assert_eq!(
        paired(&reads, &wire),
        (
            by_position(),
            Value::Null,
            rows([p50, p90, p99, large, [None, Some(0), Some(789)]])
        )
    );
    let held = read(Which::Volume, &armed(Some((3, 1)), false)).unwrap();
    let fill = [Some(15_569), Some(789), Some(0)];
    assert_eq!(
        paired(&held, &wire),
        (
            by_position(),
            Value::Null,
            rows([p50, p90, p99, large, fill])
        )
    );
}

/// The map from the volume's rows to their tape positions is checked: a volume's open part of another count
/// of rows than the positions its run holds pairs no row. Each figure is `null`, each row leaves all of its
/// positions out, and `unpaired` states the reason's word with the two counts that differ: for the default
/// run's file with its last row gone, 2,999 rows at 3,000 positions; for the file of a run that wrote
/// nothing with its first read gone, 2,210 rows at 2,211 positions, whose rows would each stand one read
/// early; and for the default run's file with a row more, 3,001 rows at 3,000 positions, which a check
/// from below alone would pair.
#[test]
fn a_volume_s_open_part_of_another_count_of_rows_than_its_positions_pairs_no_row() {
    let (volume, wire) = fixture();
    let reads = read(Which::Volume, &armed(None, true)).unwrap();
    let resized = |raw: &Raw, rows: Vec<Sample>| {
        let open = raw.open();
        let open = part("open", 0, (open.begin_us(), open.end_us()), rows);
        with_part(raw.clone(), 0, open)
    };
    let unpaired = |volume_rows: u64, positions: u64| {
        let counts = [("volume_rows", volume_rows), ("positions", positions)];
        let counts = counts.map(|(name, count)| (name.to_owned(), Value::Integer(count)));
        let reason = Value::Text("row-count".to_owned());
        let stated = [vec![("reason".to_owned(), reason)], counts.to_vec()].concat();
        let left_out =
            [2211, 2211, 2211, 690, 789].map(|positions| [None, Some(0), Some(positions)]);
        (by_position(), Value::Object(stated), rows(left_out))
    };
    let (every, read_alone) = (volume.open().samples(), reads.open().samples());
    let short = resized(&volume, every[..2999].to_vec());
    assert_eq!(paired(&short, &wire), unpaired(2999, 3000));
    let early = resized(&reads, read_alone[1..].to_vec());
    assert_eq!(paired(&early, &wire), unpaired(2210, 2211));
    let long = resized(&volume, [every, &every[..1]].concat());
    assert_eq!(paired(&long, &wire), unpaired(3001, 3000));
}

/// A paired sum is stated whole. With every open row of both fixture files started 2^63 microseconds behind
/// the fixture's start, each latency is 2^63 longer and each sum stands 2^64 above the fixture pair's, past
/// the greatest `u64`: the median of the hits' sums is 7,268 + 2^64. The member's text is read as written,
/// since the cases' reader takes no number above 64 bits.
#[test]
fn a_paired_sum_that_passes_64_bits_is_stated_whole() {
    let late = |which| read(which, &held_back(which, 1 << 63)).expect("the long waits are read");
    let member = super::paired(&workload(), &late(Which::Volume), &late(Which::Wire));
    let median = "\"hit-latency-p50\":{\"us\":18446744073709558884,\"paired\":2211,\"left_out\":0}";
    assert!(member.unwrap().contains(median));
}

/// The sums of a row's paired positions take their room as they grow, by a reservation that can fail. The
/// 2,211 sums of the hits' rows, of 16 bytes each, ask at the 2,049th for the room of 4,096: under an
/// allocator that refuses a request of those 65,536 bytes the member is not written and the refusal names
/// the 2,048 sums the list holds, where a growth that cannot fail would end the process, and under one that
/// takes them the member stands. The record ends with the member's refusal: each list of a file's
/// latencies, of 8 bytes a row, asks for 32,768 bytes at the most and is taken under that limit.
#[test]
fn the_paired_sums_that_find_no_memory_end_the_record() {
    let (volume, wire) = fixture();
    let (workload, given) = (workload(), given());
    let stated = |limit: usize| limited(limit, || super::paired(&workload, &volume, &wire));
    assert_eq!(stated(65_535), Err(Roomless(2048)));
    let member = stated(65_536).expect("the sums find memory");
    let hits = "\"hit-latency-p50\":{\"us\":7268,\"paired\":2211,\"left_out\":0}";
    assert!(
        member.contains(hits),
        "the fixture pair's latencies run together, and the median sum is the two medians' sum"
    );
    let record = limited(65_535, || {
        super::text(&workload, &volume, &wire, &given, (COMMIT, PATCHES))
    });
    assert_eq!(record, Err(Roomless(2048)));
}
