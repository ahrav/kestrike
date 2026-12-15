//! The record's cases: one JSON object with both headers and each part's figures, read back with the measure
//! reader and compared with the fixture's layout.

use super::text;
use crate::measure::reader::{Value, parse};
use crate::tools::measure_raw_pair::derive::derive;
use crate::tools::measure_raw_pair::derive::tests::{
    COUNTS, failed, fill_medians, hit_median, hit_part_lost, lasting, lost,
};
use crate::tools::measure_raw_pair::raw::tests::{drained, read, samples, taped, workload};
use crate::tools::measure_raw_pair::raw::{Raw, Which};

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

/// The figures by class of the hits or the fills of the wire's open part: `[ok, lost, p50_us]` for each class.
fn classes(file: &Value, op: &str) -> Vec<[Value; 3]> {
    let Value::Array(classes) = member(member(member(&parts(file)[0], "ops"), op), "classes")
    else {
        panic!("classes is no array");
    };
    let figures = |class: &Value| ["ok", "lost", "p50_us"].map(|key| member(class, key).clone());
    classes.iter().map(figures).collect()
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
/// the wire's hits and fills with each class's counts and median, the medians the latency lines add. A rate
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
    let hits = [0, 1, 2, 3].map(|class| held([COUNTS[class], 0, hit_median(class)].map(Some)));
    assert_eq!(classes(transport, "hit"), hits);
    let fills = fill_medians().map(|(count, median)| held([count, 0, median].map(Some)));
    assert_eq!(classes(transport, "fill"), fills);
    let plain = ["ok", "error", "p50_us", "p90_us", "p99_us", "bytes_per_s"];
    assert_eq!(keys(device, 0, "read"), [&plain[..], &["large"]].concat());
    assert_eq!(
        keys(device, 0, "write"),
        plain,
        "no large figures, and none by class on the volume"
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
/// longer are lost. The large object's counts are its own, not its operation's.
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
    let mut hits = [0, 1, 2, 3].map(|class| [COUNTS[class], 0, hit_median(class)].map(Some));
    hits[2] = [680, 10, 4778].map(Some);
    hits[3] = [236, 236, 6334].map(Some);
    assert_eq!(classes(&transport, "hit"), hits.map(held));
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
    let hits = COUNTS.map(|count| held([Some(0), Some(count), None]));
    assert_eq!(classes(&transport, "hit"), hits);
    let fills = fill_medians().map(|(count, _)| held([Some(0), Some(count), None]));
    assert_eq!(classes(&transport, "fill"), fills);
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
