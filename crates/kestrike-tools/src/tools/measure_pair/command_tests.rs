//! The cases of the command on fixture files: the lines of each form, the sealed rows, the
//! members, the record and the inputs the command does not take.

use std::cell::RefCell;
use std::ffi::{CStr, CString, OsString};
use std::fs::{self, File, Permissions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use super::super::fixtures::{
    Desk, SEED, SUSTAINED, WIDE, WORKLOAD, admitted, counted, driver, driver_for, ended, errored,
    flying, gate, gate_of, held, latencies, member, noted, number, recorded, rows, stamp, text,
    uncounted, with, workload,
};
use super::super::rows::ROWS;
use super::{Behind, Ended, created as published, duplicate, entered, linked, written};
use crate::json::{self, Value};
use crate::measure::workload::Workload;
use crate::verify_receipts::open_followed;

/// The command on a file that the measuring driver itself writes.
#[path = "driver_file_tests.rs"]
mod driver_file;

/// The command on a driver's header `patches`, the marks of a line and a row's last members.
#[path = "marks_tests.rs"]
mod marks;

/// The command on a phase's two bounds, the earlier form of a driver's file and the cap.
#[path = "bounds_tests.rs"]
mod bounds;

/// The command on the groups of page lines around a driver's saturation span.
#[path = "page_tests.rs"]
mod page;

/// The command on the files of a driver whose client held one request of a closed loop.
#[path = "held_slot_tests.rs"]
mod held_slot;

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
    rows.iter().map(|row| format!("io2-served.{row}")).collect()
}

/// The end of a line of the hit gate's file that names no member: its `members` hold the mark
/// of a form that states no digests of a patch set, and nothing else.
const GATE_MARK: &str = r#", "members": {"no_digests": 1}}"#;

/// The large row is held to its own requests. The driver's fixture with two hits of the large
/// object ended in an error keeps its three hit quantiles, two of the 2,401 requests they
/// expect, and the large row alone gives its note, two of the large object's GETs of a key of
/// the population.
#[test]
fn the_large_row_alone_gives_its_note_where_its_own_requests_ended_otherwise() {
    let driver = driver();
    let steady = rows(&driver, "steady");
    let large = |at: &usize| driver[*at].contains(",241011,\"hit\"");
    let larges: Vec<usize> = steady.filter(large).collect();
    let failed = larges[..2].iter();
    let lines = failed.fold(driver.clone(), |lines, at| errored(&lines, *at));
    let ended = Desk::new().lines(&lines, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    let printed: Vec<&str> = ROWS.iter().copied().filter(|row| *row != ROWS[3]).collect();
    assert_eq!(targets(&ended.out), kind_rows(&printed));
    let note = others(ROWS[3], 2, larges.len());
    assert!(ended.err.contains(&note), "{note}\n{:?}", ended.err);
    assert_eq!(noted(&ended).len(), 2, "{:?}", ended.err);
}

/// The hit gate's file, with 368 hits of the large record or more, gives the kind's four
/// hit-latency lines, each with its value inside its bounds and, as its one member, the mark of
/// a form that states no digests of a patch set, and one note that counts the samples that are
/// no hits.
#[test]
fn the_hit_gate_s_file_prints_the_four_hit_latency_lines() {
    let gate = gate();
    let large = gate.iter().filter(|line| line.ends_with(",2,\"hit\",0]"));
    assert!(large.count() >= 368, "368 hits of the large record or more");
    let ended = Desk::new().lines(&gate, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(targets(&ended.out), kind_rows(&ROWS[..4]));
    for line in ended.out.lines() {
        assert!(line.ends_with(GATE_MARK), "{line}");
        assert_eq!(line.matches("members").count(), 1, "{line}");
    }
    let note = "measure-pair: 3 samples are neither a hit nor an acknowledged fill and count for \
                no measure: 0 planned misses, 1 refused, 2 failed";
    assert_eq!(ended.err, [note]);
    assert_eq!(uncounted(&gate), note);
}

/// A workload file above the span's or the rate's ceiling is refused under the file's path, as
/// a refusal of the workload reader is, at exit 1 with no line: a span of 96 GiB and a rate of
/// 13,901 requests a second, each named by its place in the file with its value and the
/// ceiling, beside the fixture's samples file, which the command does not reach. The file at
/// each ceiling, 95 GiB and 13,900 a second, is taken: beside the hit gate's file made for it,
/// the command prints lines at exit 0.
#[test]
fn a_workload_file_above_the_span_s_or_the_rate_s_ceiling_is_refused_under_its_path() {
    let desk = Desk::new();
    for (place, key, fixture, ceiling) in [
        ("sizes", "volume_gib", 1, 95_u64),
        ("rates", "requests_per_second", 400, 13_900),
    ] {
        let stated = format!("\"{key}\": {fixture}");
        assert_eq!(WORKLOAD.matches(&stated).count(), 1, "{stated}");
        let valued = |value: u64| WORKLOAD.replace(&stated, &format!("\"{key}\": {value}"));
        let at = valued(ceiling);
        desk.put("workload.json", &at);
        let at = Workload::read(at.as_bytes()).expect("the workload reads");
        let ended = desk.lines(&gate_of(&at, SEED), &[]);
        assert_eq!(ended.code, 0, "{key} at {ceiling}: {:?}", ended.err);
        assert!(ended.out.starts_with("MEASURE "), "{key} at {ceiling}");
        let path = desk.put("workload.json", &valued(ceiling + 1));
        let ended = desk.lines(&gate(), &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{key}");
        let above = ceiling + 1;
        let refusal = format!(
            "measure-pair: {path:?}: {place}.{key}: {above} is above the ceiling of {ceiling}"
        );
        assert_eq!(ended.err, [refusal], "{key}");
    }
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
         no measure: {misses} planned misses, 0 refused, 0 failed"
    );
    assert_eq!(noted(&ended), [note]);
}

/// The lines of a driver's file take their kind from the workload file given. Under a workload
/// file of the kind `io9`, with the driver's file that the fixture makes for that workload
/// file, the command prints the seven lines, each a target of `io9`. The fixture writes its
/// header's kind from the workload file it is made for: a header of the cases' own kind is
/// refused here as another kind than the workload file's.
#[test]
fn a_driver_s_file_of_another_kind_prints_the_seven_lines_of_that_kind() {
    let other = WORKLOAD.replace("\"kind\": \"io2-served\"", "\"kind\": \"io9\"");
    assert_ne!(other, WORKLOAD);
    let desk = Desk::new();
    desk.put("workload.json", &other);
    let other = Workload::read(other.as_bytes()).expect("the workload reads");
    let ended = desk.lines(&driver_for(&other, SEED), &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    let rows: Vec<String> = ROWS.iter().map(|row| format!("io9.{row}")).collect();
    assert_eq!(targets(&ended.out), rows);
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
        let desk = Desk::new();
        let ended = desk.lines(&driver, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{line}");
        let refusal = format!("line {}: {named}", at + 1);
        assert!(ended.err[0].ends_with(&refusal), "{:?}", ended.err);
        desk.unrecorded(&text(&driver), &ended);
    }
}

/// A driver's file states its driver's build, and a run on a build with debug assertions is a
/// rehearsal. From the fixture, whose header states `false`, the command prints the kind's seven
/// lines. From the same rows under a header that states `true` it prints no latency line and no
/// throughput line and gives one note, at exit 0, and its record is the other file's but for
/// the header's word and the digest of its own bytes, which differ in that word. Beside a
/// targets file of two rows or of none it gives that one note alone
/// as well. A rehearsal is read as any file is: one whose header names another workload file's
/// digest is refused at exit 1 and creates no record. From the same rows under a header without
/// the member the command prints no line, exits 1 with the member's name and creates no record.
#[test]
fn a_driver_s_file_gives_its_lines_by_the_build_its_header_states() {
    let desk = Desk::new();
    let driver = driver();
    let stated = ",\"debug_assertions\":false}";
    assert!(driver[0].ends_with(stated), "{}", driver[0]);
    let headed = |to: &str| {
        let mut lines = driver.clone();
        lines[0] = driver[0].replace(stated, to);
        lines
    };
    let (printed, mut kept) = recorded(&desk, &driver, "release.json");
    assert_eq!(targets(&printed.out), kind_rows(&ROWS));
    assert_eq!(held(&kept, &["debug_assertions"]), "false");

    let debug = headed(",\"debug_assertions\":true}");
    let (ended, record) = recorded(&desk, &debug, "debug.json");
    assert_eq!(ended.out, "");
    let note = "measure-pair: the driver ran with debug assertions, and its lines are no lines \
                of the kind: the file gives no latency line and no throughput line";
    assert_eq!(ended.err, [note]);
    assert_eq!(ended, desk.lines(&debug, &[]), "without --record");
    let Value::Object(members) = &mut kept else {
        panic!("{kept:?} is no object");
    };
    assert_eq!(members.len(), 24, "the record's members");
    *members.get_mut("debug_assertions").expect("the member") = Value::Bool(true);
    let digest = format!("\"{}\"", sha256(text(&debug)));
    *members.get_mut("samples_sha256").expect("the member") =
        json::parse(&digest).expect("a JSON text");
    assert_eq!(record, kept, "the rehearsal's record");
    let two = r#"{"kind":"io2-served","targets":[{"id":"io2-served.hit-latency-p99"},{"id":"io2-served.fill-throughput"}]}"#;
    for (name, targets) in [
        ("two.json", two),
        ("none.json", r#"{"kind":"io2-served","targets":[]}"#),
    ] {
        let path = desk.put(name, targets);
        let beside = desk.lines(&debug, &["--targets", path.to_str().expect("UTF-8")]);
        assert_eq!(beside, ended, "beside {name}");
    }

    let digest = "\"workload_sha256\":\"";
    let at = debug[0].find(digest).expect("the header's digest") + digest.len();
    let mut other = debug.clone();
    let turned = if &debug[0][at..=at] == "0" { "1" } else { "0" };
    other[0].replace_range(at..=at, turned);
    let ended = desk.lines(&other, &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    let refusal = format!(
        "the header names another workload file's digest: it names {}, and the workload file's \
         is {}",
        &other[0][at..at + 64],
        &debug[0][at..at + 64]
    );
    assert!(ended.err[0].ends_with(&refusal), "{:?}", ended.err);
    desk.unrecorded(&text(&other), &ended);

    let bare = headed("}");
    let ended = desk.lines(&bare, &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    let refusal = "line 1: is a header that holds no member debug_assertions";
    assert!(ended.err[0].ends_with(refusal), "{:?}", ended.err);
    desk.unrecorded(&text(&bare), &ended);
}

/// The record states the caller's form as the header states it, and the command decides
/// nothing on it. The fixture's header holds no member `caller`: its record holds none, so
/// silence states no `polling`. With `"caller":"polling"` ahead of the header's last member
/// the command prints the fixture's lines and notes, and the record is the fixture's with the
/// member `caller` behind its last and the digest of the file's own bytes. A header that
/// states another word gives that word the same way, one with a quote, a backslash and a
/// letter outside ASCII among them. A `caller` that is no text is refused at
/// line 1 and creates no record.
///
/// The case rejects a record that writes `polling` whatever the header holds, one that writes
/// the word with no escape, and a command that withholds or changes a line by the member.
#[test]
fn the_record_states_the_caller_s_form_as_the_header_states_it() {
    let desk = Desk::new();
    let driver = driver();
    let stated = ",\"debug_assertions\":false}";
    let headed = |caller: &str| {
        let mut lines = driver.clone();
        lines[0] = driver[0].replace(stated, &format!(",\"caller\":{caller}{stated}"));
        assert_ne!(lines[0], driver[0]);
        lines
    };
    let (silent, kept) = recorded(&desk, &driver, "silent.json");
    let Value::Object(members) = &kept else {
        panic!("{kept:?} is no object");
    };
    assert_eq!(members.get("caller"), None, "a silent header's record");
    let escaped = r#"a \"quoted\" back\\slash \u00e9"#;
    for (at, word) in ["polling", "waiting", escaped].into_iter().enumerate() {
        let quoted = format!("\"{word}\"");
        let lines = headed(&quoted);
        let (ended, record) = recorded(&desk, &lines, &format!("caller-{at}.json"));
        assert_eq!(ended, silent, "{word} moves no line and no note");
        let mut expected = members.clone();
        let digest = format!("\"{}\"", sha256(text(&lines)));
        *expected.get_mut("samples_sha256").expect("the member") =
            json::parse(&digest).expect("a JSON text");
        expected.insert("caller", json::parse(&quoted).expect("a JSON text"));
        assert_eq!(record, Value::Object(expected), "the record under {word}");
    }
    let numbered = headed("7");
    let ended = desk.lines(&numbered, &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    let refusal = "line 1: is no header of form 2";
    assert!(ended.err[0].ends_with(refusal), "{:?}", ended.err);
    desk.unrecorded(&text(&numbered), &ended);
}

/// With a targets file of two rows the command prints those two lines, as it prints them with
/// no targets file, and a note for each of the five others; with a targets file of no row it
/// prints no line, notes all seven and exits 0. Beside the hit gate's file, which gives four
/// rows, the same two-row file prints the one line of the four it holds and a note for each of
/// the three others, and none for a row the form does not give; a file of two of the four rows
/// prints those two lines and a note for each of the two others; and the file of no row prints
/// no line, notes the four and exits 0.
#[test]
fn a_targets_file_prints_only_the_rows_it_holds() {
    let desk = Desk::new();
    let driver = driver();
    let all = desk.lines(&driver, &[]);
    let left_out = |err: &[String], row: &str| {
        let note = format!(
            "measure-pair: \"io2-served.{row}\": left out; the targets file holds no such target"
        );
        err.contains(&note)
    };
    let held = [ROWS[2], ROWS[6]];
    let two = r#"{"kind":"io2-served","targets":[{"id":"io2-served.hit-latency-p99"},{"id":"io2-served.fill-throughput"}]}"#;
    let two = desk.put("two.json", two);
    let ended = desk.lines(&driver, &["--targets", two.to_str().expect("UTF-8")]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(targets(&ended.out), kind_rows(&held));
    let kept: Vec<&str> = all.out.lines().collect();
    assert_eq!(ended.out.lines().collect::<Vec<_>>(), [kept[2], kept[6]]);
    for row in ROWS {
        assert_eq!(left_out(&ended.err, row), !held.contains(&row), "{row}");
    }
    let none = desk.put("none.json", r#"{"kind":"io2-served","targets":[]}"#);
    let ended = desk.lines(&driver, &["--targets", none.to_str().expect("UTF-8")]);
    assert_eq!((ended.code, ended.out.as_str()), (0, ""), "{:?}", ended.err);
    assert!(
        ROWS.iter().all(|row| left_out(&ended.err, row)),
        "{:?}",
        ended.err
    );

    let gate = gate();
    let all = desk.lines(&gate, &[]);
    let ended = desk.lines(&gate, &["--targets", two.to_str().expect("UTF-8")]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    let kept: Vec<&str> = all.out.lines().collect();
    assert_eq!(ended.out.lines().collect::<Vec<_>>(), [kept[2]]);
    for (at, row) in ROWS.iter().enumerate() {
        let noted = at < 4 && at != 2;
        assert_eq!(left_out(&ended.err, row), noted, "{row}");
    }
    let pair = r#"{"kind":"io2-served","targets":[{"id":"io2-served.hit-latency-p50"},{"id":"io2-served.hit-latency-large-p99"}]}"#;
    let pair = desk.put("pair.json", pair);
    let ended = desk.lines(&gate, &["--targets", pair.to_str().expect("UTF-8")]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(ended.out.lines().collect::<Vec<_>>(), [kept[0], kept[3]]);
    for (at, row) in ROWS.iter().enumerate() {
        let noted = at == 1 || at == 2;
        assert_eq!(left_out(&ended.err, row), noted, "{row}");
    }
    let ended = desk.lines(&gate, &["--targets", none.to_str().expect("UTF-8")]);
    assert_eq!((ended.code, ended.out.as_str()), (0, ""), "{:?}", ended.err);
    for (at, row) in ROWS.iter().enumerate() {
        assert_eq!(left_out(&ended.err, row), at < 4, "{row}");
    }
}

/// A targets file the targets reader refuses, or one that is unread, prints no line beside a
/// samples file of either form: the command exits 1 with the file's path in its refusal and
/// does not read it as no targets file. The files: one of another kind than the workload
/// file's, one that names a row the kind does not hold, one that is no JSON, and a path with
/// no entry. With `--record` the ending is the same and no entry stands at the record's path.
#[test]
fn a_targets_file_that_is_refused_prints_no_line() {
    let desk = Desk::new();
    let record = desk.path("refused.json");
    for samples in [driver(), gate()] {
        for (name, body) in [
            ("other.json", Some(r#"{"kind":"ebs","targets":[]}"#)),
            (
                "unknown.json",
                Some(r#"{"kind":"io2-served","targets":[{"id":"io2-served.hit-latency-p75"}]}"#),
            ),
            ("broken.json", Some("{")),
            ("absent.json", None),
        ] {
            let path = body.map_or_else(|| desk.path(name), |body| desk.put(name, body));
            let path = path.to_str().expect("UTF-8");
            let ended = desk.lines(&samples, &["--targets", path]);
            assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{name}");
            assert!(ended.err[0].contains(name), "{name}: {:?}", ended.err);
            let words = [
                "--targets",
                path,
                "--record",
                record.to_str().expect("UTF-8"),
            ];
            assert_eq!(desk.lines(&samples, &words), ended, "{name} with --record");
            let entry = fs::symlink_metadata(&record).expect_err("no record for a refused input");
            assert_eq!(entry.kind(), io::ErrorKind::NotFound, "{name}: {entry}");
        }
    }
}

/// Each line carries the run's members behind its bounds: the header's members of a driver's
/// file, in the header's order, and the `--member` words beside the hit gate's file, in the
/// words' order, wherever the words stand among the others, ahead of the form's mark. The
/// members change nothing else:
/// each line is the line of the same file without members with the members ahead of its
/// closing brace, and the notes are the same. A name holds every byte ahead of the word's last
/// `=`. The word beside a driver's file is refused.
#[test]
fn a_line_carries_the_members_the_run_names() {
    let desk = Desk::new();
    let bare = driver();
    let mut driver = bare.clone();
    driver[0] = driver[0].replace(r#""members":{}"#, r#""members":{"warm":1,"depth":8}"#);
    let words = ["--member", "warm=1", "--member", "depth=8"];
    let suffix = r#", "members": {"warm": 1, "depth": 8}}"#;
    // The lines `plain` with `suffix` in the place of `end`, the end of each of them.
    let membered = |plain: &str, end: &str, suffix: &str| -> String {
        let lines = plain.lines().map(|line| {
            let body = line
                .strip_suffix(end)
                .expect("a line ends as its file's lines do");
            format!("{body}{suffix}\n")
        });
        lines.collect()
    };
    // The hit gate's lines hold the words' members ahead of the form's mark.
    let marked = r#", "members": {"warm": 1, "depth": 8, "no_digests": 1}}"#;
    for (plain, ended, rows, end, suffix) in [
        (
            desk.lines(&bare, &[]),
            desk.lines(&driver, &[]),
            &ROWS[..],
            "}",
            suffix,
        ),
        (
            desk.lines(&gate(), &[]),
            desk.lines(&gate(), &words),
            &ROWS[..4],
            GATE_MARK,
            marked,
        ),
    ] {
        assert_eq!(ended.code, 0, "{:?}", ended.err);
        assert_eq!(targets(&ended.out), kind_rows(rows));
        assert_eq!(ended.out, membered(&plain.out, end, suffix));
        assert_eq!(ended.err, plain.err);
    }
    let plain = desk.lines(&gate(), &[]);
    let samples = desk.path("samples.jsonl");
    let workload = desk.path("workload.json");
    let mut args: Vec<OsString> = ["lines", "--member", "warm=1", "--workload"]
        .map(OsString::from)
        .to_vec();
    args.push(workload.into());
    args.extend(["--member", "depth=8", "--samples"].map(OsString::from));
    args.push(samples.into());
    let ended = ended(&args);
    let both = membered(&plain.out, GATE_MARK, marked);
    assert_eq!((ended.code, &ended.out), (0, &both));
    let ended = desk.lines(&gate(), &["--member", "a=b=1"]);
    assert_eq!(
        ended.out,
        membered(
            &plain.out,
            GATE_MARK,
            r#", "members": {"a=b": 1, "no_digests": 1}}"#
        )
    );
    let ended = desk.lines(&driver, &["--member", "burst=64"]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""));
    let refusal = "--member stands beside a driver's file, whose header names its members";
    assert!(ended.err[0].ends_with(refusal), "{:?}", ended.err);
}

/// A row with no counting sample, and one whose samples give no rank on one side of the
/// interval, gives a note and no line, and the other lines stand. Under weights that draw no
/// GET of the large record, the large row of the hit gate's file expects no request and holds
/// no counting sample; under weights that draw the large record once in 301, its hits give no
/// upper rank for the 99th percentile.
#[test]
fn a_row_without_a_rank_gives_a_note_and_no_line() {
    for (weights, none) in [("[1, 1, 0, 1]", true), ("[100, 100, 1, 100]", false)] {
        let file = WORKLOAD.replace("[1, 1, 1, 1]", weights);
        let desk = Desk::new();
        desk.put("workload.json", &file);
        let file = Workload::read(file.as_bytes()).expect("the workload reads");
        let lines = gate_of(&file, SEED);
        let large = lines[1..]
            .iter()
            .filter(|line| line.contains(",2,\"hit\","));
        let large = large.count();
        assert_eq!(large == 0, none, "{large} hits of the large record");
        let ended = desk.lines(&lines, &[]);
        assert_eq!(ended.code, 0, "{:?}", ended.err);
        assert_eq!(targets(&ended.out), kind_rows(&ROWS[..3]));
        let note = match large {
            0 => "no counting sample".to_owned(),
            large => format!("{large} samples give no upper order rank at 95 percent"),
        };
        let notes = [
            uncounted(&lines),
            format!("measure-pair: hit-latency-large-p99: {note}"),
        ];
        assert_eq!(ended.err, notes);
    }
}

/// The note of a latency row that the bound on other outcomes leaves out.
fn others(row: &str, others: usize, expected: usize) -> String {
    format!(
        "measure-pair: {row}: {others} of the {expected} requests the row expects ended with \
         another outcome, above one in a thousand"
    )
}

/// A latency row gives its line where at most one in a thousand of the requests it expects
/// ended with another outcome, and a note with both counts and no line past that, in both
/// forms; the record states the two counts of each latency row.
///
/// The hit gate's fixture holds 3,200 GETs, three of them no hits and none of those of the
/// large record: its four lines stand. With a fourth GET of a small record ended in an error,
/// the three hit quantiles give their notes and the large row its line; with a GET of the
/// large record missed instead, the large row gives its note as well, since one of its some
/// 800 requests is more than one in a thousand.
///
/// The driver's fixture holds 2,401 steady GETs of a key of the population, all hits, and 799
/// of a key outside it, each a miss with its acknowledged fill. With two GETs of the
/// population ended in an error the seven lines stand, and with a third the three hit
/// quantiles give their notes. With one fill refused, the fills' row gives its note, and a
/// refused fill is a row the file may hold.
#[test]
fn a_latency_row_under_other_outcomes_gives_a_note_past_one_in_a_thousand() {
    let desk = Desk::new();
    let record = |lines: &[String], name: &str| recorded(&desk, lines, name);

    let gate = gate();
    let hit = |large: bool| {
        let hit = (1..gate.len())
            .find(|at| gate[*at].contains("\"hit\"") && gate[*at].contains(",2,\"hit\",") == large);
        hit.expect("a hit")
    };
    let ended_as = |at: usize, stratum: &str| {
        let mut lines = gate.clone();
        lines[at] = lines[at].replace("\"hit\"", stratum);
        lines
    };
    let larges = gate[1..].iter().filter(|line| member(line, 4) == "2");
    let larges = larges.count();
    let (ended, stated) = record(&gate, "under.json");
    assert_eq!(targets(&ended.out), kind_rows(&ROWS[..4]));
    assert_eq!(ended.err, [uncounted(&gate)]);
    let counts = |requests: usize, others: usize| {
        format!(r#"{{"requests": {requests}, "others": {others}}}"#)
    };
    for row in &ROWS[..3] {
        assert_eq!(held(&stated, &["expected", *row]), counts(3200, 3), "{row}");
    }
    assert_eq!(held(&stated, &["expected", ROWS[3]]), counts(larges, 0));
    // The hit gate's record states the four hit-latency rows and no other.
    let whole = format!(
        r#"{{"hit-latency-p50": {0}, "hit-latency-p90": {0}, "hit-latency-p99": {0}, "hit-latency-large-p99": {1}}}"#,
        counts(3200, 3),
        counts(larges, 0)
    );
    assert_eq!(held(&stated, &["expected"]), whole);
    let errored_hit = ended_as(hit(false), "\"error\"");
    let (ended, stated) = record(&errored_hit, "over.json");
    assert_eq!(targets(&ended.out), kind_rows(&ROWS[3..4]));
    let hits = ROWS[..3].iter().map(|row| others(row, 4, 3200));
    let four = "measure-pair: 4 samples are neither a hit nor an acknowledged fill and count for \
                no measure: 0 planned misses, 1 refused, 3 failed";
    assert_eq!(uncounted(&errored_hit), four);
    let notes: Vec<String> = [four.to_owned()].into_iter().chain(hits).collect();
    assert_eq!(ended.err, notes);
    assert_eq!(held(&stated, &["expected", ROWS[0]]), counts(3200, 4));
    let ended = desk.lines(&ended_as(hit(true), "\"miss\""), &[]);
    assert_eq!((ended.code, ended.out.as_str()), (0, ""), "{:?}", ended.err);
    assert_eq!(ended.err[4], others(ROWS[3], 1, larges));

    let driver = driver();
    let steady = rows(&driver, "steady");
    let marked = |mark: &str| {
        let marked = steady.clone().filter(|at| driver[*at].contains(mark));
        marked.collect::<Vec<usize>>()
    };
    let (hits, misses) = (marked("\"hit\""), marked("\"miss\"").len());
    let small = hits
        .iter()
        .filter(|at| !driver[**at].contains(",241011,\"hit\""));
    let small: Vec<usize> = small.copied().collect();
    let failed = |count: usize| {
        let failed = small[..count].iter();
        failed.fold(driver.clone(), |lines, at| errored(&lines, *at))
    };
    let under = hits.len() / 1000;
    assert_eq!((hits.len(), misses, under), (2_401, 799, 2));
    let (ended, stated) = record(&failed(under), "driver-under.json");
    assert_eq!(targets(&ended.out), kind_rows(&ROWS));
    let two_failed = "measure-pair: 801 samples are neither a hit nor an acknowledged fill and \
                      count for no measure: 799 planned misses, 0 refused, 2 failed";
    assert_eq!(noted(&ended), [two_failed]);
    assert_eq!(uncounted(&failed(under)), two_failed);
    assert_eq!(held(&stated, &["expected", ROWS[0]]), counts(2_401, 2));
    assert_eq!(held(&stated, &["expected", ROWS[4]]), counts(799, 0));
    // The large row expects the large object's GETs of a key of the population alone: the
    // fixture's planned misses of that object are requests of the fills' row and none of its.
    let population = workload().population_objects();
    let larges = |outside: bool| {
        let larges = steady.clone().filter(|at| {
            let line = &driver[*at];
            let large = line.contains("\"get\"") && number(line, 5) == 241_011;
            large && (number(line, 4) >= population) == outside
        });
        larges.count()
    };
    assert!(
        larges(true) > 0,
        "the tape plans misses of the large object"
    );
    assert_eq!(
        held(&stated, &["expected", ROWS[3]]),
        counts(larges(false), 0)
    );
    let ended = desk.lines(&failed(under + 1), &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(targets(&ended.out), kind_rows(&ROWS[3..]));
    let hits = ROWS[..3].iter().map(|row| others(row, 3, 2_401));
    let three = uncounted(&failed(under + 1));
    assert!(
        three.ends_with(": 799 planned misses, 0 refused, 3 failed"),
        "{three}"
    );
    let notes: Vec<String> = [three].into_iter().chain(hits).collect();
    assert_eq!(noted(&ended), notes);

    let fill = steady.clone().find(|at| driver[*at].contains("\"fill\""));
    let fill = fill.expect("a fill");
    let mut refused = driver.clone();
    refused[fill] = refused[fill].replace("\"acked\"", "\"refused\"");
    let last = refused.len() - 1;
    let closing = counted(&refused[last], "fills", |fills| fills - 1);
    refused[last] = counted(&closing, "read_back", |read| read - 1);
    let (ended, stated) = record(&admitted(&refused), "fills-over.json");
    let printed: Vec<&str> = ROWS.iter().copied().filter(|row| *row != ROWS[4]).collect();
    assert_eq!(targets(&ended.out), kind_rows(&printed));
    let one_refused = "measure-pair: 800 samples are neither a hit nor an acknowledged fill and \
                       count for no measure: 799 planned misses, 1 refused, 0 failed";
    assert_eq!(uncounted(&admitted(&refused)), one_refused);
    assert_eq!(
        noted(&ended),
        [one_refused.to_owned(), others(ROWS[4], 1, 799)]
    );
    assert_eq!(held(&stated, &["expected", ROWS[4]]), counts(799, 1));
}

/// A steady GET of a key outside the population is a request of the fills' row whatever its
/// outcome, and it ended otherwise where it ended as anything but a miss. The driver's fixture
/// with one such GET ended as a hit, or refused, and no fill behind it gives the note of the
/// fills' row, one of its 799 requests, and its other six lines; the hit rows expect the 2,401
/// GETs of the population as before, and the hit on a key the run should not hold is no
/// request of theirs.
#[test]
fn a_get_outside_the_population_that_is_no_miss_ended_otherwise_for_the_fills_row() {
    let driver = driver();
    let steady = rows(&driver, "steady");
    let miss = steady.clone().find(|at| driver[*at].contains("\"miss\""));
    let miss = miss.expect("a miss");
    let misses = steady.filter(|at| driver[*at].contains("\"miss\""));
    let misses = misses.count();
    let body = number(&driver[miss], 5);
    let class = workload()
        .object_bytes()
        .iter()
        .position(|size| *size == body);
    let compared = body + workload().metadata_bytes()[class.expect("a class")];
    let ended_as = |outcome: &str, compared: Option<u64>| {
        let mut lines = driver.clone();
        lines[miss] = with(&driver[miss], 6, outcome);
        lines.remove(miss + 1);
        let last = lines.len() - 1;
        let closing = counted(&lines[last], "fills", |fills| fills - 1);
        lines[last] = counted(&closing, "read_back", |read| read - 1);
        if let Some(compared) = compared {
            lines[miss] = with(&lines[miss], 7, compared);
            let closing = counted(&lines[last], "hits", |hits| hits + 1);
            lines[last] = counted(&closing, "compared_bytes", |bytes| bytes + compared);
        }
        admitted(&lines)
    };
    let printed: Vec<&str> = ROWS.iter().copied().filter(|row| *row != ROWS[4]).collect();
    let desk = Desk::new();
    for (lines, count, refused) in [
        (ended_as("\"hit\"", Some(compared)), misses - 1, 0),
        (ended_as("\"refused\"", None), misses, 1),
    ] {
        let (ended, record) = recorded(&desk, &lines, &format!("record-{count}.json"));
        assert_eq!(targets(&ended.out), kind_rows(&printed));
        let notes = [
            format!(
                "measure-pair: {count} samples are neither a hit nor an acknowledged fill and \
                 count for no measure: {} planned misses, {refused} refused, 0 failed",
                misses - 1
            ),
            others(ROWS[4], 1, 799),
        ];
        assert_eq!(noted(&ended), notes);
        let hits = r#"{"requests": 2401, "others": 0}"#;
        assert_eq!(held(&record, &["expected", ROWS[0]]), hits);
        // The record's table by object size holds the samples of the lines: the hits of the
        // GETs of a key of the population, and not the hit on the key outside it.
        let population = workload().population_objects();
        let kept = lines[rows(&lines, "steady")].iter();
        let kept: Vec<String> = kept
            .filter(|line| number(line, 4) < population)
            .cloned()
            .collect();
        let sized = format!(",{body},\"hit\"");
        let stated = held(&record, &["sizes", &body.to_string(), "hits"]);
        assert_eq!(stated, table(&latencies(&kept, 2, &sized)));
        // For the stray GET's size, the record's fills are the acknowledged fills on keys
        // outside the population.
        let outside = lines[rows(&lines, "steady")].iter();
        let outside: Vec<String> = outside
            .filter(|line| number(line, 4) >= population)
            .cloned()
            .collect();
        let sized = format!(",{body},\"acked\"");
        let stated = held(&record, &["sizes", &body.to_string(), "fills"]);
        assert_eq!(stated, table(&latencies(&outside, 2, &sized)));
    }
}

/// The count and the nearest-rank quantiles, as the record writes them, of the ascending
/// latencies `sorted`.
fn table(sorted: &[u64]) -> String {
    let n = sorted.len() as u64;
    let ranked =
        |a: u64, b: u64| sorted[(n * a / b + u64::from(!(n * a).is_multiple_of(b))) as usize - 1];
    let (p50, p90, p99, p999) = (
        ranked(1, 2),
        ranked(9, 10),
        ranked(99, 100),
        ranked(999, 1000),
    );
    format!(
        r#"{{"count": {n}, "p50_us": {p50}, "p90_us": {p90}, "p99_us": {p99}, "p999_us": {p999}}}"#
    )
}

/// `--record` creates one JSON object with the run's counts, its table by object size, its lag,
/// its closed-loop rates, its counts in flight, each closed-loop phase's mean in flight and the
/// header's word on the driver's build, its members in the order the record's module states,
/// changes no line and no note, and refuses an
/// entry that stands at its path. The hit gate's record states its slots and its byte comparison,
/// counts each row under its header's source, and counts a GET in flight from its admission,
/// where the fixture's GETs that wait for a slot make the count from first attempts larger. A
/// refused input creates no record.
#[test]
fn the_record_holds_the_table_and_the_counts_and_changes_no_line() {
    let desk = Desk::new();
    let driver = driver();
    let steady = &driver[rows(&driver, "steady")];
    let path = desk.path("record.json");
    let words = ["--record", path.to_str().expect("UTF-8")];
    assert_eq!(desk.lines(&driver, &words), desk.lines(&driver, &[]));
    let text = fs::read_to_string(&path).expect("the record stands");
    let record = json::parse(&text).expect("the record is JSON");
    assert_eq!(
        format!("{}\n", json::line(&record)),
        text,
        "one object on one line"
    );
    let count = |mark: &str| driver.iter().filter(|line| line.contains(mark)).count();
    let (hits, misses, acked) = (count("\"hit\""), count("\"miss\""), count("\"acked\""));
    let digest = workload().sha256().to_owned();
    for (path, expected) in [
        (&["form"][..], "2".to_owned()),
        (&["workload_sha256"], format!("\"{digest}\"")),
        (&["seed"], "1".to_owned()),
        (&["zero_unix_us"], "1700000000000000".to_owned()),
        (
            &["outcomes"],
            format!(
                r#"{{"hit": {hits}, "miss": {misses}, "acked": {acked}, "refused": 0, "error": 0}}"#
            ),
        ),
        (
            &["owners"],
            format!(r#"{{"0": {}}}"#, hits + misses + acked),
        ),
        (
            &["sizes", "241011", "hits"],
            table(&latencies(steady, 2, ",241011,\"hit\"")),
        ),
        (
            &["sizes", "8192", "fills"],
            table(&latencies(steady, 2, ",8192,\"acked\"")),
        ),
        (&["lag_us"], "2".to_owned()),
        (
            &["rates"],
            r#"{"load": 95522, "saturation": 392}"#.to_owned(),
        ),
        (&["in_flight", "load"], "4".to_owned()),
        (&["in_flight", "saturation"], "4".to_owned()),
        (
            &["in_flight_mean"],
            r#"{"load": 4.0, "saturation": 3.88}"#.to_owned(),
        ),
        (
            &["held_share"],
            r#"{"load": 0.0, "saturation": 0.0}"#.to_owned(),
        ),
        (&["debug_assertions"], "false".to_owned()),
    ] {
        assert_eq!(held(&record, path), expected, "{path:?}");
    }
    // The members stand in the order the record's module states: behind `in_flight` a driver's
    // file's stand, the most in flight, the mean, the share that other outcomes held, the
    // header's word on the build, the port's counts at each phase's bounds, the polling
    // thread's CPU time, turns and longest turn of each phase, the two readings of
    // the volume's page around the saturation span, the sustained rate
    // with each phase's cap and figure, and the sentence on the owner's port.
    let Value::Object(members) = &record else {
        panic!("{record:?} is no object");
    };
    let keys: Vec<String> = members.iter().map(|(key, _)| key.to_string()).collect();
    let ordered = [
        "form",
        "workload_sha256",
        "samples_sha256",
        "run",
        "members",
        "seed",
        "zero_unix_us",
        "outcomes",
        "owners",
        "sizes",
        "expected",
        "lag_us",
        "rates",
        "in_flight",
        "in_flight_most",
        "in_flight_mean",
        "held_share",
        "debug_assertions",
        "counters",
        "poll",
        "volume_page",
        "sustained_bits_per_second",
        "throughput",
        "owner_port",
    ];
    assert_eq!(keys, ordered, "the record's members in their order");

    let again = desk.lines(&driver, &words);
    assert_eq!((again.code, again.out.as_str()), (1, ""));
    assert!(
        again.err[0].contains("the record is not written"),
        "{:?}",
        again.err
    );
    assert_eq!(fs::read_to_string(&path).expect("the record stands"), text);

    let mut gate = gate();
    gate[0] = gate[0].replace("\"source\":0", "\"source\":1");
    for line in &mut gate[1..] {
        *line = with(line, 6, 1);
    }
    let path = desk.path("gate.json");
    let words = ["--record", path.to_str().expect("UTF-8")];
    let ended = desk.lines(&gate, &words);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(ended, desk.lines(&gate, &[]));
    let text = fs::read_to_string(&path).expect("the record stands");
    let record = json::parse(&text).expect("the record is JSON");
    let most = flying(&gate[1..], 2, 3);
    assert!(most < flying(&gate[1..], 1, 3), "a GET waits for a slot");
    let empty = r#"{"count": 0, "p50_us": null, "p90_us": null, "p99_us": null, "p999_us": null}"#;
    for (path, expected) in [
        (&["form"][..], r#""hit-gate""#.to_owned()),
        (&["seed"], "1".to_owned()),
        (&["zero_unix_us"], "1700000000000000".to_owned()),
        (
            &["outcomes"],
            r#"{"hit": 3197, "miss": 1, "acked": 0, "refused": 1, "error": 1}"#.to_owned(),
        ),
        (&["owners"], r#"{"1": 3200}"#.to_owned()),
        (
            &["sizes", "241011", "hits"],
            table(&latencies(&gate[1..], 3, ",2,\"hit\",")),
        ),
        (&["sizes", "8192", "fills"], empty.to_owned()),
        (&["lag_us"], "2".to_owned()),
        (&["rates"], "{}".to_owned()),
        (&["in_flight"], format!(r#"{{"steady": {most}}}"#)),
        (&["slots"], "2".to_owned()),
    ] {
        assert_eq!(held(&record, path), expected, "{path:?}");
    }
    assert!(held(&record, &["comparison"]).contains("its own comparison of every returned byte"));

    gate[5] = with(&gate[5], 6, 0);
    let ended = desk.lines(&gate, &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    desk.unrecorded(&super::super::fixtures::text(&gate), &ended);
}

/// The record counts each outcome under its own name. The hit gate's fixture holds one miss,
/// one refusal and one error; with its miss ended as an error the record reads no miss, one
/// refusal and two errors, and the four lines stand as three GETs in 3,200 are no hits. A
/// driver's file with one steady fill refused and two steady hits ended in an error reads one
/// refusal and two errors beside its other counts.
#[test]
fn the_record_counts_each_outcome_under_its_own_name() {
    let desk = Desk::new();
    let mut gate = gate();
    let miss = gate.iter().position(|line| line.contains("\"miss\""));
    let miss = miss.expect("the fixture holds a miss");
    gate[miss] = gate[miss].replace("\"miss\"", "\"error\"");
    let (ended, record) = recorded(&desk, &gate, "record.json");
    assert_eq!(targets(&ended.out), kind_rows(&ROWS[..4]));
    let outcomes = r#"{"hit": 3197, "miss": 0, "acked": 0, "refused": 1, "error": 2}"#;
    assert_eq!(held(&record, &["outcomes"]), outcomes);

    // A driver's file with one steady fill refused and two steady hits ended in an error.
    let driver = driver();
    let steady = rows(&driver, "steady");
    let count = |mark: &str| driver.iter().filter(|line| line.contains(mark)).count();
    let (hits, misses, acked) = (count("\"hit\""), count("\"miss\""), count("\"acked\""));
    let failed = steady.clone().filter(|at| driver[*at].contains("\"hit\""));
    let failed: Vec<usize> = failed.take(2).collect();
    let mut lines = failed
        .iter()
        .fold(driver.clone(), |lines, at| errored(&lines, *at));
    let fill = steady.clone().find(|at| driver[*at].contains("\"fill\""));
    let fill = fill.expect("a steady fill");
    lines[fill] = lines[fill].replace("\"acked\"", "\"refused\"");
    let last = lines.len() - 1;
    let closing = counted(&lines[last], "fills", |fills| fills - 1);
    lines[last] = counted(&closing, "read_back", |read| read - 1);
    let (_, record) = recorded(&desk, &admitted(&lines), "driver.json");
    let outcomes = format!(
        r#"{{"hit": {}, "miss": {misses}, "acked": {}, "refused": 1, "error": 2}}"#,
        hits - 2,
        acked - 1
    );
    assert_eq!(held(&record, &["outcomes"]), outcomes);
}

/// A latency row at exactly one in a thousand gives its line. At 125 requests a second the hit
/// gate's file holds 1,000 GETs, one of them no hit: the three hit quantiles give their lines.
/// With a second GET ended otherwise each of the three gives its note of 2 in 1,000.
#[test]
fn a_latency_row_at_exactly_one_in_a_thousand_gives_its_line() {
    let slow = WORKLOAD.replace(
        "\"requests_per_second\": 400",
        "\"requests_per_second\": 125",
    );
    let desk = Desk::new();
    desk.put("workload.json", &slow);
    let slow = Workload::read(slow.as_bytes()).expect("the slower workload reads");
    let lines = gate_of(&slow, SEED);
    let ended_otherwise = lines[1..].iter().filter(|line| !line.contains("\"hit\""));
    assert_eq!((lines.len() - 1, ended_otherwise.count()), (1_000, 1));
    let ended = desk.lines(&lines, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    let hit_rows = kind_rows(&ROWS[..3]);
    assert!(targets(&ended.out).starts_with(&hit_rows), "{}", ended.out);
    let small = |at: &usize| lines[*at].contains("\"hit\"") && member(&lines[*at], 4) != "2";
    let small = (1..lines.len())
        .find(small)
        .expect("a hit of a small record");
    let mut two = lines.clone();
    two[small] = two[small].replace("\"hit\"", "\"error\"");
    let ended = desk.lines(&two, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    for (row, target) in ROWS[..3].iter().zip(&hit_rows) {
        assert!(
            ended.err.contains(&others(row, 2, 1_000)),
            "{:?}",
            ended.err
        );
        assert!(!targets(&ended.out).contains(target), "{}", ended.out);
    }
}

/// The record counts in flight for each phase a driver's file opens: a saturation phase that
/// opens and closes with no row reads 0 there, beside 0 rows a second, and the load phase
/// keeps its count. The command prints the six other rows and reports zero saturation
/// requests at each of the four positive-weight record sizes as the reason for omitting
/// `hit-throughput`.
#[test]
fn the_record_counts_in_flight_for_each_phase_a_driver_s_file_opens() {
    let desk = Desk::new();
    let mut driver = driver();
    let saturation = rows(&driver, "saturation");
    let hits = saturation.len() as u64;
    let compared: u64 = driver[saturation.clone()]
        .iter()
        .map(|line| number(line, 7))
        .sum();
    driver.drain(saturation);
    let last = driver.len() - 1;
    let closing = counted(&driver[last], "hits", |all| all - hits);
    driver[last] = counted(&closing, "compared_bytes", |all| all - compared);
    let (ended, record) = recorded(&desk, &driver, "record.json");
    let printed: Vec<&str> = ROWS.iter().copied().filter(|row| *row != ROWS[5]).collect();
    assert_eq!(targets(&ended.out), kind_rows(&printed));
    let misses = driver.iter().filter(|line| line.contains("\"miss\""));
    let misses = misses.count();
    let notes = [
        format!(
            "measure-pair: {misses} samples are neither a hit nor an acknowledged fill and count \
             for no measure: {misses} planned misses, 0 refused, 0 failed"
        ),
        "measure-pair: hit-throughput: of the requests the phase saturation started, by record \
         size, 8076: 0 of 0, 8192: 0 of 0, 15743: 0 of 0, 241011: 0 of 0 ended with another \
         outcome, above one in a thousand of a record size or with none started of a record \
         size of positive weight"
            .to_owned(),
    ];
    assert_eq!(noted(&ended), notes);
    for (path, expected) in [
        (&["rates"][..], r#"{"load": 95522, "saturation": 0}"#),
        (&["in_flight", "load"], "4"),
        (&["in_flight", "saturation"], "0"),
    ] {
        assert_eq!(held(&record, path), expected, "{path:?}");
    }
}

/// The record counts rows by the owner that answered, takes its lag from every steady GET and
/// counts the steady phase in flight: with one steady GET answered by owner 1, one saturation
/// GET by none and one steady miss first tried and started 50 microseconds behind its intended
/// send, a driver's record holds the three owners, `null` first, a lag of 50, and the steady
/// rows' own count in flight from start to end.
#[test]
fn the_record_counts_rows_by_owner_and_takes_its_lag_from_every_steady_get() {
    let desk = Desk::new();
    let mut driver = driver();
    let steady = rows(&driver, "steady");
    let saturation = rows(&driver, "saturation").start;
    driver[steady.start] = with(&driver[steady.start], 9, 1);
    driver[saturation] = with(&driver[saturation], 9, "null");
    let missed = steady.clone().find(|at| driver[*at].contains("\"miss\""));
    let missed = missed.expect("a steady miss");
    let late = number(&driver[missed], 0) + 50;
    driver[missed] = with(&with(&driver[missed], 8, late), 1, late);
    let rows_held = driver.iter().filter(|line| line.starts_with('[')).count();
    let (_, record) = recorded(&desk, &driver, "record.json");
    for (path, expected) in [
        (
            &["owners"][..],
            format!(r#"{{"null": 1, "0": {}, "1": 1}}"#, rows_held - 2),
        ),
        (&["lag_us"], "50".to_owned()),
        (
            &["in_flight", "steady"],
            flying(&driver[steady.clone()], 1, 2).to_string(),
        ),
    ] {
        assert_eq!(held(&record, path), expected, "{path:?}");
    }
}

/// The driver's fixture with each steady request cut to 100 microseconds. A GET keeps its
/// first attempt and its start and ends 100 microseconds behind its start; a fill is first
/// tried and started 50 microseconds behind its miss's end and ends 100 microseconds later.
/// No steady request then starts at or ahead of the end of the one before it.
fn brief(driver: &[String]) -> Vec<String> {
    let mut lines = driver.to_vec();
    for at in rows(driver, "steady") {
        let fill = driver[at].contains("\"fill\"");
        let start = match fill {
            true => number(&driver[at - 1], 1) + 150,
            false => number(&driver[at], 1),
        };
        let row = with(&with(&driver[at], 1, start), 2, start + 100);
        lines[at] = if fill { with(&row, 8, start) } else { row };
    }
    lines
}

/// The record of a driver's file states, for its steady phase, the driver's own count of
/// requests in flight, the greatest `in_flight` among the phase's rows, and beside it the most
/// that the phase's stamps admit. The two closed loops keep the least count that their stamps
/// and the order of their rows force.
///
/// A driver's file whose steady requests each last 100 microseconds, none started at or ahead
/// of the end of the one before it, reads 1 and 1. In a second file the hit on steady row 200
/// ends at the stamp at which the hit on row 201, admitted behind it, starts: the stamps leave
/// open whether the earlier request had ended as the later was admitted, they force one
/// request in flight and admit two. Where row 201 states one request in flight directly
/// behind its admission the record reads 1, and where it states two, the earlier among them,
/// the record reads 2: the driver's count decides what the stamps leave open, and the most
/// the stamps admit reads 2 beside either. Two hits started at one stamp, the later ended at
/// that stamp as an error, read 2 where the rows' `order` admits the request that spans time
/// first, and 1 where it admits the request of no length first, which ended ahead of the
/// other's admission. The closed loops read their two counts as well, and the load phase's
/// five requests that meet at one stamp read 4 and 5.
///
/// A file whose rows state counts that its stamps do not admit is refused, with no line and
/// no record: where row 201 states three requests in flight, one more than its stamps admit;
/// where the later admitted of two rows that start at one stamp, the earlier of which spans
/// time, states one, one fewer than its stamps force; where row 201 holds the `order` of row
/// 200; and where the two rows hold
/// each other's `order`, so the row that started later holds the smaller.
///
/// The control is the cell, which admits its GETs in the order of its lines. A hit gate's
/// file with one GET in flight at a time reads 1; with its GETs 200 and 201 first tried and
/// admitted at one stamp, the earlier ended 300 microseconds later and the later ended at
/// that stamp as an error, it reads 2 under its header's two slots, and under a header of one
/// slot it is refused for its two requests in flight. Its record holds no `in_flight_most`.
#[test]
fn a_driver_s_record_states_the_steady_count_in_flight_that_its_rows_state() {
    let desk = Desk::new();
    let base = admitted(&brief(&driver()));
    let steady = rows(&base, "steady");
    let bounds = |lines: &[String], name: &str| {
        let (_, record) = recorded(&desk, lines, name);
        let bound = |member: &str| held(&record, &[member, "steady"]);
        (bound("in_flight"), bound("in_flight_most"))
    };
    let read = |stated: &str, most: &str| (stated.to_owned(), most.to_owned());
    assert_eq!(bounds(&base, "brief.json"), read("1", "1"));
    let (_, record) = recorded(&desk, &base, "phases.json");
    let least = r#"{"load": 4, "steady": 1, "saturation": 4}"#;
    let most = r#"{"load": 5, "steady": 1, "saturation": 4}"#;
    assert_eq!(held(&record, &["in_flight"]), least);
    assert_eq!(held(&record, &["in_flight_most"]), most);

    let first = steady.start + 200;
    let hits = base[first..first + 2]
        .iter()
        .all(|line| line.contains("\"hit\""));
    assert!(hits, "steady rows 200 and 201 are hits");
    // Row 200 ends where row 201 starts, and row 201 is the later admission of the two.
    let met = met_at(&base, first);
    let orders = [first, first + 1].map(|at| number(&met[at], 10));
    assert!(orders[0] < orders[1], "row 201 is admitted behind row 200");
    assert_eq!(
        number(&met[first + 1], 11),
        1,
        "the stamps force one request"
    );
    assert_eq!(bounds(&met, "met.json"), read("1", "2"));
    let mut held_on = met.clone();
    held_on[first + 1] = with(&met[first + 1], 11, 2);
    assert_eq!(bounds(&held_on, "held.json"), read("2", "2"));

    // Two starts at one stamp, in either order of admission.
    let stamp = number(&base[first + 1], 8);
    let mut tied = base.clone();
    let earlier = with(&with(&base[first], 8, stamp), 1, stamp);
    tied[first] = with(&earlier, 2, stamp + 100);
    tied[first + 1] = with(&with(&base[first + 1], 1, stamp), 2, stamp);
    let tied = admitted(&errored(&tied, first + 1));
    assert_eq!(
        number(&tied[first + 1], 11),
        2,
        "the later admission flies beside the first"
    );
    assert_eq!(bounds(&tied, "tied.json"), read("2", "2"));
    let mut turned = tied.clone();
    let orders = [first, first + 1].map(|at| number(&tied[at], 10));
    turned[first] = with(&tied[first], 10, orders[1]);
    turned[first + 1] = with(&with(&tied[first + 1], 10, orders[0]), 11, 1);
    assert_eq!(bounds(&turned, "turned.json"), read("1", "2"));

    // The counts and the orders that the stamps do not admit.
    let line = |at: usize| at + 1;
    let mut above = met.clone();
    above[first + 1] = with(&met[first + 1], 11, 3);
    let mut under = tied.clone();
    under[first + 1] = with(&tied[first + 1], 11, 1);
    let mut shared = met.clone();
    shared[first + 1] = with(&met[first + 1], 10, number(&met[first], 10));
    let orders = [first, first + 1].map(|at| number(&met[at], 10));
    let mut swapped = met.clone();
    swapped[first] = with(&met[first], 10, orders[1]);
    swapped[first + 1] = with(&met[first + 1], 10, orders[0]);
    let starts = [first, first + 1].map(|at| number(&met[at], 1));
    // In the closed loops: the saturation's first row holds the order of the load's first, the
    // first two rows of the saturation, and of the load, hold each other's, and a row of the
    // load, and of the saturation, states one request more than the workload's concurrency.
    let (loaded, saturated) = (rows(&base, "load").start, rows(&base, "saturation").start);
    let mut across = base.clone();
    across[saturated] = with(&base[saturated], 10, number(&base[loaded], 10));
    let out_of_turn = |first: usize| {
        let mut lines = base.clone();
        lines[first] = with(&base[first], 10, number(&base[first + 1], 10));
        lines[first + 1] = with(&base[first + 1], 10, number(&base[first], 10));
        lines
    };
    let crowded = |at: usize| {
        let mut lines = base.clone();
        lines[at] = with(&base[at], 11, 5);
        lines
    };
    let smaller = |first: usize| {
        let line = line(first + 1);
        format!("line {line}: holds a smaller order than the row before it")
    };
    let above_width = |phase: &str| {
        let above = "above the workload file's concurrency of 4";
        format!("the {phase} phase holds 5 requests in flight, {above}")
    };
    for (lines, refusal) in [
        (
            across,
            format!(
                "line {}: holds the order {}, which line {} holds",
                line(saturated),
                number(&base[loaded], 10),
                line(loaded)
            ),
        ),
        (out_of_turn(saturated), smaller(saturated)),
        (out_of_turn(loaded), smaller(loaded)),
        (crowded(loaded + 4), above_width("load")),
        (crowded(saturated + 4), above_width("saturation")),
        (above, off_its_bounds(first + 1, 3, [1, 2])),
        (under, off_its_bounds(first + 1, 1, [2, 2])),
        (
            shared,
            format!(
                "line {}: holds the order {}, which line {} holds",
                line(first + 1),
                orders[0],
                line(first)
            ),
        ),
        (
            swapped,
            format!(
                "line {}: holds the order {} and started at {}, behind the row of the order {} \
                 that started at {}",
                line(first + 1),
                orders[0],
                starts[1],
                orders[1],
                starts[0]
            ),
        ),
    ] {
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{refusal}");
        assert!(
            ended.err[0].ends_with(&refusal),
            "{refusal}: {:?}",
            ended.err
        );
        desk.unrecorded(&text(&lines), &ended);
    }

    // A closed loop's count in the record is the count its stamps force, whatever its rows
    // state inside what the stamps admit. Under a concurrency of 6 the load's fifth fill starts
    // where its first ends: the stamps force four requests and admit five. Where that row
    // states five, the record reads 4 and 5 as it does for the fixture; where it states six,
    // one more than the stamps admit, the file is refused.
    let wide = WORKLOAD.replace("\"concurrency\": 4", "\"concurrency\": 6");
    let desk = Desk::new();
    desk.put("workload.json", &wide);
    let wide = driver_for(&Workload::read(wide.as_bytes()).expect("it reads"), SEED);
    let fifth = rows(&wide, "load").start + 4;
    let stating = |at: usize, count: u64| {
        let mut lines = wide.clone();
        lines[at] = with(&wide[at], 11, count);
        lines
    };
    let (_, record) = recorded(&desk, &stating(fifth, 5), "five.json");
    assert_eq!(held(&record, &["in_flight", "load"]), "4");
    assert_eq!(held(&record, &["in_flight_most", "load"]), "5");
    let ended = desk.lines(&stating(fifth, 6), &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    let refusal = off_its_bounds(fifth, 6, [4, 5]);
    assert!(ended.err[0].ends_with(&refusal), "{:?}", ended.err);
    // The saturation is held to its stamps as the load is. Its GETs start 2,500 microseconds
    // apart and last 9,900, so its stamps force four requests and admit four: a row of it that
    // states five, under the concurrency of 6, is refused at its line.
    let crowded = rows(&wide, "saturation").start + 4;
    let ended = desk.lines(&stating(crowded, 5), &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    let refusal = off_its_bounds(crowded, 5, [4, 4]);
    assert!(ended.err[0].ends_with(&refusal), "{:?}", ended.err);

    let slow = WORKLOAD.replace(
        "\"requests_per_second\": 400",
        "\"requests_per_second\": 125",
    );
    let desk = Desk::new();
    desk.put("workload.json", &slow);
    let slow = Workload::read(slow.as_bytes()).expect("the slower workload reads");
    let gate = gate_of(&slow, SEED);
    let slots = |lines: &[String], name: &str| {
        let (_, record) = recorded(&desk, lines, name);
        let upper =
            matches!(&record, Value::Object(object) if object.get("in_flight_most").is_some());
        assert!(!upper, "the hit gate's record holds one count in flight");
        held(&record, &["in_flight", "steady"])
    };
    assert_eq!(slots(&gate, "gate.json"), "1");
    let first = 1 + 200;
    let hits = gate[first..first + 2]
        .iter()
        .all(|line| line.contains("\"hit\""));
    assert!(hits, "the GETs 200 and 201 are hits");
    let stamp = number(&gate[first + 1], 1);
    let mut tied = gate.clone();
    let earlier = with(&with(&gate[first], 1, stamp), 2, stamp);
    tied[first] = with(&earlier, 3, stamp + 300);
    let later = with(&with(&gate[first + 1], 2, stamp), 3, stamp);
    tied[first + 1] = later.replace("\"hit\"", "\"error\"");
    assert_eq!(slots(&tied, "tied.json"), "2");
    tied[0] = tied[0].replace("\"slots\":2", "\"slots\":1");
    let ended = desk.lines(&tied, &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    let reason = "the file holds 2 requests in flight, above the 1 slots its header states";
    assert!(ended.err[0].ends_with(reason), "{:?}", ended.err);
}

/// `base`, a file of [`brief`], with the steady row at the place `first` ended at the stamp at
/// which the row behind it starts, numbered again: the stamps leave open whether the earlier
/// request had ended as the later was admitted.
fn met_at(base: &[String], first: usize) -> Vec<String> {
    let mut met = base.to_vec();
    met[first] = with(&base[first], 2, number(&base[first + 1], 1));
    admitted(&met)
}

/// The refusal of the row at the place `at` of a file's lines that states `stated` requests
/// in flight where its stamps force `least` and admit `most`.
fn off_its_bounds(at: usize, stated: u64, [least, most]: [u64; 2]) -> String {
    let line = at + 1;
    format!(
        "line {line}: states {stated} requests in flight, and its stamps force {least} and \
         admit {most}"
    )
}

/// Fails unless the command refuses `lines` with a reason that ends in `refusal`, with no line
/// and, with `--record`, no record.
fn refused(desk: &Desk, lines: &[String], refusal: &str) {
    let ended = desk.lines(lines, &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{refusal}");
    assert!(
        ended.err[0].ends_with(refusal),
        "{refusal}: {:?}",
        ended.err
    );
    desk.unrecorded(&text(lines), &ended);
}

/// A row's `in_flight` is held to its own start. In the file of [`met_at`] the hit on steady
/// row 200 ends at the stamp at which row 201 starts, so row 201 alone may state two requests
/// in flight. Where row 201 states one and the phase's first row, which starts with no
/// request of its phase outstanding, states two, the phase's greatest count stands inside
/// what the phase's stamps force and admit, one and two, and the file is refused at the first
/// row: a row states no other row's overlap.
#[test]
fn a_row_that_states_another_row_s_overlap_is_refused_at_its_line() {
    let desk = Desk::new();
    let base = admitted(&brief(&driver()));
    let steady = rows(&base, "steady").start;
    let mut claimed = met_at(&base, steady + 200);
    assert_eq!(number(&claimed[steady + 201], 11), 1, "row 201 states one");
    claimed[steady] = with(&claimed[steady], 11, 2);
    refused(&desk, &claimed, &off_its_bounds(steady, 2, [1, 1]));
}

/// A saturation row of the fixture starts behind the starts of the three rows ahead of it and
/// ahead of their ends, so its stamps force four requests in flight and admit four. Where one
/// such row states three, the phase's greatest count is still the four its other rows state,
/// and the file is refused at that row.
#[test]
fn a_row_that_states_less_than_its_stamps_force_is_refused() {
    let desk = Desk::new();
    let base = driver();
    let at = rows(&base, "saturation").start + 10;
    assert_eq!(number(&base[at], 11), 4, "the row holds four in flight");
    let mut under = base.clone();
    under[at] = with(&base[at], 11, 3);
    refused(&desk, &under, &off_its_bounds(at, 3, [4, 4]));
}

/// The rows' counts are held in the saturation as in the two phases ahead of it. Under a
/// concurrency of 6 a saturation row of the fixture's stamps, which force four requests in
/// flight and admit four, states five: no count of the phase stands above the concurrency,
/// and the file is refused at that row, with no line and no record.
#[test]
fn a_saturation_row_that_states_one_more_than_its_stamps_admit_is_refused() {
    let wide = WORKLOAD.replace("\"concurrency\": 4", "\"concurrency\": 6");
    let desk = Desk::new();
    desk.put("workload.json", &wide);
    let wide = driver_for(&Workload::read(wide.as_bytes()).expect("it reads"), SEED);
    let at = rows(&wide, "saturation").start + 10;
    let mut above = wide.clone();
    above[at] = with(&wide[at], 11, 5);
    refused(&desk, &above, &off_its_bounds(at, 5, [4, 4]));
}

/// The command's body hands the print of its lines the closer it was given and turns that
/// closer's failure into its exit status: with a file that takes the lines and a closer that
/// fails, a run that ended at exit 0 ends at exit 3 with the line that the lines are not
/// written whole, though the file holds them, and with the crate's own close it keeps exit 0.
/// A body that wrote the lines and read no close keeps exit 0 for both. Behind either print
/// standard error holds the observation, which a body that returned at the failed close would
/// not write.
#[test]
fn the_entry_gives_exit_3_where_the_close_of_its_output_fails() {
    let desk = Desk::new();
    let ended = Ended {
        code: 0,
        out: "MEASURE {}\n".to_owned(),
        err: Vec::new(),
    };
    let path = desk.path("lines");
    let observed = ["measure-pair: observed: a reading".to_owned()];
    let said = |err: Vec<u8>| String::from_utf8(err).expect("the stream is UTF-8");
    let refused = |_: File| Err(io::Error::other("refused at the close"));
    let mut err = Vec::new();
    let out = || File::create(&path);
    let unclosed = written(&ended, &observed, &mut err, out, File::sync_data, refused);
    let note = "measure-pair: the lines are not written whole: refused at the close";
    assert_eq!(
        (unclosed, said(err)),
        (3, format!("{note}\n{}\n", observed[0]))
    );
    assert_eq!(
        fs::read_to_string(&path).expect("the file reads"),
        ended.out
    );
    let close = crate::fixtures::close;
    let mut err = Vec::new();
    let closed = written(&ended, &observed, &mut err, out, File::sync_data, close);
    assert_eq!((closed, said(err)), (0, format!("{}\n", observed[0])));
}

/// The place of the first steady miss of `lines`, whose fill stands on the row behind it.
fn first_miss(lines: &[String]) -> usize {
    let miss = rows(lines, "steady").find(|at| lines[*at].contains("\"miss\""));
    miss.expect("a steady miss")
}

/// The steady loop queues a fill behind the turn that read its miss, so the client admits the
/// miss ahead of its fill and the miss holds the smaller `order`, whatever the stamps read. A
/// miss that ends at its start, with its fill first tried, started and ended at that stamp,
/// is taken. With each other's `order` the two rows hold no `order` twice, start in the order
/// of their admission and state counts in flight that their stamps admit, and the file is
/// refused at the fill, which answers no miss admitted ahead of it.
#[test]
fn a_fill_that_holds_a_smaller_order_than_its_miss_is_refused_at_equal_stamps() {
    let desk = Desk::new();
    let base = admitted(&brief(&driver()));
    let miss = first_miss(&base);
    let stamp = number(&base[miss], 1);
    let mut lines = base.clone();
    lines[miss] = with(&base[miss], 2, stamp);
    let at_once = [8, 1, 2].into_iter();
    lines[miss + 1] = at_once.fold(base[miss + 1].clone(), |row, place| {
        with(&row, place, stamp)
    });
    let lines = admitted(&lines);
    let taken = desk.lines(&lines, &[]);
    assert_eq!(taken.code, 0, "the miss admitted first: {:?}", taken.err);
    let orders = [miss, miss + 1].map(|at| number(&lines[at], 10));
    assert!(orders[0] < orders[1], "the fixture admits the miss first");
    let mut reversed = lines.clone();
    reversed[miss] = with(&lines[miss], 10, orders[1]);
    reversed[miss + 1] = with(&lines[miss + 1], 10, orders[0]);
    let unanswered = format!(
        "line {}: is a fill that answers no miss directly ahead of it",
        miss + 2
    );
    refused(&desk, &reversed, &unanswered);
}

/// A fill and the miss it answers never fly together: the turn that reads the miss takes it
/// from the requests in flight ahead of the fill's first offer. Beside the two hits that meet
/// at one stamp, of which the later admitted may state two requests in flight, a fill first
/// tried and started at the stamp at which its miss ends, with no other request of the phase
/// outstanding, states one. Where it states two on the strength of that miss alone, the file
/// is refused at the fill.
#[test]
fn a_fill_counts_no_request_in_flight_for_the_miss_it_answers() {
    let desk = Desk::new();
    let base = admitted(&brief(&driver()));
    let miss = first_miss(&base);
    let read = number(&base[miss], 2);
    let mut lines = base.clone();
    let fill = with(&with(&base[miss + 1], 8, read), 1, read);
    lines[miss + 1] = with(&fill, 2, read + 100);
    let lines = admitted(&lines);
    assert_eq!(number(&lines[miss + 1], 11), 1, "the fill states one");
    let taken = desk.lines(&lines, &[]);
    assert_eq!(taken.code, 0, "the fill that states one: {:?}", taken.err);
    let mut beside = lines.clone();
    beside[miss + 1] = with(&lines[miss + 1], 11, 2);
    refused(&desk, &beside, &off_its_bounds(miss + 1, 2, [1, 1]));
}

/// A closed-loop phase's rate in the record is its rows a second rounded down: 64 load rows
/// over 6,000 microseconds read 10666, where the quotient is 10,666 and two thirds, which
/// rounds to 10,667 both to the nearest and up.
#[test]
fn the_record_rounds_a_closed_loop_rate_down_to_whole_rows_a_second() {
    let desk = Desk::new();
    let mut driver = driver();
    let end = rows(&driver, "load").end;
    assert_eq!(stamp(&driver[end]), 670);
    driver[end] = counted(&driver[end], "end_us", |_| 6000);
    let (_, record) = recorded(&desk, &driver, "record.json");
    let rates = r#"{"load": 10666, "saturation": 392}"#;
    assert_eq!(held(&record, &["rates"]), rates);
}

/// The test requires each closed-loop phase rate to include every request row, regardless of
/// outcome.
#[test]
fn the_record_s_rates_count_a_refused_fill_and_a_get_that_ended_in_an_error() {
    let desk = Desk::new();
    let driver = driver();
    let (load, saturation) = (rows(&driver, "load"), rows(&driver, "saturation"));
    assert_eq!((load.len(), saturation.len()), (64, 392));
    let span = |phase: &std::ops::Range<usize>| {
        stamp(&driver[phase.end]) - stamp(&driver[phase.start - 1])
    };
    assert_eq!((span(&load), span(&saturation)), (670, 1_000_000));
    let mut lines = errored(&driver, saturation.start + 5);
    let fill = load.start + 3;
    lines[fill] = lines[fill].replace("\"acked\"", "\"refused\"");
    let last = lines.len() - 1;
    lines[last] = counted(&lines[last], "fills", |fills| fills - 1);
    let (_, record) = recorded(&desk, &lines, "record.json");
    let others = ["refused", "error"].map(|outcome| held(&record, &["outcomes", outcome]));
    assert_eq!(others, ["1", "1"]);
    // Phase rates use whole rows per second, rounded down.
    let (filled, read) = (64 * 1_000_000 / 670, 392 * 1_000_000 / 1_000_000);
    assert_eq!((filled, read), (95_522, 392));
    let rates = format!(r#"{{"load": {filled}, "saturation": {read}}}"#);
    assert_eq!(held(&record, &["rates"]), rates);
}

/// The hit gate's record gives its header's `started_unix_ms` times 1,000 exactly, also where
/// the product passes 2^64 - 1: a start of 18,446,744,073,709,552 milliseconds reads
/// 18,446,744,073,709,552,000 microseconds.
#[test]
fn the_hit_gate_s_record_gives_its_start_in_exact_microseconds() {
    let desk = Desk::new();
    let mut gate = gate();
    let late = "\"started_unix_ms\":18446744073709552";
    gate[0] = gate[0].replace("\"started_unix_ms\":1700000000000", late);
    let path = desk.path("late.json");
    let ended = desk.lines(&gate, &["--record", path.to_str().expect("UTF-8")]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    let text = fs::read_to_string(&path).expect("the record stands");
    let zero = "\"zero_unix_us\": 18446744073709552000, ";
    assert!(text.contains(zero), "{text}");
}

/// The SHA-256 of `bytes` as 64 lowercase hexadecimal digits, from the `sha2` crate: a second
/// implementation of the digest, which the command does not take its digest from.
fn sha256(bytes: impl AsRef<[u8]>) -> String {
    let digest = Sha256::digest(bytes.as_ref());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The words in which the command refuses, behind its path, a samples file whose bytes have
/// the SHA-256 `read` where `--samples-sha256` gives `stated`.
fn other_bytes(read: &str, stated: &str) -> String {
    format!("the SHA-256 of its bytes is {read}, and --samples-sha256 gives {stated}")
}

/// The record names the SHA-256 of the samples file's bytes under `samples_sha256`, for a
/// driver's file and for the hit gate's, and for a second file of each form, whose bytes
/// differ, that file's own digest. The three members stand behind `workload_sha256` and ahead
/// of `seed`: a driver's record names the header's run, the empty text where the header states
/// that, and its members, an empty object where the header states none, and the hit gate's
/// record the digest alone.
#[test]
fn the_record_names_the_sha_256_of_the_samples_file_s_bytes_for_both_forms() {
    let desk = Desk::new();
    let (mut renamed, mut unnamed, mut chained) = (driver(), driver(), gate());
    renamed[0] = renamed[0].replace(r#""run":"fixture""#, r#""run":"another""#);
    unnamed[0] = unnamed[0].replace(r#""run":"fixture""#, r#""run":"""#);
    let previous = format!("\"previous\":\"{}\"", "5".repeat(64));
    chained[0] = chained[0].replace(r#""previous":"none""#, &previous);
    let stated = |run: &str| format!(r#""run": "{run}", "members": {{}}, "#);
    let files = [
        (driver(), "2", stated("fixture")),
        (renamed, "2", stated("another")),
        (unnamed, "2", stated("")),
        (gate(), "\"hit-gate\"", String::new()),
        (chained, "\"hit-gate\"", String::new()),
    ];
    let workload = workload().sha256().to_owned();
    let mut digests = Vec::new();
    for (at, (lines, form, stated)) in files.iter().enumerate() {
        let name = format!("record-{at}.json");
        recorded(&desk, lines, &name);
        let record = fs::read_to_string(desk.path(&name)).expect("the record stands");
        let digest = sha256(text(lines));
        let opening = format!(
            "{{\"form\": {form}, \"workload_sha256\": \"{workload}\", \
             \"samples_sha256\": \"{digest}\", {stated}\"seed\": 1, "
        );
        assert!(
            record.starts_with(&opening),
            "file {at}: {record} opens otherwise than {opening}"
        );
        digests.push(digest);
    }
    digests.sort_unstable();
    digests.dedup();
    assert_eq!(digests.len(), files.len(), "each file has its own digest");
}

/// The hit gate's record names no run and no members, with a `--member` word as without one:
/// its header names no run, and a `--member` word names a member of the lines alone. Either
/// record names the digest of the file's bytes and holds no key twice, and the lines under
/// `--record` are those of the same words without it, each with the members the words name.
#[test]
fn the_hit_gate_s_record_names_no_run_and_no_members() {
    let desk = Desk::new();
    let digest = format!("\"{}\"", sha256(text(&gate())));
    for (name, words) in [
        ("bare.json", &[][..]),
        ("membered.json", &["--member", "warm=1"]),
    ] {
        let path = desk.path(name);
        let record = ["--record", path.to_str().expect("UTF-8")];
        let ended = desk.lines(&gate(), &[words, &record[..]].concat());
        assert_eq!(ended.code, 0, "{:?}", ended.err);
        assert_eq!(ended.out.contains("\"warm\""), !words.is_empty(), "{name}");
        assert_eq!(ended, desk.lines(&gate(), words), "{name}");
        let record = fs::read_to_string(&path).expect("the record stands");
        let Ok(record) = json::parse_unique(&record) else {
            panic!("{record} is no JSON object of keys that each stand once");
        };
        assert_eq!(held(&record, &["samples_sha256"]), digest, "{name}");
        let Value::Object(record) = record else {
            panic!("{name}: the record is no object");
        };
        let stated = ["run", "members"].map(|member| record.get(member).is_some());
        assert_eq!(stated, [false, false], "{name}");
    }
}

/// The digest of the bytes read, given as `--samples-sha256`, changes nothing: for each form's
/// fixture the exit status, the lines and the notes are those without the word, under the word
/// alone and beside `--record`, and the record under the word holds the bytes of the record
/// without it. Beside another word that changes the ending the word changes nothing either: a
/// targets file of two rows, which leaves lines out with a note for each, and for the hit
/// gate's file a `--member` word, whose member every line carries. A file that the command
/// refuses for its content is refused in the same words under its own digest, whichever check
/// refuses it: the choice of the form, the schedule of a driver's file, whose first two load
/// rows exchange their key, size and compared bytes while their stamps stay, and the seeded
/// draw of the hit gate's file, one of whose requests names the next record. A driver's file
/// beside a `--member` word is refused under its own digest as without it.
#[test]
fn the_stated_digest_of_the_bytes_read_changes_no_line_and_no_exit_status() {
    let desk = Desk::new();
    let two = r#"{"kind":"io2-served","targets":[{"id":"io2-served.hit-latency-p99"},{"id":"io2-served.fill-throughput"}]}"#;
    let two = desk.put("two.json", two);
    let targets = ["--targets", two.to_str().expect("UTF-8")];
    let warm = ["--member", "warm=1"];
    for (form, lines, beside) in [
        ("driver", driver(), &[&targets[..]][..]),
        ("gate", gate(), &[&targets[..], &warm[..]]),
    ] {
        let stated = sha256(text(&lines));
        let plain = desk.lines(&lines, &[]);
        assert_eq!(plain.code, 0, "{form}: {:?}", plain.err);
        assert!(plain.out.starts_with("MEASURE "), "{form}: {}", plain.out);
        let alone = desk.lines(&lines, &["--samples-sha256", &stated]);
        assert_eq!(alone, plain, "{form}: under the digest alone");
        let (bare, under) = (desk.path(form), desk.path(&format!("{form}-stated")));
        let record = ["--record", bare.to_str().expect("UTF-8")];
        assert_eq!(desk.lines(&lines, &record), plain, "{form}");
        let record = ["--record", under.to_str().expect("UTF-8")];
        let words = [&["--samples-sha256", &stated][..], &record[..]].concat();
        assert_eq!(desk.lines(&lines, &words), plain, "{form}");
        let read = |path| fs::read_to_string(path).expect("the record stands");
        assert_eq!(read(&under), read(&bare), "{form}");
        for others in beside {
            let without = desk.lines(&lines, others);
            assert_eq!(without.code, 0, "{form}: {:?}", without.err);
            assert_ne!(without, plain, "{form}: {others:?} change the ending");
            let words = [&["--samples-sha256", &stated][..], others].concat();
            let under = desk.lines(&lines, &words);
            assert_eq!(under, without, "{form}: beside {others:?}");
        }
    }
    let (driver, mut drawn) = (driver(), gate());
    let mut unformed = driver.clone();
    unformed[0] = unformed[0].replace("\"form\":2", "\"form\":1");
    let load = rows(&driver, "load").start;
    let mut turned = driver.clone();
    for place in [4, 5, 7] {
        turned[load] = with(&turned[load], place, member(&driver[load + 1], place));
        turned[load + 1] = with(&turned[load + 1], place, member(&driver[load], place));
    }
    drawn[9] = with(&drawn[9], 4, (number(&drawn[9], 4) + 1) % 4);
    let beside = "--member stands beside a driver's file, whose header names its members";
    for (lines, words, content) in [
        (
            unformed,
            &[][..],
            "line 1 is no header of a samples form".to_owned(),
        ),
        (
            turned,
            &[],
            format!("line {}: is not the tape's load row", load + 1),
        ),
        (
            drawn,
            &[],
            "sample 8: names another record than the seeded draw".to_owned(),
        ),
        (driver, &warm, beside.to_owned()),
    ] {
        let refused = desk.lines(&lines, words);
        assert_eq!((refused.code, refused.out.as_str()), (1, ""), "{content}");
        assert!(refused.err[0].ends_with(&content), "{:?}", refused.err);
        let stated = sha256(text(&lines));
        let words = [&["--samples-sha256", &stated][..], words].concat();
        let under = desk.lines(&lines, &words);
        assert_eq!(under, refused, "{content}");
    }
}

/// Under `--samples-sha256` a samples file of other bytes than the digest's is refused at exit
/// 1 by its path, with the digest of its bytes and the digest given, prints no line and creates
/// no record. Two driver's files differ from the fixture in the header's run alone, which no
/// line reads, one in one byte and one in two bytes exchanged: without the word each ends as
/// the fixture does, so the digest alone refuses it. The hit gate's file with one digit of its
/// last line's end changed, which reads without the word, is refused the same way. The digest
/// in the refusal is of the file's bytes as they stand: a driver's file whose first byte is
/// 0xff, no UTF-8, is refused under the fixture's digest with the digest of those bytes, and so
/// are the fixture with a carriage return ahead of its first line feed, the fixture less its
/// last line feed and the fixture behind a byte order mark. The digest is of every byte read:
/// a file of 2 MiB is refused under the digest of the file that differs from it in the last
/// byte alone. The fixture itself is refused under each digest that is one digit off its own,
/// whichever digit, with no record asked. Beside `--record` at a path where an entry stands
/// it is refused under another digest the same way, and the entry stays as it is.
#[test]
fn a_samples_file_of_other_bytes_than_the_stated_digest_is_refused_with_no_line_and_no_record() {
    let desk = Desk::new();
    let (samples, record) = (desk.path("samples.jsonl"), desk.path("refused.json"));
    let refusal = |read: &str, stated: &str| {
        let words = other_bytes(read, stated);
        [format!("measure-pair: {samples:?}: {words}")]
    };
    let refused = |other: &[u8], stated: &str| {
        let record = record.to_str().expect("UTF-8");
        let ended = desk.bytes(other, &["--samples-sha256", stated, "--record", record]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
        assert_eq!(ended.err, refusal(&sha256(other), stated));
        let entry = fs::symlink_metadata(record).expect_err("a refused input creates no record");
        assert_eq!(entry.kind(), io::ErrorKind::NotFound, "{entry}");
    };

    let driver = text(&driver());
    let read = desk.file(&driver, &[]);
    assert_eq!(read.code, 0, "{:?}", read.err);
    for run in ["fixturf", "fixtrue"] {
        let other = driver.replacen("\"run\":\"fixture\"", &format!("\"run\":\"{run}\""), 1);
        assert_eq!(other.len(), driver.len(), "{run}");
        assert_eq!(desk.file(&other, &[]), read, "{run} reads without the word");
        refused(other.as_bytes(), &sha256(&driver));
    }

    let mut raw = driver.clone().into_bytes();
    raw[0] = 0xff;
    let unread = desk.bytes(&raw, &[]);
    assert_eq!((unread.code, unread.out.as_str()), (1, ""));
    let content = "line 1 is no JSON object";
    assert!(unread.err[0].ends_with(content), "{:?}", unread.err);
    refused(&raw, &sha256(&driver));
    let (mut returned, mut cut) = (driver.clone().into_bytes(), driver.clone().into_bytes());
    let feed = returned.iter().position(|byte| *byte == b'\n');
    returned.insert(feed.expect("a line feed"), b'\r');
    assert_eq!(cut.pop(), Some(b'\n'));
    let marked = [&[0xef, 0xbb, 0xbf][..], driver.as_bytes()].concat();
    for other in [&returned, &cut, &marked] {
        refused(other, &sha256(&driver));
    }
    let long = vec![b' '; 2 << 20];
    let mut tailed = long.clone();
    tailed[long.len() - 1] = b'\n';
    refused(&tailed, &sha256(&long));

    let own = sha256(&driver);
    for at in 0..own.len() {
        let digit = if &own[at..=at] == "0" { "1" } else { "0" };
        let off = format!("{}{digit}{}", &own[..at], &own[at + 1..]);
        let ended = desk.file(&driver, &["--samples-sha256", &off]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
        assert_eq!(ended.err, refusal(&own, &off), "digit {at}");
    }
    let (off, stands) = ("0".repeat(64), desk.put("stands.json", "an entry"));
    let stood = stands.to_str().expect("UTF-8");
    let ended = desk.file(&driver, &["--samples-sha256", &off, "--record", stood]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    assert_eq!(ended.err, refusal(&own, &off));
    let entry = fs::read_to_string(&stands).expect("the entry stands");
    assert_eq!(entry, "an entry");

    let gate = gate();
    let mut later = gate.clone();
    let last = later.len() - 1;
    let end = number(&later[last], 3);
    // One digit changes and no other byte, whatever the digit.
    let moved = if end % 10 == 9 { end - 1 } else { end + 1 };
    later[last] = with(&later[last], 3, moved);
    let read = desk.lines(&later, &[]);
    assert_eq!(read.code, 0, "{:?}", read.err);
    refused(text(&later).as_bytes(), &sha256(text(&gate)));
}

/// The refusal of other bytes stands directly behind the read of the file, ahead of every
/// refusal of the file's content, whichever form's reader refuses it. A file of no byte, a
/// first line longer than its bound, a first line that is no JSON object, a header of neither
/// form, a driver's file with no closing line and a hit gate's file one line short of its
/// header's plan are each refused for that content without the word and under the digest of
/// their own bytes, and under the digest of the driver's fixture for their bytes, in the words
/// that name both digests.
#[test]
fn the_refusal_of_other_bytes_stands_ahead_of_every_refusal_of_the_file_s_content() {
    let desk = Desk::new();
    let driver = driver();
    let stated = sha256(text(&driver));
    let headed = |first: String| {
        let mut lines = driver.clone();
        lines[0] = first;
        lines
    };
    for (lines, content) in [
        (Vec::new(), "line 1 is no JSON object"),
        (
            headed(" ".repeat(65_537)),
            "line 1 is longer than 65536 bytes",
        ),
        (headed(driver[2].clone()), "line 1 is no JSON object"),
        (
            headed(driver[0].replace("\"form\":2", "\"form\":1")),
            "line 1 is no header of a samples form",
        ),
        (
            driver[..driver.len() - 1].to_vec(),
            "the file holds no closing line",
        ),
        (
            gate()[..3200].to_vec(),
            "the file holds 3199 samples where its header plans 3200",
        ),
    ] {
        let unread = desk.lines(&lines, &[]);
        assert_eq!((unread.code, unread.out.as_str()), (1, ""), "{content}");
        assert!(unread.err[0].ends_with(content), "{:?}", unread.err);
        let own = sha256(text(&lines));
        let under = desk.lines(&lines, &["--samples-sha256", &own]);
        assert_eq!(under, unread, "{content}: under its own digest");
        let ended = desk.lines(&lines, &["--samples-sha256", &stated]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{content}");
        let refusal = other_bytes(&own, &stated);
        assert!(ended.err[0].ends_with(&refusal), "{:?}", ended.err);
    }
}

/// Driver's files that differ in the header's `run` alone, or in its `zero_unix_us` alone,
/// print the same lines and notes and give records that differ. Each record names its own
/// file's run as the header states it, a name of more than 64 characters with a blank at each
/// end, a capital, a quote, a backslash and a letter outside ASCII among them, its own file's
/// start, one microsecond behind the fixture's read back exactly, and the digest of its own
/// file's bytes. Each names the header's members in the header's order, once, one of the
/// number 0 among them, and each file's lines under `--record` are its lines without it, every
/// one with the header's members.
#[test]
fn driver_s_files_that_differ_in_run_or_in_their_start_alone_give_records_that_differ() {
    let desk = Desk::new();
    let mut first = driver();
    let stated = r#""members":{"warm":1,"depth":8,"idle":0}"#;
    first[0] = first[0].replace(r#""members":{}"#, stated);
    let (mut renamed, mut later) = (first.clone(), first.clone());
    let another =
        r#"" A \"second\" \\ run at the caf\u00e9, named at more length than 64 bytes hold ""#;
    renamed[0] = renamed[0].replace(r#""run":"fixture""#, &format!("\"run\":{another}"));
    later[0] = counted(&later[0], "zero_unix_us", |start| start + 1);
    let (ended, record) = recorded(&desk, &first, "first.json");
    let fixture = [r#""fixture""#, "1700000000000000"];
    for (lines, name, [run, start]) in [
        (&first, "again.json", fixture),
        (&renamed, "renamed.json", [another, fixture[1]]),
        (&later, "later.json", [fixture[0], "1700000000000001"]),
    ] {
        let (again, other) = recorded(&desk, lines, name);
        assert_eq!(again, ended, "{name}: no line and no note reads the member");
        let unrecorded = desk.lines(lines, &[]);
        assert_eq!(again, unrecorded, "{name}: the record changes no line");
        assert_eq!(other == record, *lines == first, "{name}");
        assert_eq!(held(&other, &["run"]), run, "{name}");
        assert_eq!(held(&other, &["zero_unix_us"]), start, "{name}");
        let digest = format!("\"{}\"", sha256(text(lines)));
        assert_eq!(held(&other, &["samples_sha256"]), digest, "{name}");
        let members = r#"{"warm": 1, "depth": 8, "idle": 0}"#;
        assert_eq!(held(&other, &["members"]), members, "{name}");
        let membered = format!(", \"members\": {members}}}");
        let carried = again.out.lines().all(|line| line.ends_with(&membered));
        assert!(carried && !again.out.is_empty(), "{name}: {}", again.out);
    }
}

/// [`published`], the command's publication of its record, with the written file's own read
/// of its status, as the command hands it.
fn created(
    path: &Path,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    synced: impl FnMut(&File) -> io::Result<()>,
    link: impl FnOnce(&File, &File, &CStr) -> io::Result<()>,
) -> Result<(), String> {
    published(path, write, synced, link, File::metadata)
}

/// A record whose write fails leaves no entry and removes none: the record's bytes stand in a
/// file that has no name until they are written whole, so the directory lists what it listed
/// while the bytes stand and behind the failed call, and the same path is free for the next
/// run. An entry that stands at the path is refused and read back unchanged.
///
/// The case rejects a command that creates the record's entry ahead of its write, one that
/// writes into a file of another name and removes it on the failure, and one whose link
/// replaces an entry.
#[test]
fn a_record_that_is_not_written_whole_leaves_no_entry() {
    let desk = Desk::new();
    let path = desk.path("record.json");
    let entries = || {
        let entries = fs::read_dir(desk.path("")).expect("the directory lists");
        let names = entries.map(|entry| entry.expect("an entry").file_name());
        let mut names: Vec<OsString> = names.collect();
        names.sort();
        names
    };
    let before = entries();
    let partial = |file: &mut dyn Write| {
        file.write_all(b"{\"form\"")?;
        assert_eq!(entries(), before, "the bytes stand under no name");
        Err(io::Error::other("no room"))
    };
    let failed = created(&path, partial, File::sync_all, linked);
    let reason = failed.expect_err("the write failed");
    assert!(
        reason.ends_with("the record is not written: no room"),
        "{reason}"
    );
    assert_eq!(entries(), before, "the directory holds what it held");
    let whole = |file: &mut dyn Write| file.write_all(b"{}\n");
    created(&path, whole, File::sync_all, linked).expect("the path is free again");
    let other = |file: &mut dyn Write| file.write_all(b"another");
    let stands = created(&path, other, File::sync_all, linked).expect_err("an entry stands");
    // The system's words for an entry that stands, as the C library of the build spells them.
    let exists = io::Error::from_raw_os_error(libc::EEXIST);
    let refused = format!("the record is not written: {exists}");
    assert!(stands.ends_with(&refused), "{stands}");
    assert_eq!(
        fs::read_to_string(&path).expect("the record stands"),
        "{}\n"
    );
}

/// A record's write that fails or ends touches no file that another program put at the
/// record's path meanwhile. Where a file is put there inside a write that then fails, the
/// file stays as it is and the refusal names the write's cause alone; where it is put at a
/// path that was free, inside a write that ends, the link is refused, since it replaces
/// nothing, and the file stays as it is.
///
/// The second half rejects a command that reads the path for an entry as it starts and
/// publishes by a call that replaces.
#[test]
fn a_failed_record_write_leaves_another_file_that_stands_at_its_path() {
    let desk = Desk::new();
    let path = desk.path("record.json");
    let failed = |file: &mut dyn Write| {
        file.write_all(b"{\"form\"")?;
        fs::write(&path, "another")?;
        Err(io::Error::other("no room"))
    };
    let reason = created(&path, failed, File::sync_all, linked).expect_err("the write failed");
    assert!(
        reason.ends_with("the record is not written: no room"),
        "{reason}"
    );
    let other = |path: &Path| fs::read_to_string(path).expect("the other file stands");
    assert_eq!(other(&path), "another");

    let free = desk.path("free.json");
    let ended = |file: &mut dyn Write| {
        file.write_all(b"{}\n")?;
        fs::write(&free, "another")
    };
    let raced = created(&free, ended, File::sync_all, linked).expect_err("the link is refused");
    let exists = io::Error::from_raw_os_error(libc::EEXIST);
    let refused = format!("the record is not written: {exists}");
    assert!(raced.ends_with(&refused), "{raced}");
    assert_eq!(other(&free), "another");
}

/// The sync of the record's file is a step of the publication, between the write and the
/// link: where it fails, the record is not written, with the sync's cause, and the directory
/// holds what it held.
///
/// The case rejects a publication that links behind a sync it does not read, and one that
/// runs no sync.
#[test]
fn a_record_whose_sync_fails_leaves_no_entry() {
    let desk = Desk::new();
    let path = desk.path("record.json");
    let listed = || {
        fs::read_dir(desk.path(""))
            .expect("the directory lists")
            .count()
    };
    let before = listed();
    let whole = |file: &mut dyn Write| file.write_all(b"{}\n");
    let unsynced = |_: &File| Err(io::Error::other("no sync"));
    let reason = created(&path, whole, unsynced, linked).expect_err("the sync failed");
    assert!(
        reason.ends_with("the record is not written: no sync"),
        "{reason}"
    );
    assert_eq!(listed(), before, "the directory holds what it held");
}

/// A link can make its entry and still return an error, so the link's error alone is no word
/// on the record: the record's name is read in the held directory, with no link followed, and
/// held to the file that was written. A link that is made and then returns an error leaves a
/// record written, and the publication returns no error. A link that returns an error and
/// makes no entry, and one that returns it beside another file at the name, is a record not
/// written, with the link's error, and the other file stays as it is. So is a last name of
/// 256 bytes, more than a directory takes, on a path under the system's bound, which the
/// system refuses to the link and to the look alike: no entry stands under such a name, and
/// the command, given it as its record, exits 1 with the words it had, no line on standard
/// output and no entry. Where the name does not
/// read, here in a directory whose every permission bit the link's step took away, the
/// publication says that whether the record is written is unknown, with both causes, and the
/// record in fact stands; a process that the system lets pass a directory's permission bits
/// reads the name whatever its directory's mode, and is answered that the record is written:
/// the case takes which of the two it is from a lookup of a control entry of that directory
/// under the mode 000. It reads the directory's own mode ahead of that lookup and holds it to
/// 000, so a link's step that left the directory open fails the case, and a lookup that fails
/// for another cause than the mode fails it as well.
///
/// The case rejects a publication that reads every error of the link as a record not written,
/// one that takes any entry at the name for the record, one that reads a name it cannot
/// read as no entry, and one that reads a name too long as an outcome unknown.
#[test]
fn a_link_that_returns_an_error_is_held_to_the_name_it_was_to_make() {
    let desk = Desk::new();
    let whole = |file: &mut dyn Write| file.write_all(b"{}\n");
    let lost = || io::Error::other("the reply is lost");
    let read = |path: &Path| fs::read_to_string(path).expect("the file stands");

    let made = desk.path("made.json");
    let erring = |file: &File, held: &File, name: &CStr| {
        linked(file, held, name)?;
        Err(lost())
    };
    assert_eq!(created(&made, whole, File::sync_all, erring), Ok(()));
    assert_eq!(read(&made), "{}\n", "the record that was linked");

    let unwritten = "the record is not written: the reply is lost";
    let unmade = desk.path("unmade.json");
    let none = |_: &File, _: &File, _: &CStr| Err(lost());
    let refused = created(&unmade, whole, File::sync_all, none).expect_err("no entry is made");
    assert!(refused.ends_with(unwritten), "{refused}");
    let entry = fs::symlink_metadata(&unmade).expect_err("no entry stands");
    assert_eq!(entry.kind(), io::ErrorKind::NotFound, "{entry}");

    let taken = desk.path("taken.json");
    let beside = |_: &File, _: &File, _: &CStr| {
        fs::write(&taken, "another")?;
        Err(lost())
    };
    let refused = created(&taken, whole, File::sync_all, beside).expect_err("another file");
    assert!(refused.ends_with(unwritten), "{refused}");
    assert_eq!(read(&taken), "another", "the other file is as it was");

    let long = desk.path(&"r".repeat(256));
    assert!(
        long.as_os_str().len() < 4_096,
        "the path is one the system takes"
    );
    let ended = desk.lines(&gate(), &["--record", long.to_str().expect("UTF-8")]);
    // The system's words for a name too long, as the C library of the build spells them.
    let too_long = io::Error::from_raw_os_error(libc::ENAMETOOLONG);
    let named = format!("measure-pair: {long:?}: the record is not written: {too_long}");
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    assert_eq!(ended.err, [named]);
    let listed = fs::read_dir(desk.path("")).expect("the directory lists");
    let mut names = listed.map(|entry| entry.expect("an entry reads").file_name());
    assert!(
        names.all(|name| name.len() < 256),
        "no entry of the name stands"
    );

    let closed = desk.path("closed");
    fs::create_dir(&closed).expect("the directory is made");
    let control = desk.put("closed/control", "");
    let mode = |bits| fs::set_permissions(&closed, Permissions::from_mode(bits));
    let unread = closed.join("record.json");
    let shut = |file: &File, held: &File, name: &CStr| {
        linked(file, held, name)?;
        mode(0o000)?;
        Err(lost())
    };
    let unknown = created(&unread, whole, File::sync_all, shut);
    // The directory's own mode is read ahead of the probe: a link that did not close the
    // directory leaves the name readable, and the probe would then answer for a directory
    // that was never closed.
    let closed_to = fs::metadata(&closed).map(|status| status.permissions().mode() & 0o7777);
    // Whether this process reads a name of the directory under the mode 000, as one that
    // the system lets pass a directory's permission bits does, is read on a control entry.
    let probe = fs::symlink_metadata(&control).map(drop);
    mode(0o700).expect("the directory takes its mode again");
    assert_eq!(closed_to.ok(), Some(0), "the link closed the directory");
    let denied = io::Error::from_raw_os_error(libc::EACCES);
    let expected = match probe.map_err(|error| error.raw_os_error()) {
        Ok(()) => Ok(()),
        Err(Some(libc::EACCES)) => Err(format!(
            "{unread:?}: whether the record is written is unknown: its link returned an error \
             (the reply is lost), and its name is not held to the file that was written \
             ({denied})"
        )),
        Err(other) => panic!("the probe failed for another cause than the mode: {other:?}"),
    };
    assert_eq!(unknown, expected);
    assert_eq!(read(&unread), "{}\n", "the record stands");
}

/// "Not written" is said only of a file that holds no link. A link that names the file
/// otherwise than by the record's name and then returns an error leaves no entry at the
/// record's name, and the file holds one link: the publication says that whether the record
/// is written is unknown, with the link count, and the file stands under the other name.
///
/// The case rejects a publication that reads a missing entry at the record's name as a
/// record not written whatever the file's link count.
#[test]
fn a_link_made_under_another_name_leaves_the_outcome_unknown() {
    let desk = Desk::new();
    let (path, other) = (desk.path("record.json"), desk.path("other.json"));
    let whole = |file: &mut dyn Write| file.write_all(b"{}\n");
    let elsewhere = |file: &File, held: &File, _: &CStr| {
        linked(file, held, c"other.json")?;
        Err(io::Error::other("the reply is lost"))
    };
    let unknown = created(&path, whole, File::sync_all, elsewhere);
    let expected = format!(
        "{path:?}: whether the record is written is unknown: its link returned an error (the \
         reply is lost), and its name is not held to the file that was written (its link count \
         is 1)"
    );
    assert_eq!(unknown, Err(expected));
    let entry = fs::symlink_metadata(&path).expect_err("no entry stands at the record's name");
    assert_eq!(entry.kind(), io::ErrorKind::NotFound, "{entry}");
    let stands = fs::read_to_string(&other).expect("the file stands under the other name");
    assert_eq!(stands, "{}\n");
}

/// Behind a link that returned no error the record's name is held to the file that was
/// written as well. A link that sets another file at the record's name, as a link through a
/// stand-in for the descriptors' directory can, and a link that sets no entry there, each
/// return no error: the publication says that whether the record is written is unknown,
/// with what the look found, and syncs nothing behind such a link. The other file stands as
/// it was.
///
/// The case rejects a publication that takes a link's return alone for the record written,
/// which syncs the file once more and returns no error.
#[test]
fn a_link_that_returns_no_error_is_held_to_the_file_that_was_written() {
    let desk = Desk::new();
    let path = desk.path("record.json");
    let whole = |file: &mut dyn Write| file.write_all(b"{}\n");
    let syncs = RefCell::new(0);
    let synced = |file: &File| {
        *syncs.borrow_mut() += 1;
        file.sync_all()
    };
    let unknown = |found: &str| {
        format!(
            "{path:?}: whether the record is written is unknown: its link returned no error, \
             and its name is not held to the file that was written ({found})"
        )
    };
    let other = |_: &File, _: &File, _: &CStr| fs::write(&path, "another\n");
    let held = created(&path, whole, synced, other);
    assert_eq!(held, Err(unknown("another file stands at its name")));
    let stands = fs::read_to_string(&path).expect("the other file reads");
    assert_eq!(stands, "another\n", "the other file stands");
    assert_eq!(*syncs.borrow(), 1, "no sync behind such a link");
    fs::remove_file(&path).expect("the other file is removed");
    let nothing = |_: &File, _: &File, _: &CStr| Ok(());
    let held = created(&path, whole, synced, nothing);
    let absent = io::Error::from_raw_os_error(libc::ENOENT);
    assert_eq!(held, Err(unknown(&absent.to_string())));
    let entry = fs::symlink_metadata(&path).expect_err("no entry stands at the record's name");
    assert_eq!(entry.kind(), io::ErrorKind::NotFound, "{entry}");
    assert_eq!(*syncs.borrow(), 2, "no sync behind such a link");
}

/// [`created`] uses the identity of the directory entry at `path` to verify publication.
#[test]
fn a_symbolic_link_at_the_record_s_name_is_another_file_than_the_record() {
    let desk = Desk::new();
    let (path, other) = (desk.path("record.json"), desk.path("other.json"));
    let whole = |file: &mut dyn Write| file.write_all(b"{}\n");
    let syncs = RefCell::new(0);
    let synced = |file: &File| {
        *syncs.borrow_mut() += 1;
        file.sync_all()
    };
    let led = |file: &File, held: &File, _: &CStr| {
        linked(file, held, c"other.json")?;
        std::os::unix::fs::symlink("other.json", &path)
    };
    let unknown = created(&path, whole, synced, led);
    let expected = format!(
        "{path:?}: whether the record is written is unknown: its link returned no error, and \
         its name is not held to the file that was written (another file stands at its name)"
    );
    assert_eq!(unknown, Err(expected));
    assert_eq!(*syncs.borrow(), 1, "the one sync stands ahead of the link");
    let entry = fs::symlink_metadata(&path).expect("the entry at the record's name reads");
    assert!(entry.file_type().is_symlink(), "the symbolic link stays");
    let leads = fs::read_link(&path).expect("the symbolic link reads");
    assert_eq!(leads, Path::new("other.json"));
    let stands = fs::read_to_string(&other).expect("the file stands under the other name");
    assert_eq!(stands, "{}\n");
}

/// Behind a link's error, a name that was the file's own at the look beside a file that holds
/// no link leaves the outcome unknown. The link sets the record's own file at its name and
/// returns an error, and the read of the file's status hands back the status that the file
/// had at its first sync, under no name: the publication says that whether the record is
/// written is unknown, with the link count 0, syncs nothing more, and leaves the entry as the
/// link made it. Behind the same link with the file's own read of its status the record is
/// written, and the file is synced once more.
///
/// The two readings behind a link stand in one order, the name first and the file's count of
/// links behind it. A name that goes between the two is played by a read of the status that
/// first takes the record's name away and then reads the file's own state: the look has found
/// the file under its name, the status holds no link, and the publication says that whether
/// the record is written is unknown, with the link count 0, behind the one sync ahead of the
/// link.
///
/// The case rejects a publication that takes a name of the file's own for the record written
/// whatever the file's link count, and one that reads the file's status ahead of its name,
/// which finds no entry behind a link that returned an error and says that the record is not
/// written.
#[test]
fn a_name_of_the_file_s_own_beside_a_link_count_of_0_leaves_the_outcome_unknown() {
    let desk = Desk::new();
    let (path, control) = (desk.path("record.json"), desk.path("control.json"));
    let whole = |file: &mut dyn Write| file.write_all(b"{}\n");
    let lost = |file: &File, held: &File, name: &CStr| {
        linked(file, held, name)?;
        Err(io::Error::other("the reply is lost"))
    };
    let (syncs, unnamed) = (RefCell::new(0), RefCell::new(None));
    let synced = |file: &File| {
        *syncs.borrow_mut() += 1;
        unnamed.borrow_mut().get_or_insert(file.metadata()?);
        file.sync_all()
    };
    let earlier = |_: &File| {
        let status: Option<fs::Metadata> = unnamed.borrow().clone();
        Ok(status.expect("the first sync read the file's status"))
    };
    let unknown = published(&path, whole, synced, lost, earlier);
    let expected = format!(
        "{path:?}: whether the record is written is unknown: its link returned an error (the \
         reply is lost), and its name is not held to the file that was written (its link count \
         is 0)"
    );
    assert_eq!(unknown, Err(expected));
    assert_eq!(*syncs.borrow(), 1, "no sync behind the look");
    let stands = fs::read_to_string(&path).expect("the entry stands as the link made it");
    assert_eq!(stands, "{}\n");
    let written = published(&control, whole, synced, lost, File::metadata);
    assert_eq!(written, Ok(()), "the file's own status is a record written");
    assert_eq!(
        *syncs.borrow(),
        3,
        "the record is synced once more behind its link"
    );
    let gone = desk.path("gone.json");
    let taken = |file: &File| {
        fs::remove_file(&gone)?;
        file.metadata()
    };
    let unknown = published(&gone, whole, synced, lost, taken);
    let expected = format!(
        "{gone:?}: whether the record is written is unknown: its link returned an error (the \
         reply is lost), and its name is not held to the file that was written (its link count \
         is 0)"
    );
    assert_eq!(unknown, Err(expected));
    assert_eq!(*syncs.borrow(), 4, "one sync, ahead of the link");
    let entry = fs::symlink_metadata(&gone).expect_err("the name went between the readings");
    assert_eq!(entry.kind(), io::ErrorKind::NotFound, "{entry}");
}

/// Behind a link that is made the record's file is synced once more, under its name: the
/// steps run in the order of the write, the sync, the link and the sync. At the first sync
/// the file holds the record whole under no name of any directory, and the record's name
/// holds no entry; at the second the file holds one name, and the record's name stands.
/// Where that second
/// sync fails, the entry stands whole and is not removed, and the publication says that the
/// record is linked and its sync behind the link failed, with the sync's cause.
///
/// The case rejects a publication that syncs the file only while it has no name, one that
/// syncs ahead of the write, and one that writes the record under a name of another
/// directory and links that file.
#[test]
fn a_record_is_synced_once_more_behind_its_link() {
    let desk = Desk::new();
    let record = desk.path("record.json");
    let (steps, seen) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let whole = |file: &mut dyn Write| {
        steps.borrow_mut().push("write");
        file.write_all(b"{}\n")
    };
    let synced = |file: &File| {
        steps.borrow_mut().push("sync");
        let held = file.metadata()?;
        let named = fs::symlink_metadata(&record).is_ok();
        seen.borrow_mut().push((held.len(), held.nlink(), named));
        file.sync_all()
    };
    let link = |file: &File, held: &File, name: &CStr| {
        steps.borrow_mut().push("link");
        linked(file, held, name)
    };
    let published = created(&record, whole, synced, link);
    assert_eq!(published, Ok(()));
    assert_eq!(*steps.borrow(), ["write", "sync", "link", "sync"]);
    // The record's three bytes, the file's count of names, and whether the record's name stands.
    assert_eq!(*seen.borrow(), [(3, 0, false), (3, 1, true)]);

    let path = desk.path("unsynced.json");
    let mut syncs = 0;
    let second = |file: &File| {
        syncs += 1;
        match syncs {
            1 => file.sync_all(),
            _ => Err(io::Error::other("no sync")),
        }
    };
    let unsynced = created(&path, whole, second, linked);
    let expected =
        format!("{path:?}: the record is linked, and its sync behind the link failed: no sync");
    assert_eq!(unsynced, Err(expected));
    let stands = fs::read_to_string(&path).expect("the entry stands");
    assert_eq!(stands, "{}\n");
}

/// The record's directory is held by an open that asks no permission of the directory itself:
/// a record is published in a directory whose mode gives its owner write and search permission
/// and no read permission.
///
/// The case rejects an open of the directory for reading, which is what the standard
/// library's open makes of `O_PATH` under a C library whose mask of the access mode holds
/// that flag's bit. The superuser opens the directory either way.
#[test]
fn a_record_is_published_in_a_directory_that_gives_no_read_permission() {
    let desk = Desk::new();
    let unread = desk.path("unread");
    fs::create_dir(&unread).expect("the directory is made");
    let mode = |bits| fs::set_permissions(&unread, Permissions::from_mode(bits));
    mode(0o300).expect("the directory takes its mode");
    let whole = |file: &mut dyn Write| file.write_all(b"{}\n");
    let published = created(&unread.join("record.json"), whole, File::sync_all, linked);
    mode(0o700).expect("the directory takes its mode again");
    assert_eq!(published, Ok(()));
    let record = fs::read_to_string(unread.join("record.json"));
    assert_eq!(record.expect("the record stands"), "{}\n");
}

/// The record's directory is read from its path once: where the directory is moved aside
/// inside the write and another is set at its name, the record stands in the directory that
/// was opened, and the other holds nothing. Each directory is given the mode 0700, and the
/// record the mode 0600 ahead of its read, whatever mask the test process was started under.
///
/// The case rejects a link that reads the record's whole path again behind the write.
#[test]
fn a_record_stands_in_the_directory_that_was_opened_for_it() {
    let desk = Desk::new();
    let (run, aside) = (desk.path("run"), desk.path("aside"));
    let made = |directory: &Path| {
        fs::create_dir(directory)?;
        fs::set_permissions(directory, Permissions::from_mode(0o700))
    };
    made(&run).expect("the run's directory is made");
    let moved = |file: &mut dyn Write| {
        file.write_all(b"{}\n")?;
        fs::rename(&run, &aside)?;
        made(&run)
    };
    created(&run.join("record.json"), moved, File::sync_all, linked).expect("the record is linked");
    // The record's mode is 0644 less what the process's mask takes, and the case reads the
    // record under a mode of its own.
    let record = aside.join("record.json");
    fs::set_permissions(&record, Permissions::from_mode(0o600)).expect("the record takes a mode");
    let record = fs::read_to_string(record);
    assert_eq!(
        record.expect("the record stands where it was opened"),
        "{}\n"
    );
    let other = fs::read_dir(&run).expect("the other directory lists");
    assert_eq!(other.count(), 0, "the other directory holds nothing");
}

/// The publication names the held directory and the record's file through the descriptors of
/// the calling thread: a thread that holds a descriptor table of its own, apart from the one
/// its process's first thread holds, publishes the bytes it wrote.
///
/// The test's thread, in the process's shared table, holds two decoy files of the record's
/// directory. The thread apart takes a copy of the table, gives up its copy of the decoy at
/// the greater number, fills every free number below that one and then gives up its copy of
/// the other, so the publication's directory and file take exactly those two numbers in its
/// own table, where the shared table holds the two decoys. The fill ends at the open that
/// returns the greater number itself, so it asks for no number above it and for no order of
/// the two opens.
///
/// The case rejects a link through the descriptors of the process's first thread, which
/// links a decoy at the record's path: the record then holds the decoy's bytes, and the
/// decoy two names. It rejects as well an open of the file with no name through those
/// descriptors, which names a decoy as the directory and is refused.
#[test]
fn a_thread_with_descriptors_of_its_own_publishes_the_record_it_wrote() {
    let desk = Desk::new();
    let path = desk.path("record.json");
    let decoys = ["decoy.json", "other.json"].map(|name| desk.put(name, "decoy"));
    let held = decoys
        .each_ref()
        .map(|decoy| File::open(decoy).expect("a decoy opens"));
    let numbers = held.each_ref().map(AsRawFd::as_raw_fd);
    let (lesser, greater) = (numbers[0].min(numbers[1]), numbers[0].max(numbers[1]));
    let to = path.clone();
    let apart = std::thread::spawn(move || {
        own_descriptors();
        given_up(greater);
        let mut filled = Vec::new();
        loop {
            let null = File::open("/dev/null").expect("the null device opens");
            if null.as_raw_fd() == greater {
                break;
            }
            filled.push(null);
        }
        given_up(lesser);
        let whole = |file: &mut dyn Write| file.write_all(b"{\"form\": 2}\n");
        let linked = created(&to, whole, File::sync_all, linked);
        drop(filled);
        linked
    });
    let linked = apart.join().expect("the thread ends");
    assert_eq!(linked, Ok(()));
    let record = fs::read_to_string(&path).expect("the record stands");
    assert_eq!(record, "{\"form\": 2}\n");
    for (decoy, held) in decoys.iter().zip(&held) {
        let names = held.metadata().expect("a decoy's status reads").nlink();
        let bytes = fs::read_to_string(decoy).expect("a decoy reads");
        assert_eq!(
            (names, bytes.as_str()),
            (1, "decoy"),
            "the decoy is as it was"
        );
    }
}

/// Gives the calling thread a descriptor table of its own, a copy of the test process's, which
/// ends with the thread.
fn own_descriptors() {
    // SAFETY: `unshare` takes one flag word, and `CLONE_FILES` gives the calling thread a copy
    // of the descriptor table, which ends with the thread.
    let unshared = unsafe { libc::unshare(libc::CLONE_FILES) };
    assert_eq!(unshared, 0, "{}", io::Error::last_os_error());
}

/// Gives up the descriptor `number` in the calling thread's own descriptor table, which
/// [`own_descriptors`] gave it.
fn given_up(number: libc::c_int) {
    // SAFETY: `close` takes a descriptor's number. The calling thread's own table holds at
    // `number` its copy of a descriptor that no value of the thread owns, and the close
    // leaves the test process's shared table as it is.
    let closed = unsafe { libc::close(number) };
    assert_eq!(closed, 0, "{}", io::Error::last_os_error());
}

/// A new empty file `name` of `desk`, for a case that opens one file for writing more than
/// once: the desk gives each fixture a mode under which its owner reads and writes it,
/// whatever mask the test process was started under.
fn log(desk: &Desk, name: &str) -> PathBuf {
    desk.put(name, "")
}

/// Sets the file of the descriptor `number` under the standard stream `stream` in the calling
/// thread's own descriptor table, which [`own_descriptors`] gave it.
fn set_under(stream: libc::c_int, number: libc::c_int) {
    // SAFETY: `dup2` takes two descriptors' numbers and touches no memory of the caller; it
    // sets the file at `stream` in the calling thread's own table.
    let set = unsafe { libc::dup2(number, stream) };
    assert_eq!(set, stream, "{}", io::Error::last_os_error());
}

/// An error of a stream's call as the cases compare it: the system's number where the error
/// holds one, and its text.
type Refusal = (Option<i32>, String);

/// The number and the text of `error`.
fn refusal(error: io::Error) -> Refusal {
    (error.raw_os_error(), error.to_string())
}

/// The refusal of the system's error `number`, as a call that the system refused returns it.
fn refused_with(number: i32) -> Refusal {
    refusal(io::Error::from_raw_os_error(number))
}

/// What a write on standard error and a text for standard output each gave, as the error's
/// number and text where one failed, behind the comparison of the calling thread's two
/// streams, and whether the two were compared.
fn noted_and_lined() -> (bool, Result<(), Refusal>, Result<(), Refusal>) {
    let mut err = Behind::new(io::stderr());
    let noted = err.write_all(b"a note\n");
    let lined = err.output()("a line\n");
    (
        err.compared(),
        noted.map_err(refusal),
        lined.map_err(refusal),
    )
}

/// A standard output that is closed is an error of the streams' comparison: the two streams
/// read as not compared, the state in which the command writes its notes and no
/// observation, and a text for standard output behind that comparison is refused with that
/// error, the system's error for a descriptor that is not open. The case's thread holds a
/// descriptor table of its own, a copy of the test process's, and closes its copy of
/// descriptor 1 there, so the test process's standard output stays open.
///
/// The case rejects a comparison that takes a stream whose status is not read for a stream
/// of another file than standard error's, which reads the two as compared.
#[test]
fn a_closed_standard_output_is_an_error_of_the_streams_comparison() {
    let apart = std::thread::spawn(|| {
        own_descriptors();
        given_up(libc::STDOUT_FILENO);
        let err = Behind::new(io::stderr());
        let written = err.output()("a line\n");
        (err.compared(), written.map_err(|error| error.to_string()))
    });
    let (compared, written) = apart.join().expect("the thread ends");
    assert!(!compared, "a closed stream is not compared");
    let closed = io::Error::from_raw_os_error(libc::EBADF);
    let unread = format!("standard output is not compared with standard error: {closed}");
    assert_eq!(written, Err(unread));
}

/// Each standard stream that is closed at the comparison is met by its number. One file stands
/// under standard output and under standard error in a thread's own descriptor table, each by
/// an open of its own, and the case then closes there standard input alone, standard error
/// alone, standard output with standard error, and all three. A closed standard input changes
/// nothing: the two streams are compared as one file, and the note and the text stand in the
/// file in turn. In each other state the two streams read as not compared, the text for
/// standard output is refused with the comparison's error, the system's error for a
/// descriptor that is not open, and the file holds no byte.
///
/// The case rejects a comparison that takes a standard error whose status is not read for a
/// stream of another file than standard output's, which writes the text at standard output's
/// own offset.
#[test]
fn each_standard_stream_closed_at_the_comparison_is_met_by_its_number() {
    let closed = io::Error::from_raw_os_error(libc::EBADF);
    // The comparison's error is the command's own sentence over the system's text, and holds
    // no number.
    let unread = format!("standard output is not compared with standard error: {closed}");
    let unread: Refusal = (None, unread);
    let (out, err) = (libc::STDOUT_FILENO, libc::STDERR_FILENO);
    type State = (
        &'static [libc::c_int],
        bool,
        Result<(), Refusal>,
        &'static str,
    );
    let states: [State; 4] = [
        (&[libc::STDIN_FILENO], true, Ok(()), "a note\na line\n"),
        (&[libc::STDERR_FILENO], false, Err(unread.clone()), ""),
        (
            &[libc::STDOUT_FILENO, libc::STDERR_FILENO],
            false,
            Err(unread.clone()),
            "",
        ),
        (
            &[libc::STDIN_FILENO, libc::STDOUT_FILENO, libc::STDERR_FILENO],
            false,
            Err(unread),
            "",
        ),
    ];
    for (given, compared, lined, held) in states {
        let desk = Desk::new();
        let log = log(&desk, "log");
        let both = log.clone();
        let apart = std::thread::spawn(move || {
            own_descriptors();
            for stream in [out, err] {
                let opened = File::options().write(true).open(&both);
                set_under(stream, opened.expect("the file opens").as_raw_fd());
            }
            given.iter().for_each(|stream| given_up(*stream));
            noted_and_lined()
        });
        let found = apart.join().expect("the thread ends");
        assert_eq!(found, (compared, Ok(()), lined), "{given:?}");
        let kept = fs::read_to_string(&log).expect("the file reads");
        assert_eq!(kept, held, "{given:?}");
    }
}

/// A duplicate is asked of a stream's number and is a descriptor of the caller's own at 3 or
/// above. The case's thread holds a descriptor table of its own with one file under standard
/// output and with standard input and standard error closed, so 0 and 2 are its least free
/// numbers: the duplicate of standard output takes a number of 3 or above, and a text written
/// through it stands in the file. The duplicate of each closed number, asked behind that one,
/// is the system's error for a descriptor that is not open: the first duplicate took neither
/// number, and a closed number gives no descriptor.
///
/// The case rejects a duplicate at the least free number, which sets standard output's file
/// under a closed standard stream, where the standard library's next write on that stream
/// lands in the file, and a duplicate that returns a descriptor for a number that holds no
/// file.
#[test]
fn a_duplicate_of_a_stream_s_number_is_the_caller_s_own_descriptor_at_3_or_above() {
    let desk = Desk::new();
    let log = log(&desk, "log");
    let under = log.clone();
    let apart = std::thread::spawn(move || {
        own_descriptors();
        let opened = File::options().write(true).open(&under);
        set_under(
            libc::STDOUT_FILENO,
            opened.expect("the file opens").as_raw_fd(),
        );
        let shut = [libc::STDIN_FILENO, libc::STDERR_FILENO];
        shut.into_iter().for_each(given_up);
        let copy = duplicate(libc::STDOUT_FILENO).map(File::from);
        let number = copy.as_ref().map(AsRawFd::as_raw_fd).ok();
        let written = copy.and_then(|mut copy| copy.write_all(b"a line\n"));
        let unopened = shut.map(|stream| duplicate(stream).map(drop));
        let number_of = |error: io::Error| error.raw_os_error();
        (
            number,
            written.map_err(number_of),
            unopened.map(|copy| copy.map_err(number_of)),
        )
    });
    let (number, written, unopened) = apart.join().expect("the thread ends");
    assert!(number.is_some_and(|number| number >= 3), "{number:?}");
    assert_eq!(written, Ok(()));
    assert_eq!(unopened, [Err(Some(libc::EBADF)); 2]);
    let kept = fs::read_to_string(&log).expect("the file reads");
    assert_eq!(kept, "a line\n");
}

/// A standard output that is closed behind the streams' comparison refuses the text for it:
/// the text's write returns the system's error for a descriptor that is not open, and no
/// byte counts as written. The case's thread holds a descriptor table of its own and sets
/// one file there under both streams, each by an open of its own. Ahead of the close a note
/// on standard error and a text for standard output stand in the file in turn, the text
/// behind the note, which shows that the two streams were compared as one file; behind the
/// close a second text and a second note are each refused, and the file holds what it held.
///
/// The case rejects a write that passes over an offset that is not read and counts a text
/// as written on a stream that is closed.
#[test]
fn a_standard_output_closed_behind_the_comparison_refuses_the_text() {
    let desk = Desk::new();
    let log = log(&desk, "log");
    let both = log.clone();
    let apart = std::thread::spawn(move || {
        own_descriptors();
        for stream in [libc::STDOUT_FILENO, libc::STDERR_FILENO] {
            let opened = File::options().write(true).open(&both);
            set_under(stream, opened.expect("the file opens").as_raw_fd());
        }
        let mut err = Behind::new(io::stderr());
        let noted = err.write_all(b"a note\n").map_err(refusal);
        let first = err.output()("a line\n").map_err(refusal);
        let held = fs::read_to_string(&both).ok();
        given_up(libc::STDOUT_FILENO);
        let second = err.output()("a second line\n").map_err(refusal);
        let late = err.write_all(b"a second note\n").map_err(refusal);
        (err.compared(), noted, first, held, [second, late])
    });
    let (compared, noted, first, held, refused) = apart.join().expect("the thread ends");
    assert_eq!((compared, noted, first), (true, Ok(()), Ok(())));
    assert_eq!(held.as_deref(), Some("a note\na line\n"));
    let closed = refused_with(libc::EBADF);
    assert_eq!(refused, [Err(closed.clone()), Err(closed)]);
    let kept = fs::read_to_string(&log).expect("the file reads");
    assert_eq!(kept, "a note\na line\n", "no byte of the refused texts");
}

/// A standard error that is closed behind the streams' comparison refuses the text for
/// standard output as well: the text is written behind what standard error holds, and the
/// read of standard error's offset returns the system's error for a descriptor that is not
/// open. The case's thread sets one file under both streams in its own descriptor table, each
/// by an open of its own. Ahead of the close a note and a text stand in the file in turn;
/// behind it a second text and a second note are each refused with that error's number, and
/// the file holds what it held.
///
/// The case rejects a text's write that passes over standard error's offset where it is not
/// read, which writes the second text, and a note's write that counts the note as written on
/// the closed stream.
#[test]
fn a_standard_error_closed_behind_the_comparison_refuses_the_text_and_the_note() {
    let desk = Desk::new();
    let log = log(&desk, "log");
    let both = log.clone();
    let apart = std::thread::spawn(move || {
        own_descriptors();
        for stream in [libc::STDOUT_FILENO, libc::STDERR_FILENO] {
            let opened = File::options().write(true).open(&both);
            set_under(stream, opened.expect("the file opens").as_raw_fd());
        }
        let mut err = Behind::new(io::stderr());
        let number_of = |error: io::Error| error.raw_os_error();
        let noted = err.write_all(b"a note\n").map_err(number_of);
        let first = err.output()("a line\n").map_err(number_of);
        given_up(libc::STDERR_FILENO);
        let second = err.output()("a second line\n").map_err(number_of);
        let late = err.write_all(b"a second note\n").map_err(number_of);
        (err.compared(), [noted, first], [second, late])
    });
    let (compared, written, refused) = apart.join().expect("the thread ends");
    assert_eq!((compared, written), (true, [Ok(()), Ok(())]));
    assert_eq!(refused, [Err(Some(libc::EBADF)); 2]);
    let kept = fs::read_to_string(&log).expect("the file reads");
    assert_eq!(kept, "a note\na line\n", "no byte of the refused texts");
}

/// An offset that is not read refuses the write on either stream. One file stands under both
/// streams in a thread's own descriptor table, under one of them by a descriptor that names
/// the file and reads no offset of it (`O_PATH`) and under the other by an open for writing:
/// the two are compared as one file, a note on standard error and a text for standard output
/// are each refused with the system's error for such a descriptor, and the file holds no
/// byte. Each stream stands once as the one whose offset is not read. The descriptor that
/// names the file is opened by the crate's direct call, which hands `O_PATH` to the kernel
/// under every C library: the standard library's open clears that flag where the C library's
/// mask of the access mode holds its bit, and the stream would then read an offset.
///
/// The case rejects a writer that passes over an offset that is not read: it writes the note
/// where standard output's offset is not read, and the text where standard error's is not.
#[test]
fn an_offset_that_is_not_read_refuses_the_write_on_either_stream() {
    for unread in [libc::STDOUT_FILENO, libc::STDERR_FILENO] {
        let desk = Desk::new();
        let log = log(&desk, "log");
        let both = log.clone();
        let apart = std::thread::spawn(move || {
            own_descriptors();
            for stream in [libc::STDOUT_FILENO, libc::STDERR_FILENO] {
                let opened = match stream == unread {
                    true => {
                        let name = CString::new(both.as_os_str().as_bytes());
                        open_followed(None, &name.expect("a path with no NUL"), libc::O_PATH)
                    }
                    false => File::options().write(true).open(&both),
                };
                set_under(stream, opened.expect("the file opens").as_raw_fd());
            }
            noted_and_lined()
        });
        let found = apart.join().expect("the thread ends");
        let refused = Err(refused_with(libc::EBADF));
        assert_eq!(found, (true, refused.clone(), refused), "{unread}");
        let kept = fs::read_to_string(&log).expect("the file reads");
        assert_eq!(kept, "", "no byte where the offset of {unread} is not read");
    }
}

/// Where both offsets read and the text's write fails, the text's write returns the write's
/// own error. One file stands under both streams in a thread's own descriptor table, under
/// standard output by an open for reading alone and under standard error by an open for
/// writing: the note stands in the file, the text is refused with the system's error for a
/// descriptor that takes no write, and the file holds the note alone.
///
/// The case rejects a writer of the text that passes over its write's error and counts the
/// text as written.
#[test]
fn a_text_s_write_that_fails_behind_offsets_that_read_returns_its_own_error() {
    let desk = Desk::new();
    let log = log(&desk, "log");
    let both = log.clone();
    let apart = std::thread::spawn(move || {
        own_descriptors();
        let read = File::open(&both).expect("the file opens for reading");
        set_under(libc::STDOUT_FILENO, read.as_raw_fd());
        let written = File::options().write(true).open(&both);
        set_under(
            libc::STDERR_FILENO,
            written.expect("the file opens").as_raw_fd(),
        );
        noted_and_lined()
    });
    let found = apart.join().expect("the thread ends");
    let refused = Err(refused_with(libc::EBADF));
    assert_eq!(found, (true, Ok(()), refused));
    let kept = fs::read_to_string(&log).expect("the file reads");
    assert_eq!(kept, "a note\n", "the note alone");
}

/// One pipe under both streams is two streams of no regular file: a note and a text arrive in
/// the pipe in turn, as a run started with both streams on one pipe writes them, and no
/// offset is asked of the pipe. The pipe's ends stay with the test's thread; the thread apart
/// sets its copy of the write end under both streams in its own descriptor table.
///
/// The case rejects a comparison that takes one file under both streams for a regular file
/// whatever it is, which asks the pipe for an offset and refuses both writes.
#[test]
fn one_pipe_under_both_streams_takes_the_note_and_the_text_in_turn() {
    let (mut reader, writer) = io::pipe().expect("a pipe is made");
    let end = writer.as_raw_fd();
    let apart = std::thread::spawn(move || {
        own_descriptors();
        set_under(libc::STDOUT_FILENO, end);
        set_under(libc::STDERR_FILENO, end);
        given_up(end);
        noted_and_lined()
    });
    let found = apart.join().expect("the thread ends");
    assert_eq!(found, (true, Ok(()), Ok(())));
    drop(writer);
    let mut held = String::new();
    io::Read::read_to_string(&mut reader, &mut held).expect("the pipe reads to its end");
    assert_eq!(held, "a note\na line\n");
}

/// The entry writes no observation where the two streams were not compared. On a driver's
/// file, in a thread with a descriptor table of its own, with a file under standard error and
/// standard output closed, the run ends at 3, and the file holds the run's notes and the
/// sentence that the lines are not written whole, with the system's error for a descriptor
/// that is not open, and no line of the observation. With a second file under standard
/// output the run ends at 0: that file holds the lines, and the first the notes with the
/// observation behind them.
///
/// The case rejects an entry that writes the observation whatever the comparison gave.
#[test]
fn the_entry_writes_no_observation_where_the_streams_are_not_compared() {
    let desk = Desk::new();
    let (ended, observation) = desk.observed(&driver());
    assert!(
        ended.code == 0 && !observation.is_empty(),
        "{:?}",
        ended.err
    );
    let mut args: Vec<OsString> = vec!["lines".into(), "--workload".into()];
    args.extend([
        desk.path("workload.json").into(),
        "--samples".into(),
        desk.path("samples.jsonl").into(),
        SUSTAINED.into(),
        WIDE.into(),
    ]);
    let entry = |out: Option<PathBuf>, err: PathBuf| {
        let args = args.clone();
        let apart = std::thread::spawn(move || {
            own_descriptors();
            let opened = |path: &Path| File::options().write(true).open(path);
            let under = opened(&err).expect("the file opens");
            set_under(libc::STDERR_FILENO, under.as_raw_fd());
            match &out {
                Some(out) => {
                    let under = opened(out).expect("the file opens");
                    set_under(libc::STDOUT_FILENO, under.as_raw_fd());
                }
                None => given_up(libc::STDOUT_FILENO),
            }
            entered(&args, || Ok(()))
        });
        apart.join().expect("the thread ends")
    };
    let read = |path: &Path| fs::read_to_string(path).expect("the file reads");
    let notes = text(&ended.err);

    let alone = log(&desk, "alone");
    let closed = io::Error::from_raw_os_error(libc::EBADF);
    let unwritten = format!("measure-pair: the lines are not written whole: {closed}\n");
    assert_eq!(entry(None, alone.clone()), 3);
    assert_eq!(read(&alone), format!("{notes}{unwritten}"));

    let (lines, beside) = (log(&desk, "lines"), log(&desk, "beside"));
    assert_eq!(entry(Some(lines.clone()), beside.clone()), 0);
    assert_eq!(read(&lines), ended.out);
    assert_eq!(read(&beside), format!("{notes}{}", text(&observation)));
}

/// Lines that are not written whole are told on standard error also where the two streams
/// were not compared, and that note is written where standard error's own offset stands: the
/// limit that the usage text names. The case's thread holds a descriptor table of its own,
/// with one file under standard error and standard output closed at the comparison, which so
/// fails; it then sets the same file under standard output by a second open, so the two
/// streams are one regular file under an offset each that the command could not compare. The
/// lines are written from the file's start through a duplicate of standard output's number,
/// and their sync fails: the status is 3, and the note stands at the file's start, over the
/// lines' first bytes, with the rest of the lines behind it.
///
/// The case rejects a command that writes no note where the streams were not compared,
/// which leaves a run whose lines standard output refused with no word on standard error,
/// and one that keeps the ending's status there.
#[test]
fn a_note_of_lines_not_written_whole_stands_at_standard_error_s_own_offset_where_not_compared() {
    let desk = Desk::new();
    let log = log(&desk, "log");
    let both = log.clone();
    let lines = "MEASURE {\"name\": \"a row of the kind\", \"value\": 1}\n".repeat(4);
    let ended = Ended {
        code: 0,
        out: lines.clone(),
        err: Vec::new(),
    };
    let apart = std::thread::spawn(move || {
        own_descriptors();
        let opened = || File::options().write(true).open(&both);
        let under = opened().expect("the file opens");
        set_under(libc::STDERR_FILENO, under.as_raw_fd());
        given_up(libc::STDOUT_FILENO);
        let mut err = Behind::new(io::stderr());
        let under = opened().expect("the file opens");
        set_under(libc::STDOUT_FILENO, under.as_raw_fd());
        let out = || duplicate(libc::STDOUT_FILENO).map(File::from);
        let unsynced = |_: &File| Err(io::Error::other("no sync"));
        let close = crate::fixtures::close;
        let code = written(&ended, &[], &mut err, out, unsynced, close);
        (err.compared(), code)
    });
    let found = apart.join().expect("the thread ends");
    assert_eq!(found, (false, 3));
    let note = "measure-pair: the lines are not written whole: no sync\n";
    assert!(note.len() < lines.len(), "the lines reach past the note");
    let kept = fs::read_to_string(&log).expect("the file reads");
    assert_eq!(kept, format!("{note}{}", &lines[note.len()..]));
}

/// A record's path whose directory does not exist is refused with the system's text of the
/// directory's open; an empty path is refused with the same words, which the publication
/// gives it ahead of any open; a path that names a directory, one that ends in a slash or
/// whose last name is `.` or `..`, is refused as one. None leaves an entry. A name that ends
/// in a dot
/// and a name that begins with one are names of files, and each is published.
///
/// The case rejects a publication that takes the last name of a path behind a slash or a
/// `.` as the record's name, and one that refuses a path by its last byte.
#[test]
fn a_record_path_that_names_no_file_of_a_directory_that_opens_is_refused() {
    let desk = Desk::new();
    let whole = |file: &mut dyn Write| file.write_all(b"{}\n");
    let absent = io::Error::from_raw_os_error(libc::ENOENT);
    let unopened = format!("the record is not written: {absent}");
    for path in [desk.path("absent/record.json"), PathBuf::new()] {
        let absent = created(&path, whole, File::sync_all, linked);
        let absent = absent.expect_err("the path names no directory that opens");
        assert!(absent.ends_with(&unopened), "{path:?}: {absent}");
    }
    let ended = [
        "record.json/",
        "record.json/.",
        "record.json/./",
        ".",
        "..",
        "record.json/..",
    ];
    let ended = ended.into_iter().map(|name| desk.path(name));
    for path in ended.chain([".", ".."].map(PathBuf::from)) {
        let refused = created(&path, whole, File::sync_all, linked);
        let refused = refused.expect_err("the path names a directory");
        let directory = "the record is not written: is a directory";
        assert!(refused.ends_with(directory), "{path:?}: {refused}");
    }
    let entry = fs::symlink_metadata(desk.path("record.json")).expect_err("no entry is made");
    assert_eq!(entry.kind(), io::ErrorKind::NotFound, "{entry}");
    for name in ["record.", ".record.json"] {
        let path = desk.path(name);
        created(&path, whole, File::sync_all, linked).expect("the path names a file");
        let record = fs::read_to_string(&path).expect("the record stands");
        assert_eq!(record, "{}\n", "{name}");
    }
}

/// A record's path is held as it is given to the system's bound for a path, `PATH_MAX` bytes
/// with the ending NUL counted, though its directory and its last name go to the system
/// apart and each fits. A path of one byte fewer than `PATH_MAX`, built of short names, is
/// published and reads back through the path as given; a path of `PATH_MAX` bytes is refused
/// with the system's words for a name too long and leaves no entry.
///
/// The case rejects a publication that holds the directory and the name to the bound apart,
/// which publishes a record at a path that no reader can open as it was given.
#[test]
fn a_record_path_of_the_system_s_bound_for_a_path_is_refused() {
    let desk = Desk::new();
    let whole = |file: &mut dyn Write| file.write_all(b"{}\n");
    let bound = usize::try_from(libc::PATH_MAX).expect("the bound is a count");
    let sized = |bytes: usize, name: &str| {
        let mut path = desk.path(name).into_os_string().into_vec();
        let fill = bytes - path.len();
        let filler = "./".repeat(fill / 2) + &"/".repeat(fill % 2);
        let at = path.len() - name.len();
        path.splice(at..at, filler.bytes());
        assert_eq!(path.len(), bytes, "{name}");
        PathBuf::from(OsString::from_vec(path))
    };
    let taken = sized(bound - 1, "taken.json");
    assert_eq!(created(&taken, whole, File::sync_all, linked), Ok(()));
    let record = fs::read_to_string(&taken).expect("the record reads by its path");
    assert_eq!(record, "{}\n");
    let past = sized(bound, "past.json");
    let refused = created(&past, whole, File::sync_all, linked);
    let refused = refused.expect_err("the path passes the bound");
    let too_long = io::Error::from_raw_os_error(libc::ENAMETOOLONG);
    let long = format!("the record is not written: {too_long}");
    assert!(refused.ends_with(&long), "{refused}");
    let entry = fs::symlink_metadata(desk.path("past.json")).expect_err("no entry is made");
    assert_eq!(entry.kind(), io::ErrorKind::NotFound, "{entry}");
}

/// Standard error on the one file behind both of a run's streams: it appends bytes until the
/// file holds its room of them and refuses every write behind that, as a file at its size
/// limit does. The lines reach the file through a descriptor of their own, which the command
/// syncs and closes and which is held to no room here: a line written behind a byte of the
/// observation shows in the file's text.
struct Shared(File, u64);

impl Write for Shared {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let room = self.1.saturating_sub(self.0.metadata()?.len());
        let taken = bytes.len().min(usize::try_from(room).unwrap_or(usize::MAX));
        if taken == 0 && !bytes.is_empty() {
            return Err(io::Error::other("no room"));
        }
        self.0.write(bytes.get(..taken).unwrap_or_default())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The command writes a driver's file's notes, then its lines, then the observation: standard
/// error holds the notes and behind them the observation's lines, each once, and standard
/// output the lines. Where one file of a bounded size stands behind both streams and has room
/// for the notes and the lines alone, the lines stand whole and the exit status is the
/// run's: no byte of the observation takes their room. An ending that holds no text for
/// standard output, as a targets file that holds none of the run's rows gives, asks for no
/// file, and standard error holds its notes and the observation behind them.
///
/// The case rejects a command that writes the observation ahead of the lines, one that
/// writes no observation or writes it ahead of the notes, and one that writes it beside
/// lines alone.
#[test]
fn the_observation_is_written_behind_the_notes_and_behind_the_lines() {
    let desk = Desk::new();
    let (mut ended, observed) = desk.observed(&driver());
    ended.err.push("measure-pair: a note".to_owned());
    let lined = |lines: &[String]| -> String {
        let lines = lines.iter().map(|line| format!("{line}\n"));
        lines.collect()
    };
    let (notes, reading) = (lined(&ended.err), lined(&observed));
    assert!(!reading.is_empty() && !ended.out.is_empty());

    let close = crate::fixtures::close;
    let lines = desk.path("lines");
    let mut err = Vec::new();
    let out = || File::create(&lines);
    let code = written(&ended, &observed, &mut err, out, File::sync_data, close);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the stream is UTF-8");
    let out = fs::read(&lines).expect("the file of the lines reads");
    assert_eq!(
        (code, text(err), text(out)),
        (0, format!("{notes}{reading}"), ended.out.clone())
    );

    let bare = Ended {
        code: 0,
        out: String::new(),
        err: ended.err.clone(),
    };
    let mut err = Vec::new();
    let unasked = || -> io::Result<File> { panic!("no file is asked for") };
    let code = written(&bare, &observed, &mut err, unasked, File::sync_data, close);
    assert_eq!((code, text(err)), (0, format!("{notes}{reading}")));

    let room = (notes.len() + ended.out.len()) as u64;
    let both = desk.path("both");
    let appending = || File::options().append(true).create(true).open(&both);
    let mut err = Shared(appending().expect("the one file opens"), room);
    let code = written(
        &ended,
        &observed,
        &mut err,
        appending,
        File::sync_data,
        close,
    );
    let held = fs::read(&both).expect("the one file reads");
    assert_eq!(
        (code, text(held)),
        (0, format!("{notes}{}", ended.out)),
        "the lines stand whole"
    );
}

/// The plan that `measure-drive plan` prints for [`WORKLOAD`] and the run `fixture`, the name
/// the fixture's header states: the workload file's sizes, concurrency and spans, written out
/// here by hand, and the SHA-256 of its bytes.
fn plan() -> String {
    let digest = sha256(WORKLOAD);
    format!(
        "run fixture\nobject_bytes 8192 15743 241011 8076\nmetadata_bytes 48 48 48 0\n\
         concurrency 4\nsteady_s 8\nsaturation_s 1\nworkload_sha256 {digest}\n"
    )
}

/// The plan as made is held: with `--plan` the command gives the fixture's lines and notes,
/// and its record is the record it writes without the word with one member more, the
/// SHA-256 of the plan file's bytes as `plan_sha256`, behind `samples_sha256`. The record
/// written without the word holds no such member, which states that no plan was held.
///
/// The case rejects a record that names a plan's digest where none was given, and one that
/// stays silent where a plan was held.
#[test]
fn a_plan_as_made_is_held_and_the_record_names_its_digest() {
    let desk = Desk::new();
    let driver = driver();
    let plan = desk.put("plan.txt", &plan());
    let (plain, silent) = recorded(&desk, &driver, "silent.json");
    let record = desk.path("held.json");
    let paths = [&plan, &record].map(|path| path.to_str().expect("UTF-8"));
    let ended = desk.lines(&driver, &["--plan", paths[0], "--record", paths[1]]);
    assert_eq!(ended, plain, "the plan moves no line and no note");
    let held = fs::read_to_string(&record).expect("the record stands");
    let held = json::parse_unique(&held).expect("the record is JSON with no key twice");
    let (Value::Object(held), Value::Object(silent)) = (held, silent) else {
        panic!("a record is no object");
    };
    assert_eq!(silent.get("plan_sha256"), None, "no plan was held");
    let mut expected = json::Object::new();
    for (key, value) in silent.iter() {
        expected.insert(key.clone(), value.clone());
        if *key == "samples_sha256" {
            let digest = format!("\"{}\"", sha256(self::plan()));
            expected.insert("plan_sha256", json::parse(&digest).expect("a JSON text"));
        }
    }
    assert_eq!(held, expected, "the record under --plan");
}

/// The plan's two spans are the workload file's `steady_s` and `saturation_s` and no other
/// member of it. On a workload file that states 9 and 2 for them, values no other workload
/// of these cases holds, and whose `restart_span_s`, `refill_cap_s` and `volume_gib`
/// differ from both, the plan that states the file's `steady_s` and `saturation_s` is held,
/// and a plan that states the restart span as `steady_s`, or the refill cap as
/// `saturation_s`, is refused by that line. Each edit of the workload file and of the plan
/// is held to have changed its text.
///
/// The case rejects a command that builds a span of the plan from another duration of the
/// workload file, and one that states the two spans as the fixture's own.
#[test]
fn a_plan_s_spans_are_the_workload_file_s_steady_and_saturation_spans() {
    let desk = Desk::new();
    let edited = |text: String, from: &str, to: &str| {
        assert_eq!(text.matches(from).count(), 1, "{from} stands once");
        text.replace(from, to)
    };
    let mut apart = WORKLOAD.to_owned();
    for (from, to) in [
        ("\"steady_s\": 8", "\"steady_s\": 9"),
        ("\"saturation_s\": 1", "\"saturation_s\": 2"),
        ("\"restart_span_s\": 8", "\"restart_span_s\": 7"),
        ("\"refill_cap_s\": 1", "\"refill_cap_s\": 3"),
        ("\"volume_gib\": 1", "\"volume_gib\": 5"),
    ] {
        apart = edited(apart, from, to);
    }
    desk.put("workload.json", &apart);
    let workload = Workload::read(apart.as_bytes()).expect("the workload reads");
    let driver = driver_for(&workload, SEED);
    let mut made = edited(plan(), &sha256(WORKLOAD), &sha256(&apart));
    for (from, to) in [
        ("steady_s 8\n", "steady_s 9\n"),
        ("saturation_s 1\n", "saturation_s 2\n"),
    ] {
        made = edited(made, from, to);
    }
    let held = |text: &str| {
        let plan = desk.put("plan.txt", text);
        desk.lines(&driver, &["--plan", plan.to_str().expect("UTF-8")])
    };
    let ended = held(&made);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    for (name, from, to) in [("steady_s", "9", "7"), ("saturation_s", "2", "3")] {
        let (stated, other) = (format!("{name} {from}\n"), format!("{name} {to}\n"));
        let ended = held(&edited(made.clone(), &stated, &other));
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
        let refusal = format!(
            "the plan's line {name} is \"{name} {to}\", and the workload file yields \"{name} \
             {from}\" for the run \"fixture\""
        );
        assert!(ended.err[0].ends_with(&refusal), "{:?}", ended.err);
    }
}

/// A plan that differs from the plan the workload file's bytes yield for the header's run is
/// refused by its path, at exit 1 with no line, and the refusal names the first line that
/// differs with both texts of it: each of the seven lines edited alone, the digest's line
/// among them, so a plan edited behind its making is refused under its true digest; of two
/// edited lines the first; a plan short of its last line; one whose last line ends with no
/// line feed; and one with a line behind the seventh. A line of the file of 1,024 bytes is
/// shown in the refusal, and one of 1,025 bytes is named as longer than 1,024 bytes and not
/// shown, alike where the line holds letters of one byte and of two.
/// Each is refused alike with `--record` and without it, and a refused plan creates
/// no record. A plan's path that holds no entry is refused by that path and creates no
/// record. A
/// header's run for which the workload file yields no plan is refused with the reason: a run
/// outside the form of a plan's run, and a run that begins with two hyphens, which
/// `measure-drive plan` takes as no value of `--run`, beside a plan file that states that
/// run; the second creates no record, and its samples file reads without `--plan`.
/// `--plan` beside the hit gate's file is refused, since its cell runs no plan.
///
/// The case rejects a command that holds a plan to its digest line alone, one that names
/// the last line that differs, one that shows a line of any length, one that compares a
/// plan's bytes only where a record is asked for, one that reads a missing plan file as
/// no plan, and one that holds a plan of a run that its producer refuses.
#[test]
fn a_plan_that_differs_from_the_workload_file_s_is_refused_by_its_first_such_line() {
    let desk = Desk::new();
    let driver = driver();
    let made = plan();
    let digest = sha256(WORKLOAD);
    let turned = if digest.ends_with('0') { "1" } else { "0" };
    let other = format!("{}{turned}", &digest[..63]);
    let differs = |name: &str, found: &str, yielded: &str| {
        format!(
            "the plan's line {name} {found}, and the workload file yields {yielded:?} for the \
             run \"fixture\""
        )
    };
    let edited = |name: &str, from: &str, to: &str| {
        let (from, to) = (format!("{name} {from}\n"), format!("{name} {to}"));
        assert_eq!(made.matches(&from).count(), 1, "{from} stands once");
        let refusal = differs(name, &format!("is {to:?}"), from.trim_end());
        (made.replace(&from, &format!("{to}\n")), refusal)
    };
    let sizes = "8192 15743 241011 8076";
    let both = edited("concurrency", "4", "5");
    let both = (
        both.0.replace("saturation_s 1\n", "saturation_s 2\n"),
        both.1,
    );
    let last = format!("workload_sha256 {digest}");
    let short = made
        .strip_suffix(&format!("{last}\n"))
        .expect("the last line");
    let unended = made.strip_suffix('\n').expect("a line feed");
    let (longest, longer) = ("f".repeat(1_020), "f".repeat(1_021));
    let longer = made.replace("run fixture\n", &format!("run {longer}\n"));
    // The bound counts bytes: 510 letters of two bytes each fill the same 1,020 bytes.
    let wide = "\u{e9}".repeat(510);
    let wider = made.replace("run fixture\n", &format!("run {wide}f\n"));
    for (text, refusal) in [
        edited("run", "fixture", "other"),
        edited("run", "fixture", &longest),
        (
            longer,
            differs("run", "is longer than 1024 bytes", "run fixture"),
        ),
        edited("run", "fixture", &wide),
        (
            wider,
            differs("run", "is longer than 1024 bytes", "run fixture"),
        ),
        edited("object_bytes", sizes, "8192 15743 241011 8077"),
        edited("metadata_bytes", "48 48 48 0", "48 48 48 1"),
        edited("concurrency", "4", "5"),
        edited("steady_s", "8", "9"),
        edited("saturation_s", "1", "2"),
        edited("workload_sha256", &digest, &other),
        both,
        (
            short.to_owned(),
            differs("workload_sha256", "is absent", &last),
        ),
        (
            unended.to_owned(),
            differs("workload_sha256", "ends with no line feed", &last),
        ),
        (
            format!("{made}concurrency 4\n"),
            "the plan holds bytes behind its seventh line".to_owned(),
        ),
    ] {
        let plan = desk.put("plan.txt", &text);
        let record = desk.path("record.json");
        let paths = [&plan, &record].map(|path| path.to_str().expect("UTF-8"));
        let ended = desk.lines(&driver, &["--plan", paths[0], "--record", paths[1]]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{refusal}");
        let named = format!("measure-pair: {plan:?}: {refusal}");
        assert_eq!(ended.err, [named], "{text}");
        let entry = fs::symlink_metadata(&record).expect_err("a refused plan creates no record");
        assert_eq!(entry.kind(), io::ErrorKind::NotFound, "{entry}");
        let alone = desk.lines(&driver, &["--plan", paths[0]]);
        assert_eq!(alone, ended, "the plan is held with no record asked for");
    }

    let absent = desk.path("no-plan.txt");
    let record = desk.path("record.json");
    let paths = [&absent, &record].map(|path| path.to_str().expect("UTF-8"));
    let ended = desk.lines(&driver, &["--plan", paths[0], "--record", paths[1]]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    let named = format!("measure-pair: {absent:?}: ");
    assert!(ended.err[0].starts_with(&named), "{:?}", ended.err);
    let entry = fs::symlink_metadata(&record).expect_err("an unread plan creates no record");
    assert_eq!(entry.kind(), io::ErrorKind::NotFound, "{entry}");

    let plan = desk.put("plan.txt", &made);
    let plan = ["--plan", plan.to_str().expect("UTF-8")];
    let mut spaced = driver.clone();
    spaced[0] = driver[0].replace("\"run\":\"fixture\"", "\"run\":\"a run\"");
    assert_ne!(spaced[0], driver[0]);
    let ended = desk.lines(&spaced, &plan);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    let unplanned = "the workload file yields no plan for the run \"a run\": run is not 1 to 64 \
                     bytes of lower-case letters, digits and hyphens";
    assert!(ended.err[0].ends_with(unplanned), "{:?}", ended.err);

    let hyphened = desk.put(
        "hyphened.txt",
        &made.replace("run fixture\n", "run --fixture\n"),
    );
    let paths = [&hyphened, &record].map(|path| path.to_str().expect("UTF-8"));
    let mut worded = driver.clone();
    worded[0] = driver[0].replace("\"run\":\"fixture\"", "\"run\":\"--fixture\"");
    assert_ne!(worded[0], driver[0]);
    let ended = desk.lines(&worded, &["--plan", paths[0], "--record", paths[1]]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    let unworded = format!(
        "measure-pair: {hyphened:?}: the workload file yields no plan for the run \
         \"--fixture\": measure-drive plan takes no such run: \"--run\" takes a value"
    );
    assert_eq!(ended.err, [unworded]);
    let entry = fs::symlink_metadata(&record).expect_err("such a run creates no record");
    assert_eq!(entry.kind(), io::ErrorKind::NotFound, "{entry}");
    let alone = desk.lines(&worded, &[]);
    assert_eq!(
        alone.code, 0,
        "without --plan the file reads: {:?}",
        alone.err
    );
    let ended = desk.lines(&gate(), &plan);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    let beside = "--plan stands beside the hit gate's file, whose cell runs no plan";
    assert!(ended.err[0].ends_with(beside), "{:?}", ended.err);
}

/// A command line outside the usage exits 2 with the usage, which names `--samples-sha256`
/// with its value among the command's words, and prints no line; no line of the usage's text
/// opens with the words that open a line of the observation. A value of
/// `--samples-sha256` is outside it unless it is 64 lowercase hexadecimal digits: an empty
/// value, 63 digits, 65 digits, upper case, a letter past `f`, the digits behind `0x` or
/// `sha256:`, ahead of a line feed or behind a blank, and bytes that are no UTF-8. A missing
/// `--workload` or `--samples` is named ahead of such a value.
#[test]
fn a_command_line_outside_the_usage_exits_2() {
    fn stated(value: &str) -> Vec<&str> {
        let words = ["lines", "--workload", "w", "--samples", "s"];
        [&words[..], &["--samples-sha256", value]].concat()
    }
    let digest = "0123456789abcdef".repeat(4);
    let outside = "--samples-sha256 takes 64 lowercase hexadecimal digits";
    for (words, reason) in [
        (&[][..], "the word is missing"),
        (&["judge"], "unknown word"),
        (&["lines", "--samples", "s"], "--workload is missing"),
        (&["lines", "--workload", "w"], "--samples is missing"),
        (&["lines", "--class", "noise"], "unknown argument"),
        (
            &["lines", "--member", "burst"],
            "--member takes NAME=NUMBER",
        ),
        (
            &["lines", "--member", "burst=1.5"],
            "--member takes NAME=NUMBER",
        ),
        (&["lines", "--member", "=1"], "--member takes NAME=NUMBER"),
        (&["lines", "--member"], "--member takes NAME=NUMBER"),
        (&["lines", "--member", "a="], "--member takes NAME=NUMBER"),
        (&["lines", "--member", "a=+5"], "--member takes NAME=NUMBER"),
        (
            &["lines", "--member", "a=18446744073709551616"],
            "--member takes NAME=NUMBER",
        ),
        (
            &["lines", "--member", "a=1", "--member", "a=2"],
            "--member names \"a\" twice",
        ),
        (
            &["lines", "--samples-sha256"],
            "\"--samples-sha256\" takes a value",
        ),
        (
            &[
                "lines",
                "--samples-sha256",
                &digest,
                "--samples-sha256",
                &digest,
            ],
            "\"--samples-sha256\" repeats",
        ),
        (&["lines", "--samples-sha256", ""], "--workload is missing"),
        (&["lines", "--plan"], "\"--plan\" takes a value"),
        (
            &["lines", "--plan", "p", "--plan", "p"],
            "\"--plan\" repeats",
        ),
        (
            &["lines", "--workload", "w", "--samples-sha256", ""],
            "--samples is missing",
        ),
        (&stated(""), outside),
        (&stated(&digest[1..]), outside),
        (&stated(&format!("{digest}0")), outside),
        (&stated(&digest.to_uppercase()), outside),
        (&stated(&digest.replace('f', "g")), outside),
        (&stated(&format!("0x{digest}")), outside),
        (&stated(&format!("sha256:{digest}")), outside),
        (&stated(&format!("{digest}\n")), outside),
        (&stated(&format!(" {digest}")), outside),
    ] {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        let ended = ended(&args);
        assert_eq!((ended.code, ended.out.as_str()), (2, ""), "{words:?}");
        assert!(ended.err[0].contains(reason), "{words:?}: {:?}", ended.err);
        assert!(
            ended.err[0].contains("usage: measure-pair lines"),
            "{words:?}"
        );
        let named = ended.err[0].contains("[--samples-sha256 DIGEST]");
        assert!(named, "{words:?}: {:?}", ended.err);
        let named = ended.err[0].contains("[--plan FILE]");
        assert!(named, "{words:?}: {:?}", ended.err);
        let prefixed = |line: &str| line.starts_with("measure-pair: observed:");
        let observed = ended.err[0].lines().any(prefixed);
        assert!(
            !observed,
            "no line of a usage fault opens as the observation"
        );
    }
    let mut args: Vec<OsString> = stated("").into_iter().map(OsString::from).collect();
    args.pop();
    args.push(OsString::from_vec(vec![0xff; 64]));
    let ended = ended(&args);
    assert_eq!((ended.code, ended.out.as_str()), (2, ""), "{args:?}");
    assert!(ended.err[0].contains(outside), "{:?}", ended.err);
}

/// A samples file whose first line names neither form prints no line and exits 1, as an absent
/// workload file does, and as an absent samples file does beside a workload file that reads,
/// with the unread file's path in the refusal.
#[test]
fn a_first_line_of_neither_form_prints_no_line() {
    let desk = Desk::new();
    let driver = driver();
    for (first, reason) in [
        (
            gate()[0].replace("\"rate\"", "\"pace\""),
            "line 1 is no header of a samples form",
        ),
        (
            driver[0].replace("\"form\":2", "\"form\":1"),
            "line 1 is no header of a samples form",
        ),
        (driver[2].clone(), "line 1 is no JSON object"),
        (" ".repeat(65_537), "line 1 is longer than 65536 bytes"),
        // Three spellings of the hit gate's header that the command's first reading refuses
        // and the hit gate judge's own parse takes: a byte order mark ahead of the object, a
        // member that stands twice, and a whole number above 2^64 - 1. The judge's binder
        // takes a header in the first two and refuses the third as a malformed field.
        (format!("\u{feff}{}", gate()[0]), "line 1 is no JSON object"),
        (
            gate()[0].replace("\"slots\":2", "\"slots\":2,\"slots\":2"),
            "line 1 is no JSON object",
        ),
        (
            gate()[0].replace(
                "\"started_unix_ms\":1700000000000",
                "\"started_unix_ms\":18446744073709551616",
            ),
            "line 1 is no JSON object",
        ),
    ] {
        let mut lines = driver.clone();
        lines[0] = first;
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{reason}");
        assert!(ended.err[0].ends_with(reason), "{:?}", ended.err);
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
    assert!(ended.err[0].contains("absent.json\""), "{:?}", ended.err);
    let mut args: Vec<OsString> = vec!["lines".into(), "--workload".into()];
    args.extend([
        desk.path("workload.json").into(),
        "--samples".into(),
        desk.path("absent.jsonl").into(),
    ]);
    let ended = super::super::fixtures::ended(&args);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    assert!(ended.err[0].contains("absent.jsonl\""), "{:?}", ended.err);
    assert!(!ended.err[0].contains("line 1"), "{:?}", ended.err);
}

/// A header of form 2 reaches the form's reader through the command's reading of line 1. With
/// blanks between its tokens alone the lines and the notes are the compact fixture's; with a
/// carriage return behind it the file is refused at line 1 and prints no line.
#[test]
fn a_padded_header_of_form_2_is_read_by_the_form_s_reader() {
    let desk = Desk::new();
    let driver = driver();
    let compact = desk.lines(&driver, &[]);
    assert_eq!(compact.code, 0, "{:?}", compact.err);
    let mut spaced = driver.clone();
    spaced[0] = spaced[0].replace(",\"", ", \"").replace("\":", "\": ");
    assert_ne!(spaced[0], driver[0]);
    assert_eq!(desk.lines(&spaced, &[]), compact);
    let mut returned = driver.clone();
    returned[0].push('\r');
    let ended = desk.lines(&returned, &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    let refusal = "line 1: holds white space around its value";
    assert!(ended.err[0].ends_with(refusal), "{:?}", ended.err);
}

/// The 4,096-byte row limit counts all bytes before the line feed, including blanks between
/// members.
#[test]
fn a_driver_s_row_at_its_bound_is_read_and_a_byte_past_it_is_refused() {
    let desk = Desk::new();
    let driver = driver();
    let compact = desk.lines(&driver, &[]);
    assert_eq!(compact.code, 0, "{:?}", compact.err);
    let row = rows(&driver, "load").start;
    let padded = |bytes: usize| {
        let mut lines = driver.clone();
        let blanks = " ".repeat(bytes - driver[row].len());
        lines[row] = driver[row].replacen(',', &format!(",{blanks}"), 1);
        assert_eq!(lines[row].len(), bytes);
        lines
    };
    assert_eq!(desk.lines(&padded(4_096), &[]), compact);
    let refusal = format!("line {}: is longer than 4096 bytes", row + 1);
    refused(&desk, &padded(4_097), &refusal);
}

/// A load phase that spans no time gives the note of `fill-throughput` and the six other lines,
/// and its rate, its mean in flight and its held share in the record are `null`: every load row of the fixture intended, started and
/// ended at the phase's begin, where requests of no length at one stamp count as one in flight,
/// and the phase closed at that stamp.
#[test]
fn a_load_phase_of_no_span_gives_a_note_and_a_null_rate() {
    let desk = Desk::new();
    let mut driver = driver();
    let load = rows(&driver, "load");
    for at in load.clone() {
        let stamped = [0, 1, 2, 8].into_iter();
        driver[at] = stamped.fold(driver[at].clone(), |row, place| with(&row, place, 0));
    }
    driver[load.end] = counted(&driver[load.end], "end_us", |_| 0);
    let (ended, record) = recorded(&desk, &driver, "record.json");
    assert_eq!(targets(&ended.out), kind_rows(&ROWS[..6]));
    let note = "measure-pair: fill-throughput: phase load spans no time".to_owned();
    assert!(ended.err.contains(&note), "{:?}", ended.err);
    let rates = r#"{"load": null, "saturation": 392}"#;
    assert_eq!(held(&record, &["rates"]), rates);
    let means = r#"{"load": null, "saturation": 3.88}"#;
    assert_eq!(held(&record, &["in_flight_mean"]), means);
    // A phase of no span has no figure ahead of its cap either, and never a figure of 0.
    assert_eq!(held(&record, &["throughput", "load", "uncapped"]), "null");
    let shares = r#"{"load": null, "saturation": 0.0}"#;
    assert_eq!(held(&record, &["held_share"]), shares);
}
