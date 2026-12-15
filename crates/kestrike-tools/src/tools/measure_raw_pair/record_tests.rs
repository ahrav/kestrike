//! The record's case: one JSON object with both headers and each part's figures, read back with the measure
//! reader and compared with the fixture's layout.

use super::text;
use crate::measure::reader::{Value, parse};
use crate::tools::measure_raw_pair::derive::tests::{COUNTS, fill_medians, hit_median, lost};
use crate::tools::measure_raw_pair::raw::tests::{drained, read, samples, taped, workload};
use crate::tools::measure_raw_pair::raw::{Raw, Which};

fn member<'v>(value: &'v Value, key: &str) -> &'v Value {
    let Value::Object(members) = value else {
        panic!("{key} is asked of no object");
    };
    let found = members.iter().find(|(name, _)| name == key);
    &found.unwrap_or_else(|| panic!("no member {key}")).1
}

/// The figures of one operation in one part: `[ok, failed, p50_us, p90_us, p99_us, bytes_per_s]`.
fn figures(file: &Value, part: usize, op: &str, failed: &str) -> [Value; 6] {
    let Value::Array(parts) = member(file, "parts") else {
        panic!("parts is no array");
    };
    let held = member(member(&parts[part], "ops"), op);
    ["ok", failed, "p50_us", "p90_us", "p99_us", "bytes_per_s"].map(|key| member(held, key).clone())
}

/// The record holds the kind, each file's header as written and five parts in the file's order. A part of the
/// open section holds both operations with no rate, its reads and hits with the large object's count, median
/// and p99, and a rate part its one operation with its rate: every rate row of the fixture lasts half its gap,
/// and the volume's 1,000 reads at depth 4 carry their classes' body bytes in one second. The hits and the
/// fills of the wire's open part hold each class's count and median, the medians the latency lines add, with
/// no median for a class whose rows are all lost. A row that is not `ok` is counted under its file's word for
/// it.
#[test]
fn the_record_holds_both_headers_and_each_part_s_figures() {
    let fixture = |which| read(which, &samples(which, 3)).unwrap();
    let (volume, wire) = (fixture(Which::Volume), fixture(Which::Wire));
    let record = text(&workload(), &volume, &wire);
    assert!(
        record.ends_with("}\n") && record.lines().count() == 1,
        "one line"
    );
    let value = parse(record.as_bytes()).expect("the record is one JSON value");
    assert_eq!(member(&value, "kind"), &Value::Text("io2".to_owned()));
    let (device, transport) = (member(&value, "volume"), member(&value, "wire"));
    assert_eq!(
        member(device, "header"),
        &parse(volume.header().as_bytes()).unwrap()
    );
    assert_eq!(
        member(transport, "header"),
        &parse(wire.header().as_bytes()).unwrap()
    );
    let whole = |numbers: [u64; 5]| {
        let mut values = numbers.map(Value::Integer).to_vec();
        values.push(Value::Null);
        values
    };
    assert_eq!(
        figures(device, 0, "read", "error").to_vec(),
        whole([2211, 0, 3056, 4250, 4449])
    );
    assert_eq!(
        figures(device, 0, "write", "error").to_vec(),
        whole([789, 0, 9394, 9710, 9781])
    );
    assert_eq!(
        figures(transport, 0, "hit", "lost").to_vec(),
        whole([2211, 0, 4212, 6600, 6998])
    );
    assert_eq!(
        figures(transport, 0, "fill", "lost").to_vec(),
        whole([789, 0, 5788, 6420, 6562])
    );
    let Value::Array(opened) = member(device, "parts") else {
        panic!("parts is no array");
    };
    let large = |file: &Value, op: &str| {
        let Value::Array(parts) = member(file, "parts") else {
            panic!("parts is no array");
        };
        let held = member(member(member(&parts[0], "ops"), op), "large");
        ["ok", "p50_us", "p99_us"].map(|key| member(held, key).clone())
    };
    assert_eq!(large(device, "read"), [690, 3344, 3683].map(Value::Integer));
    assert_eq!(
        large(transport, "hit"),
        [690, 4788, 5466].map(Value::Integer)
    );
    let Value::Object(writes) = member(member(&opened[0], "ops"), "write") else {
        panic!("the writes are no object");
    };
    assert!(
        writes.iter().all(|(key, _)| key != "large"),
        "the writes hold no large figures"
    );
    let classes = |file: &Value, op: &str| {
        let Value::Array(parts) = member(file, "parts") else {
            panic!("parts is no array");
        };
        let Value::Array(classes) = member(member(member(&parts[0], "ops"), op), "classes") else {
            panic!("classes is no array");
        };
        let figures = |class: &Value| ["ok", "p50_us"].map(|key| member(class, key).clone());
        classes.iter().map(figures).collect::<Vec<_>>()
    };
    let hits = [0, 1, 2, 3].map(|class| [COUNTS[class], hit_median(class)].map(Value::Integer));
    assert_eq!(classes(transport, "hit"), hits);
    let fills = fill_medians().map(|(count, median)| [count, median].map(Value::Integer));
    assert_eq!(classes(transport, "fill"), fills);
    let Value::Object(reads) = member(member(&opened[0], "ops"), "read") else {
        panic!("the reads are no object");
    };
    assert!(
        reads.iter().chain(writes).all(|(key, _)| key != "classes"),
        "the volume's rows hold no figures by class"
    );
    let Value::Array(rated) = member(transport, "parts") else {
        panic!("parts is no array");
    };
    let Value::Object(rated) = member(member(&rated[2], "ops"), "hit") else {
        panic!("the hits are no object");
    };
    assert!(
        rated.iter().all(|(key, _)| key != "classes"),
        "a rate part holds no figures by class"
    );
    let lost = lost(|line| line.contains("\"hit\",0,"));
    let lost = text(&workload(), &volume, &read(Which::Wire, &lost).unwrap());
    let lost = parse(lost.as_bytes()).unwrap();
    let mut without = hits.to_vec();
    without[0] = [Value::Integer(0), Value::Null];
    assert_eq!(
        classes(member(&lost, "wire"), "hit"),
        without,
        "a class whose hits are all lost holds no median"
    );
    let failed = samples(Which::Volume, 3).replacen("\"ok\"", "\"error\"", 1);
    let failed = text(&workload(), &read(Which::Volume, &failed).unwrap(), &wire);
    let failed = parse(failed.as_bytes()).unwrap();
    assert_eq!(
        figures(member(&failed, "volume"), 0, "read", "error")[..2],
        [2210, 1].map(Value::Integer),
        "the first read counted as an error"
    );
    let bodies = [8192u64, 15_743, 241_011, 8076];
    let section = taped(3).saturation;
    let bytes: u64 = (0..1000).map(|k| bodies[section[k % section.len()]]).sum();
    let rated = [1000, 0, 500, 500, 500, bytes].map(Value::Integer);
    assert_eq!(figures(device, 2, "read", "error"), rated);
    let quarter: u64 = (0..250).map(|k| bodies[section[k % section.len()]]).sum();
    assert_eq!(
        figures(device, 1, "read", "error"),
        [250, 0, 2000, 2000, 2000, quarter].map(Value::Integer)
    );
    let Value::Array(parts) = member(device, "parts") else {
        panic!("parts is no array");
    };
    let named: Vec<_> = parts
        .iter()
        .map(|part| (member(part, "part").clone(), member(part, "depth").clone()))
        .collect();
    let order =
        ["open", "read-1", "read", "write-1", "write"].map(|name| Value::Text(name.to_owned()));
    assert_eq!(
        named,
        order
            .into_iter()
            .zip([0, 1, 4, 1, 4].map(Value::Integer))
            .collect::<Vec<_>>()
    );
    let Value::Object(ops) = member(&parts[2], "ops") else {
        panic!("ops is no object");
    };
    assert_eq!(ops.len(), 1, "a rate part holds its one operation");
    let whole = figures(device, 4, "write", "error")[5].clone();
    let longer = read(Which::Volume, &drained(1, 200_001, 10_271_040)).unwrap();
    let longer = parse(text(&workload(), &longer, &wire).as_bytes()).unwrap();
    let rated = figures(member(&longer, "volume"), 4, "write", "error");
    assert_eq!(
        (&rated[0], &rated[5]),
        (&Value::Integer(401), &whole),
        "a write that ends behind the part's second counts for no rate"
    );
}

/// The record takes the volume's file first and the wire's second. With the two exchanged it would hold the
/// wire's header and parts under `volume`: such a call, and one with one file twice, ends before a figure is
/// read.
#[test]
fn the_record_ends_where_the_files_stand_out_of_their_places() {
    let fixture = |which| read(which, &samples(which, 3)).unwrap();
    let (volume, wire) = (fixture(Which::Volume), fixture(Which::Wire));
    let ends = |first: &Raw, second: &Raw| {
        std::panic::catch_unwind(|| text(&workload(), first, second)).is_err()
    };
    assert!(ends(&wire, &volume), "the two files exchanged");
    assert!(ends(&volume, &volume), "the volume's file twice");
    assert!(ends(&wire, &wire), "the wire's file twice");
    assert!(!ends(&volume, &wire), "the pair in its places");
}
