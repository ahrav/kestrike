//! The cases of the command on fixture files: the seven lines of a driver's file, the sealed
//! rows, the members and the inputs the command does not take.

use std::ffi::OsString;

use super::super::fixtures::{Desk, counted, driver, rows};
use super::super::rows::ROWS;
use super::ended;
use crate::json::{self, Value};

/// The target of a `MEASURE` line with its value, its low and its high.
fn figures(line: &str) -> (String, [f64; 3]) {
    let object = line.strip_prefix("MEASURE ").map(json::parse);
    let Some(Ok(Value::Object(object))) = object else {
        panic!("{line} is no MEASURE line");
    };
    let number = |key: &str| match object.get(key) {
        Some(Value::Float(value)) => *value,
        Some(Value::Integer(value)) => value.to_string().parse().expect("a number"),
        other => panic!("{line} holds {other:?} under {key}"),
    };
    let Some(Value::String(target)) = object.get("target") else {
        panic!("{line} names no target");
    };
    (target.to_string(), ["value", "low", "high"].map(number))
}

/// The targets of `out`'s lines, after checking that each line's value stands inside its bounds.
fn targets(out: &str) -> Vec<String> {
    let bounded = out.lines().map(figures);
    let bounded = bounded.map(|(target, [value, low, high])| {
        assert!(
            low <= value && value <= high,
            "{target}: {low} {value} {high}"
        );
        target
    });
    bounded.collect()
}

fn kind_rows(rows: &[&str]) -> Vec<String> {
    rows.iter().map(|row| format!("io2.{row}")).collect()
}

/// A driver's file made from the tape, with 368 counting samples or more for each p99 row, gives
/// the kind's seven lines in the rows' order, each with its value inside its bounds and no
/// members, and one note that counts the samples that count for no measure.
#[test]
fn the_driver_s_file_prints_the_seven_lines() {
    let driver = driver();
    let steady = &driver[rows(&driver, "steady")];
    let count = |mark: &str| steady.iter().filter(|line| line.contains(mark)).count();
    for mark in ["\"hit\"", ",241011,\"hit\"", "\"acked\""] {
        assert!(
            count(mark) >= 368,
            "{} steady rows with {mark}",
            count(mark)
        );
    }
    let ended = Desk::new().lines(&driver, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(targets(&ended.out), kind_rows(&ROWS));
    assert!(!ended.out.contains("members"), "{}", ended.out);
    let misses = count("\"miss\"");
    let note = format!(
        "measure-pair: {misses} samples are neither a hit nor an acknowledged fill and count for \
         no measure"
    );
    assert_eq!(ended.err, [note]);
}

/// A driver's file that ends in a `failed` line prints no line and exits 1 with the line's phase,
/// key, cause and offset, whether the driver stopped behind a closed phase or inside an open one.
#[test]
fn a_driver_s_file_ended_by_a_failed_line_prints_no_line_and_names_it() {
    let mut driver = driver();
    let stopped = [
        (
            driver.len() - 1,
            r#"{"failed":{"phase":"read_back","key":77,"why":"differs","offset":12}}"#,
            "the driver stopped in the phase read_back at key 77: differs, offset 12",
        ),
        (
            rows(&driver, "steady").start + 5,
            r#"{"failed":{"phase":"steady","key":3,"why":"miss","offset":null}}"#,
            "the driver stopped in the phase steady at key 3: miss, offset null",
        ),
    ];
    for (at, line, named) in stopped {
        driver.truncate(at);
        driver.push(line.to_owned());
        let ended = Desk::new().lines(&driver, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{line}");
        let refusal = format!("line {}: {named}", at + 1);
        assert!(ended.err[0].ends_with(&refusal), "{:?}", ended.err);
    }
}

/// With a targets file of two rows the command prints those two lines, as it prints them with
/// no targets file, and a note for each of the five others; with a targets file of no row it
/// prints no line, notes all seven and exits 0.
#[test]
fn a_targets_file_prints_only_the_rows_it_holds() {
    let desk = Desk::new();
    let driver = driver();
    let all = desk.lines(&driver, &[]);
    let left_out = |err: &[String], row: &str| {
        let note =
            format!("measure-pair: \"io2.{row}\": left out; the targets file holds no such target");
        err.contains(&note)
    };
    let held = [ROWS[2], ROWS[6]];
    let two =
        r#"{"kind":"io2","targets":[{"id":"io2.hit-latency-p99"},{"id":"io2.fill-throughput"}]}"#;
    let two = desk.put("two.json", two);
    let ended = desk.lines(&driver, &["--targets", two.to_str().expect("UTF-8")]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(targets(&ended.out), kind_rows(&held));
    let kept: Vec<&str> = all.out.lines().collect();
    assert_eq!(ended.out.lines().collect::<Vec<_>>(), [kept[2], kept[6]]);
    for row in ROWS {
        assert_eq!(left_out(&ended.err, row), !held.contains(&row), "{row}");
    }
    let none = desk.put("none.json", r#"{"kind":"io2","targets":[]}"#);
    let ended = desk.lines(&driver, &["--targets", none.to_str().expect("UTF-8")]);
    assert_eq!((ended.code, ended.out.as_str()), (0, ""), "{:?}", ended.err);
    assert!(
        ROWS.iter().all(|row| left_out(&ended.err, row)),
        "{:?}",
        ended.err
    );
}

/// Each line of a driver's file whose header names members carries them behind its bounds, in
/// the header's order.
#[test]
fn a_line_carries_the_members_its_header_names() {
    let mut driver = driver();
    driver[0] = driver[0].replace(r#""members":{}"#, r#""members":{"warm":1,"depth":8}"#);
    let ended = Desk::new().lines(&driver, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(targets(&ended.out), kind_rows(&ROWS));
    for line in ended.out.lines() {
        assert!(
            line.ends_with(r#", "members": {"warm": 1, "depth": 8}}"#),
            "{line}"
        );
    }
}

/// A row with no counting sample, and one whose samples give no rank on one side of the
/// interval, gives a note and no line, and the other six lines stand. A refused fill is a row:
/// the file is taken where the closing line's `fills` and `read_back` leave it out, and the note
/// on the samples that count for no measure counts it.
#[test]
fn a_row_without_a_rank_gives_a_note_and_no_line() {
    let base = driver();
    let steady = rows(&base, "steady");
    let misses = steady
        .clone()
        .filter(|at| base[*at].contains("\"miss\""))
        .count() as u64;
    let no_rank = "fill-latency-p99: 100 samples give no upper order rank at 95 percent";
    for (kept, note) in [(0, "fill-latency-p99: no counting sample"), (100, no_rank)] {
        let mut lines = base.clone();
        let fills = steady.clone().filter(|at| base[*at].contains("\"fill\""));
        for at in fills.skip(kept) {
            lines[at] = lines[at].replace("\"acked\"", "\"refused\"");
        }
        let refused = misses - kept as u64;
        let closing = counted(&base[base.len() - 1], "fills", |fills| fills - refused);
        *lines.last_mut().expect("a line") = counted(&closing, "read_back", |read| read - refused);
        let ended = Desk::new().lines(&lines, &[]);
        assert_eq!(ended.code, 0, "{:?}", ended.err);
        let printed: Vec<&str> = ROWS.iter().copied().filter(|row| *row != ROWS[4]).collect();
        assert_eq!(targets(&ended.out), kind_rows(&printed));
        let uncounted = misses + refused;
        let notes = [
            format!(
                "measure-pair: {uncounted} samples are neither a hit nor an acknowledged fill and \
                 count for no measure"
            ),
            format!("measure-pair: {note}"),
        ];
        assert_eq!(ended.err, notes);
    }
}

/// A command line outside the usage exits 2 with the usage and prints no line.
#[test]
fn a_command_line_outside_the_usage_exits_2() {
    for (words, reason) in [
        (&[][..], "the word is missing"),
        (&["judge"], "unknown word"),
        (&["lines", "--samples", "s"], "--workload is missing"),
        (&["lines", "--workload", "w"], "--samples is missing"),
        (&["lines", "--class", "noise"], "unknown argument"),
    ] {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        let ended = ended(&args);
        assert_eq!((ended.code, ended.out.as_str()), (2, ""), "{words:?}");
        assert!(ended.err[0].contains(reason), "{words:?}: {:?}", ended.err);
        assert!(
            ended.err[0].contains("usage: measure-pair lines"),
            "{words:?}"
        );
    }
}

/// A samples file whose first line names no form the command reads prints no line: a header of
/// the hit gate's form is a usage fault, and any other first line and an absent file exit 1.
#[test]
fn a_first_line_of_another_form_prints_no_line() {
    let desk = Desk::new();
    let driver = driver();
    let gate = r#"{"previous":"none","rate":400,"records":[[8192,48]],"requests":3200,"seed":1,"slots":2,"source":0,"started_unix_ms":0,"weights":[1],"workload":"request-weighted"}"#;
    let unread = "the file is in the hit gate's form, and the command reads form 2 alone";
    for (first, code, reason) in [
        (gate.to_owned(), 2, unread),
        (
            driver[0].replace("\"form\":2", "\"form\":1"),
            1,
            "line 1 is no header of a samples form",
        ),
        (driver[2].clone(), 1, "line 1 is no JSON object"),
        (" ".repeat(65_537), 1, "line 1 is longer than 65536 bytes"),
    ] {
        let mut lines = driver.clone();
        lines[0] = first;
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (code, ""), "{reason}");
        assert!(ended.err[0].contains(reason), "{:?}", ended.err);
    }
    let absent = [
        "lines",
        "--workload",
        "absent.json",
        "--samples",
        "absent.jsonl",
    ];
    let ended = ended(&absent.map(OsString::from));
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
}
