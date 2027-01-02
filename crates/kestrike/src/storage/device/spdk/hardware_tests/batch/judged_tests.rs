//! The checker's three reasons and three exits, each over a record in a state directory of the case's own, and the members of its result beside those of the cell's `check`.

use std::ffi::OsString;
use std::path::Path;

use serde_json::Value;

use super::super::cell::binding::spawn_quiet;
use super::super::cell::exercise::{Scene, check};
use super::super::cell::inputs::Base;
use super::super::cell::ledger::{Book, Header, Ledger};
use super::super::cell::owner::{OpenRecord, Opened};
use super::super::cell::pattern::Pattern;
use super::super::cell::rules::{Composition, Event, Opening};
use super::super::cell::sim::Sim;
use super::super::cell::state;
use super::super::cell::tools::children_awaited;
use super::given::Given;
use super::judged::{SAID, judging, result, stood};
use super::record;
use super::requests::{Hits, Row};
use super::run_tests::{Scratch, batch, shape};
use crate::storage::owner_fixture::TestPlatform;

const RUN: &str = "batch-7";
const CYCLE: u64 = 4;

pub(super) fn opened(open: Opened) -> OpenRecord {
    OpenRecord {
        open,
        reason_code: "Open".to_owned(),
        reason: None,
        stop: None,
        generation: Some(3),
        session: Some((3 << 32) + 4),
        owner_file: open == Opened::Warm,
        fallback: false,
        unproven: false,
        cut: None,
    }
}

pub(super) fn given(row: Row, state: &Path) -> Given {
    let base = Base {
        run: RUN.to_owned(),
        cycle: CYCLE,
        device: "/dev/nvme9n1".into(),
        bytes: shape(8).bytes,
        state: state.to_owned(),
        limit_s: 60,
        wc_manifest: "/etc/kestrike/wc".into(),
        launch: None,
    };
    Given {
        base,
        admitted_serial: "vol0123456789abcdef0".to_owned(),
        batch: batch(row, 7, (24, 64), 8),
        workload: "/etc/kestrike/workload.json".into(),
        kind: "ebs".to_owned(),
        workload_sha256: "5".repeat(64),
        manifest_file: (0, 0),
        workload_file: (0, 0),
        shape_file: None,
    }
}

/// A `BATCH` line of `row` in the form `measure` prints, at the seed and the concurrency of the batch of [`given`], with `count` as the text of its count.
fn stating(row: Row, count: &str) -> String {
    let word = row.word();
    format!("BATCH {{\"row\": \"{word}\", \"seed\": 7, \"count\": {count}, \"concurrency\": 8}}")
}

/// The `BATCH` line of [`stating`] with no count.
fn countless(row: Row) -> String {
    let word = row.word();
    format!("BATCH {{\"row\": \"{word}\", \"seed\": 7, \"concurrency\": 8}}")
}

/// The `BATCH` line `measure` prints for `row` over the batch of [`given`], and a `WORK` line.
pub(super) fn lines(row: Row) -> (String, &'static str) {
    let count = match row {
        Row::Fill => 24,
        Row::Hit => 64,
    };
    (stating(row, &count.to_string()), "WORK 0a1b2c3d")
}

/// The record `measure` writes for a whole run of `row` whose counted work stood behind an open of `open`.
pub(super) fn written(row: Row, open: Opened) -> Value {
    let given = given(row, Path::new("/var/lib/kestrike/batch"));
    let (batch, work) = lines(row);
    let line = record::line(&given, &opened(open), (&batch, work), false);
    serde_json::from_str(line.strip_suffix('\n').unwrap()).unwrap()
}

/// The record `measure` writes for a whole run of `row` with the word `each` over the batch of [`given`], behind an open of `open`: its `BATCH` line states the 24 fills as the count of either row. A run of row `fill` read its fills back, behind a warm open.
fn written_each(row: Row, open: Opened) -> Value {
    let mut given = given(row, Path::new("/var/lib/kestrike/batch"));
    given.batch.hits = Hits::Each;
    let (batch, work) = (stating(row, "24"), "WORK 0a1b2c3d");
    let (open, warm) = (opened(open), opened(Opened::Warm));
    let line = match row {
        Row::Hit => record::line(&given, &open, (&batch, work), false),
        Row::Fill => {
            let lines = ["BLANK 24", &batch, work, "READ 89abcdef 278528 0 0"];
            record::line_read_back(&given, (&open, &warm), lines, false)
        }
    };
    serde_json::from_str(line.strip_suffix('\n').unwrap()).unwrap()
}

/// Publishes `record` as the run's record in a fresh state directory, runs the checker on it and returns the directory, the status and the text printed.
fn judged(record: Option<&str>) -> (Scratch, i32, String) {
    let scratch = Scratch::new();
    if let Some(record) = record {
        let name = record::name(RUN, CYCLE);
        state::publish(scratch.path(), &name, record.as_bytes()).unwrap();
    }
    let (status, out) = judged_in(&[
        ("RUN", RUN.into()),
        ("CYCLE", CYCLE.to_string().into()),
        ("STATE", scratch.path().into()),
    ]);
    (scratch, status, out)
}

fn judged_in(pairs: &[(&str, OsString)]) -> (i32, String) {
    let var = |name: &str| {
        let short = name.strip_prefix("KESTRIKE_CELL_")?;
        let found = pairs.iter().find(|(held, _)| *held == short);
        found.map(|(_, value)| value.clone())
    };
    let mut out = Vec::new();
    let status = judging(&var, &mut out);
    (status, String::from_utf8(out).unwrap())
}

fn printed(out: &str) -> Value {
    let line = out
        .strip_prefix("\nRESULT ")
        .and_then(|line| line.strip_suffix('\n'));
    serde_json::from_str(line.expect("one RESULT line")).unwrap()
}

/// The record of a whole run is judged ok at exit 0, with the open's word, reason code and format version as the record holds them and no figure of a recovery.
#[test]
fn a_whole_run_s_record_reads_ok_with_the_open_ahead_of_its_counted_work() {
    for (row, open, word) in [
        (Row::Fill, Opened::Cold, "cold"),
        (Row::Hit, Opened::Warm, "warm"),
    ] {
        let record = written(row, open);
        let (_scratch, status, out) = judged(Some(&format!("{record}\n")));
        let expected = serde_json::json!({
            "ok": true,
            "open": word,
            "reason_code": "Open",
            "format_version": crate::storage::recovery::BLOCK_VERSION,
            "first_hit_ms": null,
            "refill_s": null,
        });
        assert_eq!((status, printed(&out)), (0, expected), "{row:?}");
    }
    let mut other = written(Row::Hit, Opened::Warm);
    other["reason_code"] = "Kept".into();
    other["format_version"] = 7.into();
    let (_scratch, status, out) = judged(Some(&format!("{other}\n")));
    let result = printed(&out);
    let read = (status, &result["reason_code"], &result["format_version"]);
    assert_eq!(read, (0, &"Kept".into(), &7.into()), "the record's own");
    assert_eq!(result["ok"], true);
}

/// An output that refuses every write.
struct Shut;

impl std::io::Write for Shut {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A standard output that refuses the line gives exit 1, for a record that reads ok.
#[test]
fn an_output_that_refuses_the_result_line_exits_1() {
    let scratch = Scratch::new();
    let name = record::name(RUN, CYCLE);
    let whole = format!("{}\n", written(Row::Hit, Opened::Warm));
    state::publish(scratch.path(), &name, whole.as_bytes()).unwrap();
    let pairs = [
        ("RUN", OsString::from(RUN)),
        ("CYCLE", CYCLE.to_string().into()),
        ("STATE", scratch.path().into()),
    ];
    assert_eq!(judged_in(&pairs).0, 0);
    let var = |name: &str| {
        let short = name.strip_prefix("KESTRIKE_CELL_")?;
        let found = pairs.iter().find(|(held, _)| *held == short);
        found.map(|(_, value)| value.clone())
    };
    assert_eq!(judging(&var, &mut Shut), 1);
    let refused = "judged: standard output: BrokenPipe".to_owned();
    assert_eq!(SAID.take(), Some(refused), "the words said");
}

/// The reason `judged:lines`: a record that lacks a printed line, whose `BATCH` line holds no object of the record's row, or whose `WORK` line holds another text than eight lowercase hexadecimal digits reads not ok at exit 0, and that reason stands ahead of the open's. Each refused `BATCH` text that holds an object states the record's own count of 64 hits, so its row or its form alone refuses it. A digest of eight zeros is a digest.
#[test]
fn a_record_with_a_line_absent_or_an_empty_work_digest_reads_judged_lines() {
    let rowless = "BATCH {\"seed\": 7, \"count\": 64, \"concurrency\": 8}";
    let unspaced = stating(Row::Hit, "64").replacen("BATCH ", "BATCH", 1);
    let whole = stating(Row::Hit, "64");
    let broken = |from: &str, to: &str| {
        assert_eq!(whole.matches(from).count(), 1, "{from}");
        Value::from(whole.replacen(from, to, 1))
    };
    let lacking: Vec<(&str, Value)> = vec![
        ("batch", Value::Null),
        ("batch", "WORK 0a1b2c3d".into()),
        ("batch", "BATCH ".into()),
        ("batch", "BATCH 7".into()),
        ("batch", "BATCH [\"hit\"]".into()),
        ("batch", "BATCH [\"hit\", 7, 64, 8]".into()),
        ("batch", rowless.into()),
        ("batch", stating(Row::Fill, "64").into()),
        ("batch", unspaced.into()),
        ("batch", broken("BATCH ", "BATCH \n")),
        ("batch", broken("BATCH ", "BATCH \r\n")),
        ("batch", broken("BATCH ", "BATCH  ")),
        ("batch", broken(", \"count\"", ",\n\"count\"")),
        ("batch", broken(", \"count\"", ",\r\"count\"")),
        ("batch", broken("\"count\": 64", "\"count\":\n64")),
        ("batch", broken("8}", "8}\n")),
        ("batch", broken("8}", "8}\r\n")),
        ("batch", broken("8}", "8\n}")),
        ("batch", broken("BATCH ", "BATCHES ")),
        ("batch", broken("BATCH ", "batch ")),
        ("batch", broken("BATCH ", "WORK ")),
        ("work", Value::Null),
        ("work", "WORK ".into()),
        ("work", "WORK".into()),
        ("work", 7.into()),
        ("work", "WORK         ".into()),
        ("work", "WORK 0a1b2c3".into()),
        ("work", "WORK 0a1b2c3d4".into()),
        ("work", "WORK 0a1b2c3g".into()),
        ("work", "WORK 0A1B2C3D".into()),
    ];
    for (member, value) in lacking {
        for open in [Opened::Warm, Opened::Cold] {
            let mut record = written(Row::Hit, open);
            record[member] = value.clone();
            let (_scratch, status, out) = judged(Some(&format!("{record}\n")));
            let result = printed(&out);
            let read = (status, &result["ok"], &result["reason_code"]);
            let lines = (0, &false.into(), &"judged:lines".into());
            assert_eq!(read, lines, "{member}: {value}");
            assert_eq!(result["open"], open.word());
        }
    }
    let mut zero = written(Row::Hit, Opened::Warm);
    zero["work"] = "WORK 00000000".into();
    let (_scratch, status, out) = judged(Some(&format!("{zero}\n")));
    assert_eq!((status, &printed(&out)["ok"]), (0, &true.into()), "zeros");
    let mut high = written(Row::Hit, Opened::Warm);
    high["work"] = "WORK 89abcdef".into();
    let (_scratch, status, out) = judged(Some(&format!("{high}\n")));
    let read = (status, &printed(&out)["ok"]);
    assert_eq!(read, (0, &true.into()), "each digit from 8 to f");
    let mut gone = written(Row::Fill, Opened::Cold);
    gone.as_object_mut().unwrap().remove("work");
    let (_scratch, status, out) = judged(Some(&format!("{gone}\n")));
    assert_eq!(
        (status, &printed(&out)["reason_code"]),
        (0, &"judged:lines".into())
    );
}

/// The status, `ok` and the reason code that the checker prints for `record`.
fn judged_of(record: &Value) -> (i32, Value, Value) {
    let (_scratch, status, out) = judged(Some(&format!("{record}\n")));
    let result = printed(&out);
    (status, result["ok"].clone(), result["reason_code"].clone())
}

/// Each row with the open it asks, the record's member that holds its own count, that count in the batch of [`given`] and the batch's other count.
const COUNTED: [(Row, Opened, &str, u64, u64); 2] = [
    (Row::Fill, Opened::Cold, "fills", 24, 64),
    (Row::Hit, Opened::Warm, "hits", 64, 24),
];

/// The `BATCH` line is held to the count of the record's own row, its fills for row `fill` and its hits for row `hit`, so a record whose line states a count that the row did not reach does not read as a whole run's. For each row, the line that states the record's count, which is the count of the requests the batch's row counts, reads ok, also in a record that counts 8. A line that states one more or one less, the record's other count, 0 or 9999, no count, or a count that is a string, a number with a fraction, an exponent or a sign, an array or null reads `judged:lines` at exit 0, and that reason stands ahead of the open's.
#[test]
fn a_batch_line_of_another_count_than_the_record_s_own_reads_judged_lines() {
    let ok = (0, Value::from(true), Value::from("Open"));
    let lines = (0, Value::from(false), Value::from("judged:lines"));
    for (row, open, counted, own, other) in COUNTED {
        let whole = written(row, open);
        let counts = given(row, Path::new("/var/lib/kestrike/batch"))
            .batch
            .count();
        let fixture = (counts, &whole[counted], &whole["batch"]);
        let line = Value::from(stating(row, &own.to_string()));
        assert_eq!(fixture, (own, &own.into(), &line), "{row:?}: the fixture");
        assert_eq!(judged_of(&whole), ok, "{row:?}: the record's count");
        let refused = [
            (own + 1).to_string(),
            (own - 1).to_string(),
            other.to_string(),
            "0".to_owned(),
            "9999".to_owned(),
            format!("\"{own}\""),
            format!("{own}.0"),
            format!("{own}.5"),
            format!("{own}e0"),
            format!("-{own}"),
            format!("[{own}]"),
            "null".to_owned(),
            "18446744073709551616".to_owned(),
        ];
        for count in &refused {
            let mut record = whole.clone();
            record["batch"] = stating(row, count).into();
            assert_eq!(judged_of(&record), lines, "{row:?}: count {count}");
        }
        let mut uncounted = whole.clone();
        uncounted["batch"] = countless(row).into();
        assert_eq!(judged_of(&uncounted), lines, "{row:?}: no count");
        let other_open = match open {
            Opened::Cold => Opened::Warm,
            _ => Opened::Cold,
        };
        let mut unasked = written(row, other_open);
        unasked["batch"] = stating(row, &(own + 1).to_string()).into();
        assert_eq!(judged_of(&unasked), lines, "{row:?}: ahead of the open");
        let mut short = whole.clone();
        short[counted] = 8.into();
        assert_eq!(judged_of(&short), lines, "{row:?}: 8 beside {own}");
        short["batch"] = stating(row, "8").into();
        assert_eq!(judged_of(&short), ok, "{row:?}: 8 and its line");
        short["batch"] = stating(row, "9999").into();
        assert_eq!(judged_of(&short), lines, "{row:?}: 8 beside 9999");
        // The counts no batch of the measure holds, each beside a line that states it: 0, and one above the most.
        for (count, read) in [(0u64, &lines), (1 << 24, &ok), ((1 << 24) + 1, &lines)] {
            let mut record = whole.clone();
            record[counted] = count.into();
            record["batch"] = stating(row, &count.to_string()).into();
            assert_eq!(&judged_of(&record), read, "{row:?}: {count} and its line");
        }
    }
}

/// A record that holds no count of its own row reads as one that lacks its `BATCH` line: for each row, a record whose member of that count is absent, null, a string, a negative number or a number with a fraction reads `judged:lines` at exit 0 beside the line of a whole run, and a record with neither the member nor a count in its line reads the same.
#[test]
fn a_record_with_no_count_of_its_own_row_reads_judged_lines() {
    let lines = (0, Value::from(false), Value::from("judged:lines"));
    for (row, open, counted, own, _) in COUNTED {
        let whole = written(row, open);
        let no_number = [
            Value::Null,
            own.to_string().into(),
            (-(own as i64)).into(),
            (own as f64).into(),
        ];
        for value in no_number {
            let mut record = whole.clone();
            record[counted] = value.clone();
            assert_eq!(judged_of(&record), lines, "{row:?}: {counted} {value}");
        }
        let mut uncounted = whole.clone();
        uncounted.as_object_mut().unwrap().remove(counted);
        assert_eq!(judged_of(&uncounted), lines, "{row:?}: no {counted}");
        uncounted["batch"] = countless(row).into();
        assert_eq!(judged_of(&uncounted), lines, "{row:?}: no count at all");
        // A count that is a whole number past 64 bits is no count: the record is read, and no cut.
        let (text, member) = (whole.to_string(), format!("\"{counted}\":{own}"));
        assert_eq!(text.matches(&member).count(), 1, "{member}");
        let wide = format!("\"{counted}\":18446744073709551616");
        let (_scratch, status, out) = judged(Some(&text.replace(&member, &wide)));
        let read = (status, printed(&out)["reason_code"].clone());
        assert_eq!(read, (0, "judged:lines".into()), "{row:?}: {wide}");
    }
}

/// The `BATCH` line is held to the record's seed and concurrency, as it is to the count of the record's own row: a line that states another seed or another concurrency than the record holds, that states none, or that states one that is no unsigned whole number reads `judged:lines`, for each row, and so does a record that holds no number for its seed or for its concurrency beside the line of a whole run. The line of the record's own seed and concurrency reads ok. A record and its line that state one concurrency are read by the range the measure admits of a workload file, 1 to 1024: both at 1 and both at 1024 read ok, and both at 0 and both at 1025 read `judged:lines`, since no whole run left such a record.
#[test]
fn a_batch_line_of_another_seed_or_concurrency_than_the_record_s_own_reads_judged_lines() {
    let ok = (0, Value::from(true), Value::from("Open"));
    let lines = (0, Value::from(false), Value::from("judged:lines"));
    for (row, open, _, own, _) in COUNTED {
        let whole = written(row, open);
        assert_eq!(
            (&whole["seed"], &whole["concurrency"]),
            (&7.into(), &8.into())
        );
        assert_eq!(judged_of(&whole), ok, "{row:?}: the record's own");
        let line = stating(row, &own.to_string());
        let changed = [
            ("\"seed\": 7, ", "\"seed\": 8, "),
            ("\"seed\": 7, ", "\"seed\": 0, "),
            ("\"seed\": 7, ", "\"seed\": \"7\", "),
            ("\"seed\": 7, ", "\"seed\": -7, "),
            ("\"seed\": 7, ", "\"seed\": null, "),
            ("\"seed\": 7, ", ""),
            ("\"concurrency\": 8}", "\"concurrency\": 0}"),
            ("\"concurrency\": 8}", "\"concurrency\": 9}"),
            ("\"concurrency\": 8}", "\"concurrency\": \"8\"}"),
            ("\"concurrency\": 8}", "\"concurrency\": 8.0}"),
            ("\"concurrency\": 8}", "\"concurrency\": [8]}"),
            ("\"concurrency\": 8}", "\"concurrency\": null}"),
            (", \"concurrency\": 8}", "}"),
        ];
        for (from, to) in changed {
            assert_eq!(line.matches(from).count(), 1, "{from}");
            let mut record = whole.clone();
            record["batch"] = line.replacen(from, to, 1).into();
            assert_eq!(judged_of(&record), lines, "{row:?}: {from} as {to}");
        }
        for member in ["seed", "concurrency"] {
            let no_number = [Value::Null, "7".into(), (-7).into(), 7.5.into()];
            for value in no_number {
                let mut record = whole.clone();
                record[member] = value.clone();
                assert_eq!(judged_of(&record), lines, "{row:?}: {member} {value}");
            }
            let mut record = whole.clone();
            record.as_object_mut().unwrap().remove(member);
            assert_eq!(judged_of(&record), lines, "{row:?}: no {member}");
            let mut other = whole.clone();
            other[member] = 5.into();
            assert_eq!(judged_of(&other), lines, "{row:?}: {member} 5");
        }
        for (both, read) in [(0, &lines), (1, &ok), (1_024, &ok), (1_025, &lines)] {
            let stated = format!("\"concurrency\": {both}}}");
            let mut record = whole.clone();
            record["concurrency"] = both.into();
            record["batch"] = line.replacen("\"concurrency\": 8}", &stated, 1).into();
            assert_eq!(&judged_of(&record), read, "{row:?}: both state {both}");
        }
    }
}

/// The JSON text of the private object that the JSON library reads as the raw value `inner` where it decodes into its own value type.
fn raw(inner: &str) -> String {
    format!("{{\"$serde_json::private::RawValue\": \"{inner}\"}}")
}

/// The `BATCH` line and the record are read member by member, by name and by type. A line that repeats its count reads `judged:lines` whichever of the two is the record's, 9999 and then the record's or the record's and then 9999, and so does one that repeats its row. A count that is the library's private raw-value object around the record's count is no number, in the line and in the record. A record that repeats the count of its own row, or its open, is no readable record: the checker prints no line and exits 1. The plain line reads ok.
#[test]
fn a_repeated_member_or_an_object_in_a_count_s_place_is_refused() {
    let ok = (0, Value::from(true), Value::from("Open"));
    let lines = (0, Value::from(false), Value::from("judged:lines"));
    for (row, open, counted, own, _) in COUNTED {
        let whole = written(row, open);
        assert_eq!(judged_of(&whole), ok, "{row:?}: the plain line");
        let word = row.word();
        let twice = [
            format!("\"count\": 9999, \"count\": {own}"),
            format!("\"count\": {own}, \"count\": 9999"),
            format!("\"count\": {own}, \"count\": {own}"),
            format!("\"row\": \"other\", \"count\": {own}, \"row\": \"{word}\""),
            format!("\"count\": {}", raw(&own.to_string())),
        ];
        let plain = format!("\"count\": {own}");
        let line = stating(row, &own.to_string());
        assert_eq!(line.matches(&plain).count(), 1);
        for members in &twice {
            let mut record = whole.clone();
            record["batch"] = line.replacen(&plain, members, 1).into();
            assert_eq!(judged_of(&record), lines, "{row:?}: {members}");
        }
        let text = whole.to_string();
        let member = format!("\"{counted}\":{own}");
        assert_eq!(text.matches(&member).count(), 1, "{text}");
        let object = format!("\"{counted}\":{}", raw(&own.to_string()));
        let (_scratch, status, out) = judged(Some(&text.replacen(&member, &object, 1)));
        let result = printed(&out);
        let read = (status, result["ok"].clone(), result["reason_code"].clone());
        assert_eq!(read, lines, "{row:?}: the record's count as an object");
        let repeated = [
            format!("\"{counted}\":9999,\"{counted}\":{own}"),
            format!("\"{counted}\":{own},\"{counted}\":9999"),
        ];
        for members in &repeated {
            let (_scratch, status, out) = judged(Some(&text.replacen(&member, members, 1)));
            assert_eq!((status, out.is_empty()), (1, true), "{row:?}: {members}");
        }
        let again = text.replacen("{", "{\"open\":\"cold\",", 1);
        let (_scratch, status, out) = judged(Some(&again));
        assert_eq!((status, out.is_empty()), (1, true), "{row:?}: two opens");
        let (_scratch, status, _) = judged(Some(&format!("[{text}]")));
        assert_eq!(status, 1, "{row:?}: an array around the record");
    }
}

/// The reason `judged:open`: row `hit` behind another open than warm, and row `fill` behind another than cold, read not ok at exit 0 with the open's word and format version.
#[test]
fn a_row_behind_another_open_than_it_asks_reads_judged_open() {
    let other = [
        (Row::Hit, Opened::Cold),
        (Row::Hit, Opened::Refused),
        (Row::Fill, Opened::Warm),
        (Row::Fill, Opened::Refused),
    ];
    for (row, open) in other {
        let record = written(row, open);
        let (_scratch, status, out) = judged(Some(&format!("{record}\n")));
        let expected = serde_json::json!({
            "ok": false,
            "open": open.word(),
            "reason_code": "judged:open",
            "format_version": crate::storage::recovery::BLOCK_VERSION,
            "first_hit_ms": null,
            "refill_s": null,
        });
        assert_eq!((status, printed(&out)), (0, expected), "{row:?} {open:?}");
    }
}

/// The reason `judged:cut`: where no readable record of the run and cycle stands, the checker prints no line, says `judged:cut` with the record's name and exits 1. A cut run leaves no record; a record of another cycle, a text that is no object, an entry that is no regular file, an unknown row and an open with no word are each unreadable.
#[test]
fn no_readable_record_of_the_cycle_exits_1_with_no_line() {
    let (scratch, status, out) = judged(None);
    assert_eq!((status, out.as_str()), (1, ""), "no record");
    let name = record::name(RUN, CYCLE);
    let cut = format!("judged:cut: no readable {name} stands");
    assert_eq!(SAID.take(), Some(cut.clone()), "the words said");
    assert_eq!(stood(scratch.path(), &name), Err(cut.clone()));
    let whole = written(Row::Hit, Opened::Warm);
    let mut unknown = whole.clone();
    unknown["row"] = "load".into();
    let mut wordless = whole.clone();
    wordless["open"] = Value::Null;
    let mut unversioned = whole.clone();
    unversioned["format_version"] = "1".into();
    let texts = [
        String::new(),
        "[]\n".to_owned(),
        format!("{whole}").replacen('{', "", 1),
        format!("{unknown}\n"),
        format!("{wordless}\n"),
        format!("{unversioned}\n"),
    ];
    for text in texts {
        let (_scratch, status, out) = judged(Some(&text));
        assert_eq!((status, out.as_str()), (1, ""), "{text}");
        assert_eq!(SAID.take(), Some(cut.clone()), "the words said: {text}");
    }
    let scratch = Scratch::new();
    let pairs = |cycle: u64| {
        [
            ("RUN", OsString::from(RUN)),
            ("CYCLE", cycle.to_string().into()),
            ("STATE", scratch.path().into()),
        ]
    };
    let name = record::name(RUN, CYCLE + 1);
    state::publish(scratch.path(), &name, format!("{whole}\n").as_bytes()).unwrap();
    assert_eq!(
        judged_in(&pairs(CYCLE)),
        (1, String::new()),
        "another cycle's record"
    );
    assert_eq!(SAID.take(), Some(cut), "the words said of the cycle asked");
    SAID.set(None);
    assert_eq!(judged_in(&pairs(CYCLE + 1)).0, 0);
    assert_eq!(SAID.take(), None, "a record that reads says no reason");
    std::fs::create_dir(scratch.path().join(record::name(RUN, CYCLE))).unwrap();
    assert_eq!(
        judged_in(&pairs(CYCLE)),
        (1, String::new()),
        "a directory at the name"
    );
    let name = record::name(RUN, CYCLE);
    let failed = format!("judged:cut: no readable {name} stands: InvalidData");
    assert_eq!(
        SAID.take(),
        Some(failed.clone()),
        "the read's error, as said"
    );
    assert_eq!(
        stood(scratch.path(), &name),
        Err(failed),
        "the read's error"
    );
}

/// Runs the ignored case `judged` in a child of the test executable, by its exact name, over the state directory `state`, with the file `out` as the child's standard output and `limit` as the size limit of the files it writes. The child spawns under the crate's interlock for children. Returns the child's exit status.
fn judged_in_a_child(state: &Path, out: &Path, limit: Option<u64>) -> std::process::ExitStatus {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let id = "storage::device::spdk::hardware_tests::batch::judged::judged";
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--ignored", "--exact", id, "--nocapture"])
        .env("KESTRIKE_CELL_RUN", RUN)
        .env("KESTRIKE_CELL_CYCLE", CYCLE.to_string())
        .env("KESTRIKE_CELL_STATE", state)
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(out).unwrap())
        .stderr(Stdio::null());
    if let Some(limit) = limit {
        let limit = libc::rlimit {
            rlim_cur: limit,
            rlim_max: limit,
        };
        // SAFETY: the closure runs in the forked child ahead of its exec and makes one call, `setrlimit`, which is async-signal-safe and reads the `limit` the closure owns.
        unsafe {
            command.pre_exec(
                move || match libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                },
            )
        };
    }
    let quiet = spawn_quiet();
    let child = command.spawn();
    drop(quiet);
    child.unwrap().wait().unwrap()
}

/// A standard output that reaches its size limit behind the case's entry gives exit 1 and no death by the signal. The ignored case runs in a child of the test executable with a file as its standard output. With no limit the child prints the harness's own header and then `RESULT`, and exits 0. With the file's size limit at the place where `RESULT` starts, and one byte past it, the header is written and the checker's line is refused: the child exits 1, ended by no signal, and the file holds no line. The header is the harness's, written ahead of the case's entry, so a limit below it is no part of this case.
#[test]
fn a_standard_output_that_reaches_its_size_limit_behind_the_case_s_entry_exits_1() {
    assert_eq!(children_awaited(), Ok(()));
    let (scratch, outputs) = (Scratch::new(), Scratch::new());
    let name = record::name(RUN, CYCLE);
    let whole = format!("{}\n", written(Row::Hit, Opened::Warm));
    state::publish(scratch.path(), &name, whole.as_bytes()).unwrap();
    let out = outputs.path().join("out");
    let free = judged_in_a_child(scratch.path(), &out, None);
    let printed = std::fs::read_to_string(&out).unwrap();
    assert_eq!(free.code(), Some(0), "{free:?}: {printed}");
    let at = printed
        .find("\nRESULT ")
        .expect("the line of a whole record");
    assert!(at > 0, "the harness's header stands ahead of the line");
    for past in [0, 1] {
        let limit = at as u64 + past;
        let limited = judged_in_a_child(scratch.path(), &out, Some(limit));
        assert_eq!(limited.code(), Some(1), "{past}: {limited:?}");
        let left = std::fs::read_to_string(&out).unwrap();
        assert_eq!(left, printed[..at + past as usize], "{past}: no line");
    }
}

/// A missing or refused variable exits 2 with no line.
#[test]
fn a_refused_variable_of_the_checker_exits_2_with_no_line() {
    let scratch = Scratch::new();
    let name = record::name(RUN, CYCLE);
    let whole = format!("{}\n", written(Row::Hit, Opened::Warm));
    state::publish(scratch.path(), &name, whole.as_bytes()).unwrap();
    let given = [
        ("RUN", OsString::from(RUN)),
        ("CYCLE", CYCLE.to_string().into()),
        ("STATE", scratch.path().into()),
    ];
    assert_eq!(judged_in(&given).0, 0);
    for at in 0..given.len() {
        let mut lacking = given.to_vec();
        lacking.remove(at);
        assert_eq!(judged_in(&lacking), (2, String::new()), "{}", given[at].0);
    }
    let refused = [
        ("RUN", "a run"),
        ("CYCLE", "-1"),
        ("STATE", "relative/state"),
    ];
    for (name, value) in refused {
        let mut other = given.to_vec();
        other.retain(|(held, _)| *held != name);
        other.push((name, value.into()));
        assert_eq!(judged_in(&other), (2, String::new()), "{name}");
    }
}

/// The result of the cell's `check` for a refused open with no owner to ask: the object whose members the cell's result line prints.
fn cell_result() -> Value {
    let scratch = Scratch::new();
    let pattern = Pattern::new(7, 4, shape(8).classes, &[1, 1, 1]).unwrap();
    let header = Header::new(RUN, CYCLE, 7, 4);
    let _live = crate::bind::fixture::Live::enter();
    let mut book = Book::create(scratch.path(), &header).unwrap();
    let ledger = Ledger {
        header,
        lines: Vec::new(),
    };
    let open = Opening {
        open: Opened::Refused,
        reason_code: "store".to_owned(),
        generation: None,
        session: None,
        owner_file: false,
        run: RUN.to_owned(),
        cycle: CYCLE,
        format_version: crate::storage::recovery::BLOCK_VERSION,
        composition: Composition::Fixture,
        clock: super::super::cell::rules::Clock::Scripted,
    };
    let scene = Scene {
        pattern: &pattern,
        open: &open,
        clean: false,
        event: Event::Plain,
        peer: None,
        start_us: None,
    };
    check(&scene, (ledger, &mut book), None, &mut || None).unwrap()
}

#[test]
fn the_cell_s_result_holds_one_spawn_guard_membership_while_its_ledger_is_locked() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::batch::judged_tests::",
        "the_cell_s_result_holds_one_spawn_guard_membership_while_its_ledger_is_locked",
    );
    crate::exact_child::run(id, std::time::Duration::from_secs(60), || {
        use super::super::cell::ledger::WRITTEN;
        use crate::bind::fixture::memberships;
        let locked = std::rc::Rc::new(std::cell::Cell::new(None));
        let seen = std::rc::Rc::clone(&locked);
        WRITTEN.set(Some(Box::new(move || seen.set(Some(memberships())))));
        let before = memberships();
        cell_result();
        assert_eq!((before, locked.get(), memberships()), (0, Some(1), 0));
    });
}

/// `RESULT` holds the members of the cell's own `check`, the six that the cell's result line states, and prints them in the order the cell's line prints them.
#[test]
fn the_result_holds_the_six_members_of_the_cell_s_check_in_its_order() {
    let members = [
        "ok",
        "open",
        "reason_code",
        "format_version",
        "first_hit_ms",
        "refill_s",
    ];
    let names = |value: &Value| -> Vec<String> {
        let object = value.as_object().expect("an object");
        object.keys().cloned().collect()
    };
    let stated = |text: &str| -> Vec<&str> {
        let place = |name: &&str| text.find(&format!("\"{name}\":")).expect(name);
        let mut placed = members.to_vec();
        placed.sort_by_key(place);
        placed
    };
    let cell = cell_result();
    let mut literal = members.map(str::to_owned).to_vec();
    literal.sort();
    assert_eq!(names(&cell), literal, "the cell's check");
    for (row, open) in [(Row::Hit, Opened::Warm), (Row::Fill, Opened::Warm)] {
        let record = format!("{}\n", written(row, open));
        let own = result(&record::read(&record).unwrap());
        assert_eq!(names(&own), names(&cell), "{row:?}");
        let (_scratch, status, out) = judged(Some(&record));
        assert_eq!(status, 0);
        assert_eq!(
            stated(&out),
            stated(&cell.to_string()),
            "{row:?}: the printed order"
        );
    }
}

/// The checker's line for the record of a run with a count of hits, byte for byte: an empty line, the tag, and the six members in the order of their names with no space between them. A line that gains a member, or spells or places one otherwise, fails here.
#[test]
fn the_result_of_a_record_with_a_count_of_hits_is_the_stored_line_byte_for_byte() {
    let record = format!("{}\n", written(Row::Hit, Opened::Warm));
    let (_scratch, status, out) = judged(Some(&record));
    let version = crate::storage::recovery::BLOCK_VERSION;
    let stored = format!(
        "\nRESULT {{\"first_hit_ms\":null,\"format_version\":{version},\"ok\":true,\"open\":\"warm\",\"reason_code\":\"Open\",\"refill_s\":null}}\n"
    );
    assert_eq!((status, out), (0, stored));
}

/// The checker's line for the record of a run with the word `each` states the member `hit_keys` with that word beside the six: for row `hit` behind a warm open it is the stored line, byte for byte, and it reads ok for either row, whose `BATCH` line states the record's fills. A record that names the word beside hits that are not its fills reads `judged:lines` with the member stated, for either row, whichever of the two counts its line states: no run with the word left it. A record that holds the member twice, or the word in another case, with a space, another word, the empty string, a number, a truth value, an array or an object in its place, is no readable record: the checker prints no line and exits 1. A null in the member's place reads as no member, as it does in a count's place, so the line holds the six alone.
#[test]
fn a_record_that_names_the_word_each_reads_with_the_member_hit_keys_in_its_result() {
    let version = crate::storage::recovery::BLOCK_VERSION;
    let record = format!("{}\n", written_each(Row::Hit, Opened::Warm));
    let (_scratch, status, out) = judged(Some(&record));
    let stored = format!(
        "\nRESULT {{\"first_hit_ms\":null,\"format_version\":{version},\"hit_keys\":\"each\",\"ok\":true,\"open\":\"warm\",\"reason_code\":\"Open\",\"refill_s\":null}}\n"
    );
    assert_eq!((status, out), (0, stored));
    let each = Value::from("each");
    for (row, open) in [(Row::Hit, Opened::Warm), (Row::Fill, Opened::Cold)] {
        let whole = written_each(row, open);
        let counts = (&whole["fills"], &whole["hits"], &whole["hit_keys"]);
        assert_eq!(
            counts,
            (&24.into(), &24.into(), &each),
            "{row:?}: the fixture"
        );
        let (_scratch, status, out) = judged(Some(&format!("{whole}\n")));
        let result = printed(&out);
        let read = (status, &result["ok"], &result["hit_keys"]);
        assert_eq!(read, (0, &true.into(), &each), "{row:?}: {result}");
        for (hits, stated) in [(64, "64"), (64, "24"), (23, "23"), (25, "24")] {
            let mut other = whole.clone();
            other["hits"] = hits.into();
            other["batch"] = stating(row, stated).into();
            let (_scratch, status, out) = judged(Some(&format!("{other}\n")));
            let result = printed(&out);
            let read = (status, &result["reason_code"], &result["hit_keys"]);
            let lines = (0, &"judged:lines".into(), &each);
            assert_eq!(read, lines, "{row:?}: {hits} hits, a line of {stated}");
            assert_eq!(result["ok"], false, "{row:?}: {hits} hits");
        }
        let text = whole.to_string();
        let twice = text.replacen('{', "{\"hit_keys\":\"each\",", 1);
        let (_scratch, status, out) = judged(Some(&twice));
        assert_eq!(
            (status, out.is_empty()),
            (1, true),
            "{row:?}: the word twice"
        );
        let others = [
            Value::from("EACH"),
            "Each".into(),
            "each ".into(),
            "all".into(),
            "".into(),
            24.into(),
            true.into(),
            serde_json::json!(["each"]),
            serde_json::json!({"each": true}),
        ];
        for value in others {
            let mut other = whole.clone();
            other["hit_keys"] = value.clone();
            let (_scratch, status, out) = judged(Some(&format!("{other}\n")));
            assert_eq!((status, out.is_empty()), (1, true), "{row:?}: {value}");
        }
        let mut null = whole.clone();
        null["hit_keys"] = Value::Null;
        let (_scratch, status, out) = judged(Some(&format!("{null}\n")));
        let result = printed(&out);
        assert_eq!((status, &result["ok"]), (0, &true.into()), "{row:?}: null");
        assert_eq!(result.as_object().unwrap().len(), 6, "{row:?}: {result}");
    }
}

/// A record of row `fill` with the word `each` is held to what read its fills back. It reads ok behind a cold open of its fills, a warm open of its gets, a `BLANK` line of a depth above 0 and a `READ` line of a digest, a count of bytes and two zeroes, where the count is whole units of 4096 bytes and one or more for each of the record's 24 fills. With no such line it reads `judged:lines`, as the record of a run whose `WORK` stood alone, and with another open at either place `judged:open`. A record that names one of the three members twice is no readable record. The case above holds such a record with a null in the word's place, which reads as one of a run with a count, to none of them.
#[test]
fn a_record_of_fills_with_the_word_each_is_held_to_its_warm_open_and_its_read_line() {
    let whole = written_each(Row::Fill, Opened::Cold);
    let (lines, open) = ("judged:lines", "judged:open");
    let reading = |line: &str| Value::from(format!("READ {line}"));
    for (member, value, reason) in [
        ("blank", "BLANK 1".into(), "Open"),
        ("blank", Value::Null, lines),
        ("blank", "BLANK 0".into(), lines),
        ("blank", "BLANK +24".into(), lines),
        ("blank", "BLANK".into(), lines),
        ("read", reading("00000000 98304 0 0"), "Open"),
        ("read", reading("00000000 94208 0 0"), lines),
        ("read", reading("00000000 98305 0 0"), lines),
        ("read", reading("00000000 4096 0 0"), lines),
        ("read", reading("00000000 1 0 0"), lines),
        ("read", Value::Null, lines),
        ("read", "WORK 89abcdef 278528 0 0".into(), lines),
        ("read", reading("89abcdef"), lines),
        ("read", reading("89ABCDEF 278528 0 0"), lines),
        ("read", reading("89abcdef 0 0 0"), lines),
        ("read", reading("89abcdef +278528 0 0"), lines),
        ("read", reading("89abcdef 278528 4096 0"), lines),
        ("read", reading("89abcdef 278528 0 1"), lines),
        ("read", reading("89abcdef 278528 0 0\n"), lines),
        ("read_open", Value::Null, open),
        ("read_open", "cold".into(), open),
        ("open", "warm".into(), open),
    ] {
        let (mut other, worded) = (whole.clone(), format!("{member}: {value}"));
        other[member] = value;
        let read = (0, Value::from(reason == "Open"), reason.into());
        assert_eq!(judged_of(&other), read, "{worded}");
    }
    for member in ["blank", "read", "read_open"] {
        let again = format!("{{\"{member}\":{},", whole[member]);
        let twice = whole.to_string().replacen('{', &again, 1);
        let (_scratch, status, out) = judged(Some(&twice));
        assert_eq!((status, out.as_str()), (1, ""), "{member} twice");
    }
}

/// The lines a run prints pass through its record to the checker. A run of each row over the simulated rig prints its two lines; the record made of the run's last open and of those lines as the run printed them reads ok at exit 0, with that open's word. The same record with the `BATCH` line in its `WORK` line's place reads `judged:lines`. A run of row `hit` with the word `each` passes the same way: its `BATCH` line states the 24 fills as its count, its record names the word, and its result states the member `hit_keys` with that word, which the result of a run with a count does not hold.
#[test]
fn the_lines_a_run_prints_read_ok_through_its_record() {
    let runs = [
        (Row::Fill, Hits::Drawn(64), 24),
        (Row::Hit, Hits::Drawn(64), 64),
        (Row::Hit, Hits::Each, 24),
    ];
    for (row, hits, count) in runs {
        let (state, dir) = (Scratch::new(), Scratch::new());
        let mut given = given(row, state.path());
        given.batch.hits = hits;
        let arena = given.batch.shape.arena(TestPlatform::heap(4096));
        let mut sim = Sim::shaped(&arena, &given.batch.shape);
        let mut now = 0u64;
        let clock = move || {
            now += 1;
            Some(now)
        };
        let mut out = Vec::new();
        let ran = super::run::sent(&mut sim, dir.path(), &given.batch, clock, &mut out);
        assert_eq!(ran.cut, None, "{row:?} {hits:?}");
        let [batch, work] = &ran.lines[..] else {
            panic!("{row:?}: two lines: {:?}", ran.lines);
        };
        assert_eq!(batch, &stating(row, &count.to_string()), "{row:?} {hits:?}");
        let text = String::from_utf8(out).unwrap();
        assert_eq!(
            text,
            format!("\n{batch}\n\n{work}\n"),
            "{row:?}: as printed"
        );
        let open = ran
            .opens
            .last()
            .expect("the open ahead of the counted work");
        let line = record::line(&given, open, (batch, work), false);
        let (_scratch, status, out) = judged(Some(&line));
        let result = printed(&out);
        let read = (status, &result["ok"], &result["open"]);
        let word = Value::from(open.open.word());
        assert_eq!(read, (0, &true.into(), &word), "{row:?}: {result}");
        let named = match hits {
            Hits::Each => Some(Value::from("each")),
            Hits::Drawn(_) => None,
        };
        assert_eq!(result.get("hit_keys"), named.as_ref(), "{row:?} {hits:?}");
        let mut other = serde_json::from_str::<Value>(line.trim_end()).unwrap();
        other["work"] = batch.as_str().into();
        assert_eq!(judged_of(&other).2, "judged:lines", "{row:?}: its lines");
    }
}
