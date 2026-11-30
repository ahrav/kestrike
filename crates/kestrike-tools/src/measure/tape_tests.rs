use std::collections::{BTreeMap, BTreeSet};
use std::io;

use super::{TapeError, classes, draw, offset_us, open_rows, write};
use crate::measure::reader::{Value, parse};
use crate::measure::workload::Workload;

fn workload(population: u64, weights: &str, rate: u64, share: &str, seeds: &str) -> Workload {
    let count = weights.split(',').count();
    let sizes = vec!["4096"; count].join(",");
    let text = format!(
        concat!(
            r#"{{"kind":"k\"1","inputs":[],"sizes":{{"object_bytes":[{sizes}],"metadata_bytes":[{sizes}],"#,
            r#""weights":[{weights}],"large_object_bytes":4096,"volume_gib":1,"population_objects":{population},"#,
            r#""keys":"uniform"}},"rates":{{"concurrency":1,"requests_per_second":{rate},"miss_share":{share},"#,
            r#""raw_flush":true}},"durations":{{"steady_s":3,"saturation_s":1,"restart_span_s":2,"#,
            r#""refill_cap_s":1}},"seeds":[{seeds}]}}"#
        ),
        sizes = sizes,
        weights = weights,
        population = population,
        rate = rate,
        share = share,
        seeds = seeds,
    );
    Workload::read(text.as_bytes()).expect("the made workload reads")
}

fn tape(workload: &Workload, seed: u64) -> String {
    let mut out = Vec::new();
    write(workload, seed, &mut out).expect("the tape is written");
    String::from_utf8(out).expect("the tape is UTF-8")
}

fn sections(tape: &str) -> BTreeMap<String, Vec<Vec<Value>>> {
    let mut sections: BTreeMap<String, Vec<Vec<Value>>> = BTreeMap::new();
    let mut current = String::new();
    for line in tape.lines().skip(1) {
        match parse(line.as_bytes()).expect("each line is JSON") {
            Value::Object(members) => match &members[0] {
                (key, Value::Text(name)) if key == "section" => current = name.clone(),
                other => panic!("a section line opens with its name: {other:?}"),
            },
            Value::Array(row) => sections.entry(current.clone()).or_default().push(row),
            other => panic!("a tape line is a section line or a row: {other:?}"),
        }
    }
    sections
}

fn integer(value: &Value) -> u64 {
    match value {
        Value::Integer(value) => *value,
        other => panic!("{other:?} is no integer"),
    }
}

#[test]
fn draw_is_the_first_splitmix64_output_of_its_state() {
    assert_eq!(draw(0, 0, 0), 0xE220_A839_7B1D_CDAF);
    assert_eq!(draw(u64::MAX, 0, 1), draw(0, 0, 0));
    assert_eq!(draw(5, 2, 7), draw(5 + (2 << 40) + 7, 0, 0));
    assert_eq!(draw(0, 1 << 24, 0), draw(0, 0, 0));
}

#[test]
fn the_open_schedule_is_floor_of_i_times_a_million_over_the_rate() {
    assert_eq!(offset_us(0, 3), 0);
    assert_eq!(offset_us(1, 3), 333_333);
    assert_eq!(offset_us(2, 3), 666_666);
    assert_eq!(offset_us(3, 3), 1_000_000);
    assert_eq!(offset_us(86_399_999_999, 1_000_000), 86_399_999_999);
    assert_eq!(offset_us(86_399_999_999, 999_999), 86_400_086_399);
}

fn expected_class(weights: &[u64], seed: u64, key: u64) -> u64 {
    let point = draw(seed, 4, key) % weights.iter().sum::<u64>();
    let mut sum = 0;
    for (class, weight) in weights.iter().enumerate() {
        sum += weight;
        if point < sum {
            return class as u64;
        }
    }
    unreachable!("the point lies below the sum")
}

#[test]
fn one_workload_and_one_seed_give_one_tape_and_another_seed_another() {
    let made = workload(50, "1,2", 7, "0.3", "4,9");
    assert_eq!(tape(&made, 4), tape(&made, 4));
    assert_ne!(tape(&made, 4), tape(&made, 9));
}

#[test]
fn the_header_and_section_lines_hold_their_keys_in_order() {
    let made = workload(5, "1,2", 7, "0.3", "4,9");
    let text = tape(&made, 9);
    let lines: Vec<&str> = text.lines().collect();
    let header = format!(
        "{{\"form\":1,\"kind\":\"k\\\"1\",\"seed\":9,\"workload_sha256\":\"{}\"}}",
        made.sha256()
    );
    assert_eq!(lines[0], header);
    assert_eq!(lines[1], "{\"section\":\"load\",\"rows\":5}");
    assert_eq!(lines[7], "{\"section\":\"open\",\"rows\":21,\"rate\":7}");
    assert_eq!(lines[29], "{\"section\":\"saturation\",\"rows\":5}");
    assert_eq!(lines.len(), 35);
    assert!(text.ends_with('\n') && !text.contains(' ') && !text.contains("\n\n"));
}

#[test]
fn the_load_section_fills_each_key_once_in_order() {
    let made = workload(40, "2,0,3", 5, "0", "1");
    let load = &sections(&tape(&made, 1))["load"];
    assert_eq!(load.len(), 40);
    for (key, row) in load.iter().enumerate() {
        let key = key as u64;
        let class = Value::Integer(expected_class(&[2, 0, 3], 1, key));
        let fill = vec![
            Value::Null,
            Value::Text("fill".into()),
            Value::Integer(key),
            class,
            Value::Integer(1),
        ];
        assert_eq!(*row, fill);
    }
}

#[test]
fn the_open_section_follows_the_schedule_and_misses_each_new_key_once() {
    let (population, rate, seed) = (30, 11, 3);
    let made = workload(population, "1,1", rate, "0.25", "3");
    assert_eq!(open_rows(&made), rate * 3);
    let open = &sections(&tape(&made, seed))["open"];
    assert_eq!(open.len() as u64, rate * 3);
    let mut misses = 0;
    for (i, row) in open.iter().enumerate() {
        let i = i as u64;
        assert_eq!(integer(&row[0]), i * 1_000_000 / rate, "row {i}");
        assert_eq!(row[1], Value::Text("get".into()));
        let key = integer(&row[2]);
        if draw(seed, 1, i) % 100 < 25 {
            assert_eq!(key, population + misses, "row {i} misses the next new key");
            misses += 1;
        } else {
            assert_eq!(key, draw(seed, 2, i) % population, "row {i}");
        }
        assert_eq!(integer(&row[3]), expected_class(&[1, 1], seed, key));
        assert_eq!(row[4], Value::Integer(1));
    }
    assert!(misses > 0 && misses < rate * 3, "{misses} misses");
}

#[test]
fn a_miss_share_of_zero_draws_every_key_below_the_population() {
    let made = workload(6, "1", 100, "0", "2");
    let open = &sections(&tape(&made, 2))["open"];
    assert!(open.iter().all(|row| integer(&row[2]) < 6));
}

#[test]
fn the_saturation_section_draws_its_keys_with_the_third_stream() {
    let made = workload(25, "3,1", 2, "0.5", "8");
    let saturation = &sections(&tape(&made, 8))["saturation"];
    assert_eq!(saturation.len(), 25);
    for (i, row) in saturation.iter().enumerate() {
        assert_eq!(row[0], Value::Null);
        assert_eq!(row[1], Value::Text("get".into()));
        assert_eq!(integer(&row[2]), draw(8, 3, i as u64) % 25);
        assert_eq!(
            integer(&row[3]),
            expected_class(&[3, 1], 8, integer(&row[2]))
        );
        assert_eq!(row[4], Value::Integer(1));
    }
}

#[test]
fn a_key_has_one_class_in_every_section_and_no_row_takes_a_class_of_weight_zero() {
    let made = workload(200, "0,5,0,1", 50, "0.2", "12");
    let mut class_of_key: BTreeMap<u64, u64> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for rows in sections(&tape(&made, 12)).values() {
        for row in rows {
            let (key, class) = (integer(&row[2]), integer(&row[3]));
            assert_eq!(
                *class_of_key.entry(key).or_insert(class),
                class,
                "key {key}"
            );
            seen.insert(class);
        }
    }
    assert_eq!(seen, BTreeSet::from([1, 3]));
    let class_of = classes(&[0, 5, 0, 1]);
    assert!(
        (0..1000).all(|key| class_of(12, key) as u64 == expected_class(&[0, 5, 0, 1], 12, key))
    );
}

#[test]
fn a_seed_outside_the_seeds_writes_nothing() {
    let made = workload(5, "1", 1, "0", "1,2");
    let mut out = Vec::new();
    assert!(matches!(write(&made, 3, &mut out), Err(TapeError::Seed)));
    assert!(out.is_empty());
}

struct Refusing {
    fail_writes: bool,
}

impl io::Write for Refusing {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self.fail_writes {
            true => Err(io::Error::from(io::ErrorKind::BrokenPipe)),
            false => Ok(bytes.len()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::StorageFull))
    }
}

#[test]
fn a_failed_write_or_flush_is_returned_with_its_kind() {
    let made = workload(5, "1", 1, "0", "1");
    for (fail_writes, kind) in [
        (true, io::ErrorKind::BrokenPipe),
        (false, io::ErrorKind::StorageFull),
    ] {
        match write(&made, 1, &mut Refusing { fail_writes }) {
            Err(TapeError::Write(error)) => assert_eq!(error.kind(), kind),
            other => panic!("{other:?}"),
        }
    }
}
