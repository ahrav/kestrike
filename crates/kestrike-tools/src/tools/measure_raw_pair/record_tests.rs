//! The record's cases: one JSON object with both headers and each part's figures, read back with the measure
//! reader and compared with the fixture's layout.

use crate::measure::reader::{Value, parse};
use crate::measure::workload::Workload;
use crate::tools::measure_raw_pair::derive::derive;
use crate::tools::measure_raw_pair::derive::tests::{
    COUNTS, above_figures, doubled, doubled_of, failed, fill_medians, hit_part_lost, lasting,
    lossy, lost, nearest, waited,
};
use crate::tools::measure_raw_pair::raw::tests::{
    COMMIT, PATCHES, UNASKED, armed, drained, overdue, paged, read, read_for, samples, samples_at,
    silent, taped, unstated, workload, workload_at,
};
use crate::tools::measure_raw_pair::raw::{Raw, Which};

/// The record of the two files under the fixture's reference: the fixture headers' commit and patch set.
fn text(workload: &Workload, volume: &Raw, wire: &Raw) -> String {
    super::text(workload, volume, wire, (COMMIT, PATCHES))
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
/// part holds its one operation with its rate: every rate row of the fixture lasts half its gap, and each part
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
    // The reference is the record's last member, behind the three it held before.
    let reference =
        format!(",\"reference\":{{\"commit\":\"{COMMIT}\",\"patches\":\"{PATCHES}\"}}}}\n");
    assert!(record.starts_with("{\"kind\":\"io2\",\"volume\":{") && record.ends_with(&reference));
    let other = super::text(&workload(), &volume, &wire, (PATCHES, COMMIT));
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
    for (file, which, rows) in [
        (device, Which::Volume, [250, 1000, 250, 400]),
        (transport, Which::Wire, [250, 500, 250, 800]),
    ] {
        let [below, above] = which.ops();
        let failed = which.failed();
        let expected = [
            (below, rated(rows[0], 2000, saturation)),
            (below, rated(rows[1], 500_000 / rows[1], saturation)),
            (above, rated(rows[2], 2000, load)),
            (above, rated(rows[3], 500_000 / rows[3], load)),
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

/// Each part of the volume holds its two readings of the statistics page, `page_open` and `page_close`,
/// behind its other members and ahead of its operations, and no part of the wire holds either. For a file
/// that holds no page line each of the ten members states that, in the failed form. For a file with both
/// readings at every part the record is that record with each pair of members replaced by the part's own: the
/// stamps of the fixture's page lines, 6 and 5 microseconds ahead of the part's begin and 1 and 2 behind its
/// end, the sequence numbers 1 to 10 in the file's order, the counters with reads and writes apart, the four
/// exceeded times and each histogram's bins, with no member for a queue length and none that is a difference
/// of two readings. For a file whose first reading did not return each member holds its reason, and each part
/// behind the first holds its look as `page_look` behind them. For that file in the form the case wrote
/// ahead of the member `state` the record states no reading and no look of the file and names the file's
/// form under `page_lines`.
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
