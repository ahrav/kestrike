use std::collections::{BTreeMap, BTreeSet};
use std::io;

use super::{TapeError, classes, draw, offset_us, quoted, write};
use crate::measure::reader::{Value, parse};
use crate::measure::workload::{SEED_LIMIT, Workload};

fn workload(population: u64, weights: &str, rate: u64, share: &str, seeds: &str) -> Workload {
    let text = workload_text(population, weights, rate, share, seeds);
    Workload::read(text.as_bytes()).expect("the made workload reads")
}

fn workload_text(population: u64, weights: &str, rate: u64, share: &str, seeds: &str) -> String {
    let count = weights.split(',').count();
    let sizes = vec!["4096"; count].join(",");
    let text = format!(
        concat!(
            r#"{{"kind":"k-1","inputs":[],"sizes":{{"object_bytes":[{sizes}],"metadata_bytes":[{sizes}],"#,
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
    text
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
            Value::Array(row) => {
                assert_eq!(row.len(), 5, "a row holds five columns: {row:?}");
                sections.entry(current.clone()).or_default().push(row)
            }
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
fn draw_mixes_the_exclusive_or_of_its_mixed_counter_and_its_mixed_seed() {
    assert_eq!(draw(0, 0, 0), 0xE220_A839_7B1D_CDAF);
    assert_eq!(draw(16, 1, 0), 0xBB19_4DF8_585A_722B);
    assert_eq!(draw(5, 2, 7), reference(5, 2, 7));
    assert_eq!(draw(0, 1 << 24, 0), draw(0, 0, 0));
    assert_eq!(draw(1, 0, 0), draw(0, 0, 1));
    assert_ne!(draw(1, 1, 0), draw(0, 1, 1));
}

#[test]
fn draw_gives_its_known_answers_at_indexes_above_2_to_the_32() {
    for (seed, c, i, answer) in [
        (6, 2, 4_294_967_296, 13_913_393_935_850_838_195),
        (6, 2, 4_294_967_297, 12_809_570_596_798_631_662),
        (6, 4, 86_399_999_999, 18_115_537_796_599_439_387),
        (16_777_215, 1, 549_755_826_233, 229_058_375_205_668_822),
        (16_777_215, 3, 1_099_511_627_775, 9_084_606_668_886_864_340),
    ] {
        assert_eq!(draw(seed, c, i), answer, "draw({seed}, {c}, {i})");
    }
}

/// The draw takes the same value when its seed and its counter change places.
#[test]
fn every_seed_stands_below_the_counters_of_the_streams_a_tape_draws() {
    let (seed, counter) = (SEED_LIMIT - 1, 1 << 40);
    assert_eq!(draw(seed, 1, 0), draw(counter, 0, seed));
    assert!(seed < counter);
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
    let total: u128 = weights.iter().map(|&weight| u128::from(weight)).sum();
    let point = u128::from(draw(seed, 4, key)) % total;
    let mut sum = 0;
    for (class, weight) in weights.iter().enumerate() {
        sum += u128::from(*weight);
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
    let body = |seed| {
        tape(&made, seed)
            .split_once('\n')
            .expect("a header line")
            .1
            .to_owned()
    };
    assert_ne!(
        body(4),
        body(9),
        "the rows below the header depend on the seed"
    );
}

fn step(state: u64) -> u64 {
    let mut z = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The test's independent SplitMix64 implementation computes the expected draw.
fn reference(seed: u64, c: u64, i: u64) -> u64 {
    step(step(c.wrapping_mul(1 << 40).wrapping_add(i)) ^ step(seed))
}

/// A miss compares by its decision alone, since its key counts the misses ahead of it.
fn open_rows(made: &Workload, seed: u64, rows: std::ops::Range<usize>) -> Vec<(bool, u64)> {
    let population = made.population_objects();
    let open = &sections(&tape(made, seed))["open"];
    let row = |row: &Vec<Value>| match integer(&row[2]) {
        key if key >= population => (true, 0),
        key => (false, key),
    };
    open[rows].iter().map(row).collect()
}

#[test]
fn the_tapes_of_adjacent_seeds_share_no_shifted_run() {
    let made = workload(50, "1,2", 50, "0.25", "0,1,2,3,4,5,6,7,8");
    for seed in 0..8 {
        let (this, next) = (
            open_rows(&made, seed, 0..127),
            open_rows(&made, seed + 1, 0..127),
        );
        for shift in 1..64 {
            let later = (0..64).all(|i| next[i] == this[i + shift]);
            assert!(
                !later,
                "seed {} replays seed {seed} {shift} rows on",
                seed + 1
            );
            let earlier = (0..64).all(|i| this[i] == next[i + shift]);
            assert!(
                !earlier,
                "seed {seed} replays seed {} {shift} rows on",
                seed + 1
            );
        }
    }
}

/// The test compares each seed at row `i` with the other at row `i + shift`.
#[test]
fn two_seeds_whose_mixed_values_stand_23777_apart_share_no_run_at_that_shift() {
    let (far, near, shift) = (6_132_308, 831_432, 23_777);
    assert_eq!(step(near).wrapping_sub(step(far)), shift as u64);
    let made = workload(50, "1,2", 8_000, "0.25", "6132308,831432");
    for (ahead, behind) in [(far, near), (near, far)] {
        let shifted = open_rows(&made, ahead, shift..shift + 64);
        assert_ne!(
            shifted,
            open_rows(&made, behind, 0..64),
            "seed {behind} replays seed {ahead}"
        );
    }
}

#[test]
fn two_seeds_whose_mixed_values_stand_close_share_no_draw_at_that_distance() {
    for (far, near, shift) in [(419_404, 63_313, 92_684_741), (6_132_308, 831_432, 23_777)] {
        assert_eq!(step(near).wrapping_sub(step(far)), shift);
        for (c, i) in (1..=4).flat_map(|c| (0..64).map(move |i| (c, i))) {
            assert_ne!(
                draw(near, c, i),
                draw(far, c, i + shift),
                "stream {c}, index {i}"
            );
            assert_ne!(
                draw(far, c, i),
                draw(near, c, i + shift),
                "stream {c}, index {i}"
            );
        }
    }
}

#[test]
fn the_hit_stream_of_one_seed_shares_no_draw_with_the_miss_stream_of_another() {
    let (hits, misses, shift) = (361_069, 223_737, 50_089_408);
    let distance = step(misses).wrapping_sub(step(hits).wrapping_add(1 << 40));
    assert_eq!(distance, shift);
    for j in [0, 1, 5] {
        assert_ne!(draw(hits, 2, shift + j), draw(misses, 1, j), "index {j}");
    }
}

#[test]
fn the_second_listed_seed_draws_its_rows_from_its_own_streams_with_a_share_of_tenths() {
    let (population, seed) = (40, 9);
    let made = workload(population, "1,2", 7, "0.3", "4,9");
    let sections = sections(&tape(&made, seed));
    let class = |key: u64| u64::from(reference(seed, 4, key) % 3 >= 1);
    let (mut misses, mut scale_differs, mut stream_differs) = (0, false, false);
    for (i, row) in sections["open"].iter().enumerate() {
        let i = i as u64;
        let miss = reference(seed, 1, i) % 10 < 3;
        scale_differs |= miss != (reference(seed, 1, i) % 100 < 3);
        let key = match miss {
            true => population + misses,
            false => reference(seed, 2, i) % population,
        };
        misses += u64::from(miss);
        stream_differs |= class(key) != u64::from(reference(seed, 3, key) % 3 >= 1);
        assert_eq!(integer(&row[2]), key, "open row {i}");
        assert_eq!(integer(&row[3]), class(key), "open row {i}");
    }
    assert!(
        scale_differs,
        "a row tells a share of tenths from one of hundredths"
    );
    assert!(
        stream_differs,
        "a key tells the class stream from the saturation stream"
    );
    for (i, row) in sections["saturation"].iter().enumerate() {
        let key = reference(seed, 3, i as u64) % population;
        assert_eq!(integer(&row[2]), key, "saturation row {i}");
        assert_eq!(integer(&row[3]), class(key), "saturation row {i}");
    }
    assert_eq!(sections["load"].len(), 40);
    for (key, row) in sections["load"].iter().enumerate() {
        assert_eq!(integer(&row[3]), class(key as u64), "load row {key}");
    }
    let first_seed = |key: u64| u64::from(reference(4, 4, key) % 3 >= 1);
    assert!(
        (0..population).any(|key| class(key) != first_seed(key)),
        "a key tells the requested seed from the first listed one"
    );
}

#[test]
fn weights_at_the_largest_sum_split_the_low_32_bits_of_the_draw() {
    let half = 1u64 << 31;
    let made = workload(64, &format!("{half},{half}"), 1, "0", "3");
    let class_of = classes(made.weights());
    let mut seen = BTreeSet::new();
    for key in 0..64 {
        let class = class_of(3, key);
        assert_eq!(class as u64, (draw(3, 4, key) >> 31) & 1, "key {key}");
        seen.insert(class);
    }
    assert_eq!(seen, BTreeSet::from([0, 1]));
}

#[test]
fn the_header_escapes_a_quote_a_backslash_and_control_characters_of_the_kind() {
    let kind = "a\"b\\c\nd\u{1}e\u{1f} f";
    let escaped = quoted(kind);
    assert_eq!(escaped, r#""a\"b\\c\u000ad\u0001e\u001f f""#);
    assert!(!escaped.contains('\n'));
    assert_eq!(parse(escaped.as_bytes()), Ok(Value::Text(kind.to_owned())));
}

#[test]
fn the_header_and_section_lines_hold_their_keys_in_order() {
    let made = workload(5, "1,2", 7, "0.3", "4,9");
    let text = tape(&made, 9);
    let lines: Vec<&str> = text.lines().collect();
    let header = format!(
        "{{\"form\":1,\"kind\":\"k-1\",\"seed\":9,\"workload_sha256\":\"{}\"}}",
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
fn the_written_header_carries_the_longest_kind_on_one_line() {
    let text = workload_text(5, "1,2", 7, "0.3", "4,9");
    let longest = format!("ebs-{}", "a1".repeat(14));
    assert_eq!(longest.len(), 32);
    let text = text.replacen(r#""kind":"k-1""#, &format!(r#""kind":"{longest}""#), 1);
    let made = Workload::read(text.as_bytes()).expect("the workload reads");
    let written = tape(&made, 9);
    let lines: Vec<&str> = written.lines().collect();
    let header = format!(
        r#"{{"form":1,"kind":"{longest}","seed":9,"workload_sha256":"{}"}}"#,
        made.sha256()
    );
    assert_eq!(lines[0], header);
    assert_eq!(lines[1], "{\"section\":\"load\",\"rows\":5}");
    assert_eq!(lines.len(), 35);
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
    assert_eq!(
        open.len(),
        300,
        "the open section holds rate times steady_s rows"
    );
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
    let sections = sections(&tape(&made, 12));
    let lengths = ["load", "open", "saturation"].map(|name| sections[name].len());
    assert_eq!(lengths, [200, 150, 200]);
    for rows in sections.values() {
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

fn composed(population: u64, rate: u64, share: &str, seed: u64, shares: (&str, &str)) -> Workload {
    let text = workload_text(population, "1,2", rate, share, &seed.to_string());
    let member = format!(
        r#","composition":{{"retired_units":64,"invalidate_share":{},"replace_share":{},"attach_budget_bytes":268435456}}}}"#,
        shares.0, shares.1
    );
    let text = format!("{}{member}", text.strip_suffix('}').expect("an object"));
    Workload::read(text.as_bytes()).expect("the composed workload reads")
}

fn text_of(value: &Value) -> &str {
    match value {
        Value::Text(text) => text,
        other => panic!("{other:?} is no text"),
    }
}

#[test]
fn a_composed_row_that_is_no_miss_takes_its_word_from_the_fifth_stream_and_a_miss_stays_a_get() {
    let (population, rate, seed) = (40, 400, 11);
    let plain = workload(population, "1,2", rate, "0.25", &seed.to_string());
    let made = composed(population, rate, "0.25", seed, ("0.2", "0.05"));
    let (plain, made) = (sections(&tape(&plain, seed)), sections(&tape(&made, seed)));
    assert_eq!(made["load"], plain["load"]);
    assert_eq!(made["saturation"], plain["saturation"]);
    assert_eq!(made["open"].len(), 1200);
    let mut words = BTreeMap::new();
    for (i, (row, plain)) in made["open"].iter().zip(&plain["open"]).enumerate() {
        let i = i as u64;
        let miss = reference(seed, 1, i) % 100 < 25;
        let point = reference(seed, 5, i) % 100;
        let (word, version) = match (miss, point) {
            (true, _) | (false, 25..) => ("get", 1),
            (false, ..20) => ("invalidate", 1),
            (false, 20..25) => ("replace", i + 2),
        };
        assert_eq!(text_of(&row[1]), word, "open row {i}");
        assert_eq!(integer(&row[4]), version, "open row {i}");
        assert_eq!(
            (&row[0], &row[2], &row[3]),
            (&plain[0], &plain[2], &plain[3])
        );
        if !miss {
            assert_eq!(integer(&row[2]), reference(seed, 2, i) % population);
        }
        *words.entry((miss, word)).or_insert(0u32) += 1;
    }
    let counted: Vec<_> = words.keys().copied().collect();
    let expected = [
        (false, "get"),
        (false, "invalidate"),
        (false, "replace"),
        (true, "get"),
    ];
    assert_eq!(counted, expected, "{words:?}");
}

#[test]
fn a_tape_with_no_composition_and_one_of_two_zero_shares_hold_gets_at_version_1_alone() {
    let (population, rate, seed) = (40, 400, 11);
    let plain = workload(population, "1,2", rate, "0.25", &seed.to_string());
    let zero = composed(population, rate, "0.25", seed, ("0", "0.000"));
    let body = |made: &Workload| sections(&tape(made, seed));
    assert_eq!(body(&plain), body(&zero));
    for row in &body(&plain)["open"] {
        assert_eq!((text_of(&row[1]), integer(&row[4])), ("get", 1));
    }
    let whole = composed(population, rate, "0", seed, ("0.5", "0.5"));
    for (i, row) in body(&whole)["open"].iter().enumerate() {
        let word = match reference(seed, 5, i as u64) % 10 < 5 {
            true => "invalidate",
            false => "replace",
        };
        assert_eq!(text_of(&row[1]), word, "open row {i}");
    }
}

fn ebs_full() -> String {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../verification/measurement/targets/workload-ebs-full.json"
    );
    std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("the workload file {path}: {:?}", error.kind()))
}

#[test]
fn seed_1_of_the_full_volume_ebs_workload_draws_each_mutation_within_a_tenth_of_its_share_of_the_rows_that_are_no_miss()
 {
    let made = Workload::read(ebs_full().as_bytes()).expect("the full-volume workload reads");
    let composition = made.composition().expect("the file holds the member");
    let population = made.population_objects();
    let tape = tape(&made, 1);
    let behind = tape
        .lines()
        .skip_while(|line| !line.starts_with("{\"section\":\"open\""));
    let open = behind.skip(1).take_while(|line| line.starts_with('['));
    let (mut rows, mut misses) = (0u64, 0u64);
    let mut words: BTreeMap<&str, u64> = BTreeMap::new();
    for row in open {
        let mut columns = row.split(',');
        let word = columns.nth(1).expect("a row holds its word");
        let key = columns.next().expect("a row holds its key");
        let key: u64 = key.parse().expect("a key is a whole number");
        rows += 1;
        misses += u64::from(word == "\"get\"" && key >= population);
        *words.entry(word).or_default() += 1;
    }
    assert_eq!(rows, 360_000);
    let counted: Vec<&str> = words.keys().copied().collect();
    assert_eq!(counted, ["\"get\"", "\"invalidate\"", "\"replace\""]);
    let shares = [
        ("\"invalidate\"", composition.invalidate_share()),
        ("\"replace\"", composition.replace_share()),
    ];
    for (word, share) in shares {
        let expected = (rows - misses) * share.numerator() / share.denominator();
        assert!(expected >= 1000, "premise: {word} is due {expected} rows");
        let drawn = words[word];
        assert!(
            drawn.abs_diff(expected) * 10 <= expected,
            "{word}: {drawn} rows beside {expected}"
        );
    }
}
