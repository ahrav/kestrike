use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use crate::gameday::constants::{ATTEMPTS_MAX, FILE_LIMIT};
use crate::gameday::evidence::read_evidence_with;
use crate::gameday::test_support::{
    Edit, Fixture, Judging, OUTSIDE_REASONS, Plant, Stale, aborted, at, blocked_catalog,
    clock_error, collected, control, detail, entry, field, field_mut, flood, gd2, guardrail, held,
    int, list_mut, names, object, origin_rows, planted, profiles, receipt, restored, result,
    results, reviewed, strings, text, tree, unenrolled, update, value, within_deadline,
    witness_rows,
};
use crate::gameday::{
    Decimal, Evidence, FleetBounds, ReadError, Refusal, VERSION_FIELDS, decode, exact, finite,
    judge, load_evidence, must_be_sealed, read_evidence, read_file,
};
use crate::json::{Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::text::Text;

type ValueEdit = Box<dyn Fn(&mut Value)>;

const SEAL: &str = "injection/collected.json";

const ZEROS: &str = "\"0000000000000000000000000000000000000000000000000000000000000000\"";

fn bounds() -> FleetBounds {
    FleetBounds::new(&tree(), FILE_LIMIT).expect("the top holds no NUL")
}

fn load(files: &BTreeMap<Text, Vec<u8>>) -> Result<Evidence, Refusal> {
    load_evidence(files, &bounds())
}

fn load_refusal(files: &BTreeMap<Text, Vec<u8>>, row: &str) -> String {
    match load(files) {
        Ok(_) => panic!("{row}: the loader takes the files"),
        Err(refusal) => refusal.to_string(),
    }
}

fn read_refusal(outcome: Result<Evidence, ReadError>, row: &str) -> String {
    match outcome {
        Err(ReadError::Refused(refusal)) => refusal.to_string(),
        Err(other) => panic!("{row}: {other:?}"),
        Ok(_) => panic!("{row}: the reader takes the directory"),
    }
}

fn assert_holds(refusal: &str, words: &str) {
    assert!(refusal.contains(words), "{refusal} holds {words}");
}

fn appended(rel: &str, tail: &[u8]) -> BTreeMap<Text, Vec<u8>> {
    let mut files = Fixture::held().bytes();
    files
        .get_mut(&Text::from(rel))
        .unwrap_or_else(|| panic!("{rel} stands"))
        .extend_from_slice(tail);
    files
}

fn float(at: f64) -> Value {
    Value::Float(at)
}

fn row(members: &[(&str, Value)]) -> Value {
    let mut row = Value::Object(Object::new());
    update(&mut row, members);
    row
}

fn sha(bytes: &[u8]) -> Value {
    text(&hexdigest(bytes))
}

#[test]
fn malformed_bytes_are_refused() {
    let past = format!("{{\"time\": {}, \"key\": \"k\"}}\n", (1_u64 << 53) + 1);
    let mut object_less = Fixture::held().bytes();
    object_less.insert(Text::from("package.json"), b"[]\n".to_vec());
    let rows: [(BTreeMap<Text, Vec<u8>>, &str); 9] = [
        (
            appended("origin.jsonl", b"{\"time\": 1, \"key\": \"k\""),
            "no newline",
        ),
        (
            appended("origin.jsonl", b"\n"),
            "origin.jsonl line 28 is not strict JSON",
        ),
        (
            appended(
                "origin.jsonl",
                b"{\"time\": 1, \"key\": \"k\", \"key\": \"j\"}\n",
            ),
            "repeats a key",
        ),
        (
            appended("origin.jsonl", b"{\"time\": NaN, \"key\": \"k\"}\n"),
            "not strict JSON",
        ),
        (
            appended("origin.jsonl", b"{\"time\": 1e400, \"key\": \"k\"}\n"),
            "beyond a double's range",
        ),
        (
            appended("origin.jsonl", b"{\"time\": true, \"key\": \"k\"}\n"),
            "no time of the layout",
        ),
        (
            appended("origin.jsonl", past.as_bytes()),
            "no time of the layout",
        ),
        (appended("witness.jsonl", b"\xff\n"), "not UTF-8"),
        (object_less, "package.json is no object"),
    ];
    for (files, words) in &rows {
        eprintln!("row: {words:?}");
        assert_holds(&load_refusal(files, words), words);
    }
}

fn assert_exact(literal: &str, power: u32, whole: u64) {
    let decoded = decode(literal, &Text::from("a number")).expect("the literal decodes");
    let exact = exact(&decoded).expect("the literal is a finite number");
    let scale = Decimal::from_integer(&Integer::from(10_u64.pow(power)));
    let scaled = exact.product(&scale);
    assert_eq!(
        scaled,
        Decimal::from_integer(&Integer::from(whole)),
        "{literal}"
    );
}

#[test]
fn numbers_decode_to_their_literal_value_or_are_refused() {
    let nines = format!("{{\"time\": {}, \"key\": \"k\"}}\n", "9".repeat(400));
    let refused: [(&str, &str); 4] = [
        (
            "{\"time\": 140.00000000000001, \"key\": \"k\"}\n",
            "more digits than a double carries",
        ),
        (
            "{\"time\": 9007199254740993.0, \"key\": \"k\"}\n",
            "more digits than a double carries",
        ),
        (
            "{\"time\": 0.10000000000000001, \"key\": \"k\"}\n",
            "more digits than a double carries",
        ),
        (&nines, "no time of the layout"),
    ];
    for (line, words) in refused {
        eprintln!("row: {line:?}");
        let refusal = load_refusal(&appended("origin.jsonl", line.as_bytes()), line);
        assert_holds(&refusal, words);
        assert_holds(&refusal, "origin.jsonl line");
    }
    for (literal, power, whole) in [
        ("0.1", 1, 1),
        ("100.15", 2, 10_015),
        ("1.5e2", 0, 150),
        ("9007199254740992.0", 0, 9_007_199_254_740_992),
    ] {
        assert_exact(literal, power, whole);
    }
    let googol = format!("1{}", "0".repeat(400));
    assert!(!finite(&value(&googol)));
    assert!(finite(&Value::Integer(Integer::from(1_u64 << 53))));
}

#[test]
fn a_file_above_the_size_limit_is_refused() {
    let path = tree().join("scripts/gameday-fixtures/held/origin.jsonl");
    let size = fs::metadata(&path).expect("the log stands").len();
    let what = Text::from("the log");
    let data = read_file(&path, None, &what, size, false).expect("the log reads");
    assert_eq!(u64::try_from(data.len()).expect("a length fits"), size);
    match read_file(&path, None, &what, size - 1, false) {
        Err(ReadError::Refused(refusal)) => assert_eq!(
            refusal.to_string(),
            format!("the log holds more than {} bytes", size - 1)
        ),
        other => panic!("the log past the limit is refused, not {other:?}"),
    }
}

fn object_mut(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{other:?} is an object"),
    }
}

fn time_of(row: &Value) -> Value {
    field(row, "time").clone()
}

fn without_row_at(rel: &'static str, stamp: i64) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| fixture.rows(rel).retain(|r| time_of(r) != int(stamp))
}

fn coverage_lines(files: &BTreeMap<Text, Vec<u8>>, rel: &str) -> Value {
    let data = &files[&Text::from("coverage.json")];
    let coverage = value(std::str::from_utf8(data).expect("coverage.json is UTF-8"));
    field(field(&coverage, rel), "lines").clone()
}

#[test]
fn a_collection_shortened_after_the_seal_with_its_count_lowered_is_refused() {
    let judging = Judging::blocked_alone();
    let created = control("no-volume-created");
    let mut fixture = planted(&[&created]);
    let first = judging.assert_disproven(&fixture, &["no-volume-created"], "COMPLETED");
    fixture.refresh();
    fixture.apply(Edit::Keep(Stale::Seal));
    without_row_at("provider.jsonl", 200)(&mut fixture);
    assert_eq!(coverage_lines(&fixture.bytes(), "provider.jsonl"), int(3));
    judging.assert_refused(
        &fixture,
        "provider.jsonl differs from the bytes injection/collected.json seals",
        None,
    );
    let shortened = without_row_at("provider.jsonl", 200);
    let sealed_again = planted(&[&created, &shortened]);
    let again = judging.assert_pair(&sealed_again, "COMPLETED", "HELD");
    let (first, again) = (field(&first, "seal"), field(&again, "seal"));
    assert_eq!((time_of(first), time_of(again)), (int(430), int(430)));
    assert_ne!(field(first, "sha256"), field(again, "sha256"));
    let mut widened = Fixture::with(&[Edit::Set("coverage.json", "origin.jsonl:to", "399")]);
    widened.refresh();
    widened.apply(Edit::Keep(Stale::Seal));
    widened.apply(Edit::Keep(Stale::Coverage));
    widened.apply(Edit::Set("coverage.json", "origin.jsonl:to", "400"));
    judging.assert_refused(
        &widened,
        "coverage.json differs from the bytes injection/collected.json seals",
        None,
    );
    let unsealed = |rel: &'static str| {
        move |seal: &mut Value| {
            object_mut(field_mut(seal, "files")).remove(rel);
        }
    };
    let sealed_too = |rel: &'static str| {
        move |seal: &mut Value| update(field_mut(seal, "files"), &[(rel, value(ZEROS))])
    };
    let seal_at = |seal: &mut Value| update(seal, &[("time", float(399.5))]);
    let listed = |seal: &mut Value| update(seal, &[("files", value("[]"))]);
    let rows: [(ValueEdit, &str); 7] = [
        (
            Box::new(unsealed("witness.jsonl")),
            "injection/collected.json seals no witness.jsonl",
        ),
        (
            Box::new(unsealed("coverage.json")),
            "injection/collected.json seals no coverage.json",
        ),
        (
            Box::new(sealed_too("records/s9.jsonl")),
            "not only the sealeds",
        ),
        (Box::new(sealed_too("package.json")), "not only the sealeds"),
        (Box::new(sealed_too(SEAL)), "not only the sealeds"),
        (Box::new(seal_at), "before the run window's end 400"),
        (Box::new(listed), "files is no object"),
    ];
    for (edit, words) in &rows {
        eprintln!("row: {words:?}");
        let fixture = resealed(&[], &|fixture: &mut Fixture| edit(fixture.file(SEAL)));
        judging.assert_refused(&fixture, words, None);
    }
    let past_the_seal = Fixture::with(&[Edit::Set("coverage.json", "witness.jsonl:to", "431")]);
    judging.assert_refused(&past_the_seal, "to 431, after the seal's time 430", None);
    let at_the_end = Fixture::with(&[Edit::Set(SEAL, "time", "400")]);
    judging.assert_pair(&at_the_end, "COMPLETED", "HELD");
    let to_the_seal = Fixture::with(&[Edit::Set("coverage.json", "witness.jsonl:to", "430")]);
    judging.assert_pair(&to_the_seal, "COMPLETED", "HELD");
}

fn resealed(plants: &[Plant<'_>], after: Plant<'_>) -> Fixture {
    let mut fixture = planted(plants);
    fixture.refresh();
    fixture.apply(Edit::Keep(Stale::Seal));
    fixture.apply(Edit::Keep(Stale::Watch));
    after(&mut fixture);
    fixture
}

fn unaborted(fixture: &mut Fixture) {
    fixture.drop_file("injection/abort.json");
    let restoration = fixture.file("injection/restoration.json");
    update(restoration, &[("reviewed_sha256", Value::Null)]);
}

fn mark(rel: &'static str, key: &'static str, new: Value) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| update(fixture.file(rel), &[(key, new.clone())])
}

fn drop_restoration(fixture: &mut Fixture) {
    fixture.drop_file("injection/restoration.json");
}

fn restored_after_the_seal(at: Value, plants: &[Plant<'_>]) -> Fixture {
    let dated = restored(at);
    let mut before = plants.to_vec();
    before.push(&dated);
    resealed(&before, &|fixture: &mut Fixture| {
        object_mut(field_mut(fixture.file(SEAL), "files"))
            .remove("injection/restoration.json")
            .expect("the seal names the restoration");
    })
}

#[test]
fn the_seal_binds_every_mark_that_stood_when_it_was_written() {
    let judging = Judging::blocked_alone();
    let deadline = aborted("deadline", None, 390);
    let at_390 = restored(int(390));
    judging.assert_pair(&planted(&[&deadline]), "HALTED", "INCONCLUSIVE");
    judging.assert_pair(&planted(&[&at_390]), "COMPLETED", "INCONCLUSIVE");
    let roles_at_99 = mark("injection/roles.json", "time", int(99));
    let terminated = mark("injection/stopped.json", "state", text("terminated"));
    let changed = mark("injection/abort.json", "detail", text("changed"));
    let stop_at_149 = mark("injection/stop.json", "time", int(149));
    let at_421 = restored(int(421));
    let unnamed = |fixture: &mut Fixture| {
        object_mut(field_mut(fixture.file(SEAL), "files"))
            .remove("injection/watch.json")
            .expect("the seal names the watch");
    };
    let watch_to_401 = mark("injection/watch.json", "to", int(401));
    let rows: [(Fixture, &str); 10] = [
        (
            resealed(&[&deadline], &unaborted),
            "injection/collected.json seals injection/abort.json, which is missing",
        ),
        (
            resealed(&[&at_390], &drop_restoration),
            "injection/collected.json seals injection/restoration.json, which is missing",
        ),
        (
            resealed(&[], &deadline),
            "injection/abort.json stands unsealed, and only a restoration may",
        ),
        (
            resealed(&[], &roles_at_99),
            "injection/roles.json differs from the bytes injection/collected.json seals",
        ),
        (
            resealed(&[], &terminated),
            "injection/stopped.json differs from the bytes injection/collected.json seals",
        ),
        (
            resealed(&[&deadline], &changed),
            "injection/abort.json differs from the bytes injection/collected.json seals",
        ),
        (
            resealed(&[], &stop_at_149),
            "injection/stop.json differs from the bytes injection/collected.json seals",
        ),
        (
            resealed(&[], &at_421),
            "injection/restoration.json differs from the bytes injection/collected.json seals",
        ),
        (
            resealed(&[], &unnamed),
            "injection/watch.json stands unsealed, and only a restoration may",
        ),
        (
            resealed(&[], &watch_to_401),
            "injection/watch.json differs from the bytes injection/collected.json seals",
        ),
    ];
    for (fixture, words) in &rows {
        eprintln!("row: {words:?}");
        judging.assert_refused(fixture, words, None);
    }
    for stamp in [400, 429, 430] {
        eprintln!("row: {stamp:?}");
        let fixture = restored_after_the_seal(int(stamp), &[]);
        judging.assert_pair(&fixture, "COMPLETED", "HELD");
    }
    judging.assert_refused(
        &restored_after_the_seal(int(399), &[]),
        "injection/restoration.json stands unsealed and dates 399, less than the clock error after \
         the run window's end 400, so the seal must name it",
        None,
    );
    let erred_by_2 = clock_error(int(2));
    let (at_401, at_402) = (restored(int(401)), restored(int(402)));
    let erred = judging.record(&planted(&[&erred_by_2, &at_401])).1;
    assert_eq!(*field(&erred, "run_status"), text("COMPLETED"));
    assert_ne!(*field(&erred, "verdict"), text("HELD"));
    judging.assert_pair(&planted(&[&erred_by_2, &at_402]), "COMPLETED", "HELD");
    judging.assert_refused(
        &restored_after_the_seal(int(401), &[&erred_by_2]),
        "injection/restoration.json stands unsealed and dates 401",
        None,
    );
    let fixture = restored_after_the_seal(int(402), &[&erred_by_2]);
    judging.assert_pair(&fixture, "COMPLETED", "HELD");
}

fn sentence_or_judged(judging: &Judging, fixture: &Fixture) -> String {
    let judged = judging.judged(fixture);
    match (judged.record, judged.refusal) {
        (Some(_), None) => "judged".to_owned(),
        (None, Some(refusal)) => refusal,
        _ => panic!("a judgment is a record or a refusal"),
    }
}

#[test]
fn an_unsealed_restoration_stands_from_the_run_windows_end_plus_the_clock_error() {
    let judging = Judging::blocked_alone();
    let unstopped: Plant<'_> = &unstopped;
    let watch_kept: Plant<'_> = &|fixture: &mut Fixture| fixture.apply(Edit::Keep(Stale::Watch));
    // As doubles, 1400.1 - 1000.1 is 399.9999999999999 and 400 + 0.10000000000000002 is 400.1. In exact
    // decimal arithmetic, 1400.1 - 1000.1 = 400 and 400.1 - 0.10000000000000002 = 399.99999999999999998.
    let rows: [(&str, &str, &[Plant<'_>], bool); 12] = [
        ("30", "99", &[unstopped], false),
        ("30", "399", &[], false),
        ("30", "429", &[], false),
        ("30", "429.5", &[], false),
        ("30", "430", &[], true),
        ("0", "99", &[unstopped], false),
        ("0", "399.5", &[], false),
        ("0", "400", &[], true),
        ("0.5", "400.25", &[], false),
        ("0.5", "400.5", &[], true),
        ("1000.1", "1400.1", &[watch_kept], true),
        ("0.10000000000000002", "400.1", &[], false),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (error, time, marks, stands_unsealed) in rows {
        let (erred, dated) = (clock_error(value(error)), restored(value(time)));
        let mut plants: Vec<Plant<'_>> = vec![&erred];
        plants.extend_from_slice(marks);
        let mut unsealed = restored_after_the_seal(value(time), &plants);
        assert_eq!(
            must_be_sealed(object(unsealed.package()), &value(time)),
            !stands_unsealed,
            "the seal's condition for a clock error of {error} and the time {time}"
        );
        plants.push(&dated);
        let named_by_the_seal = planted(&plants);
        found.push((
            (error, time),
            sentence_or_judged(&judging, &unsealed),
            sentence_or_judged(&judging, &named_by_the_seal),
        ));
        let refused = format!(
            "injection/restoration.json stands unsealed and dates {time}, less than the clock \
             error after the run window's end 400, so the seal must name it"
        );
        let unsealed = if stands_unsealed {
            "judged".to_owned()
        } else {
            refused
        };
        expected.push(((error, time), unsealed, "judged".to_owned()));
    }
    assert_eq!(found, expected);
    let before_the_stop = "injection/restoration.json precedes the stop request, the stopped \
                           report or the abort mark";
    let stopped: [(Fixture, &str); 2] = [
        (planted(&[&restored(int(99))]), before_the_stop),
        (
            restored_after_the_seal(int(99), &[]),
            "injection/restoration.json stands unsealed and dates 99, less than the clock error \
             after the run window's end 400, so the seal must name it",
        ),
    ];
    for (fixture, expected) in &stopped {
        assert_eq!(sentence_or_judged(&judging, fixture), *expected);
    }
}

type Boxed = Box<dyn Fn(&mut Fixture)>;

fn edit(edit: Edit) -> Boxed {
    Box::new(move |fixture: &mut Fixture| fixture.apply(edit))
}

fn pushed(rel: &'static str, key: &'static str, json: &str) -> Boxed {
    let item = value(json);
    Box::new(move |fixture: &mut Fixture| {
        list_mut(field_mut(fixture.file(rel), key)).push(item.clone());
    })
}

fn off_digest(fixture: &mut Fixture) {
    fixture.apply(Edit::Keep(Stale::Digest));
    let note = field_mut(fixture.package(), "note");
    let changed = format!("{} (changed after the roles were read)", strings_of(note));
    *note = text(&changed);
}

fn strings_of(words: &Value) -> String {
    match words {
        Value::String(words) => words.to_string(),
        other => panic!("{other:?} is a string"),
    }
}

fn unkeyed(fixture: &mut Fixture) {
    let witness = list_mut(field_mut(fixture.package(), "witness"));
    witness.retain(|w| *field(w, "shard") != text("s3"));
    fixture
        .rows("witness.jsonl")
        .retain(|r| *field(r, "key") != text("img/k3"));
}

fn stop_at(stamp: i64) -> Boxed {
    Box::new(move |fixture: &mut Fixture| {
        for rel in ["injection/stop.json", "injection/stopped.json"] {
            update(fixture.file(rel), &[("time", int(stamp))]);
        }
        let stopped = fixture.file("injection/stopped.json");
        update(field_mut(stopped, "request"), &[("time", int(stamp))]);
    })
}

fn package_set(key: &'static str, json: &str) -> Boxed {
    let new = value(json);
    Box::new(move |fixture: &mut Fixture| {
        update(fixture.package(), &[(key, new.clone())]);
    })
}

fn s2_out_of_order(fixture: &mut Fixture) {
    let rows = fixture.records("s2");
    let reversed: Vec<Value> = rows[1..].iter().rev().cloned().collect();
    rows.splice(1..3, reversed);
}

fn s9_as_s5(fixture: &mut Fixture) {
    let shards = field_mut(fixture.roles(), "shards");
    let s5 = field(shards, "s5").clone();
    update(shards, &[("s9", s5)]);
}

fn upper_digest(fixture: &mut Fixture) {
    let first = &mut list_mut(field_mut(fixture.package(), "witness"))[0];
    let upper = strings_of(field(first, "sha256")).to_uppercase();
    update(first, &[("sha256", text(&upper))]);
}

fn reviewed_unaborted(fixture: &mut Fixture) {
    let restoration = fixture.file("injection/restoration.json");
    update(restoration, &[("reviewed_sha256", reviewed())]);
}

fn h4_again(fixture: &mut Fixture) {
    let row = value(r#"{"host": "h4", "activations": []}"#);
    fixture.rows("activations.jsonl").push(row);
}

#[test]
fn incomplete_or_inconsistent_evidence_is_refused() {
    let judging = Judging::blocked_alone();
    judging.assert_pair(&Fixture::held(), "COMPLETED", "HELD");
    let missing = [
        "package.json",
        "witness.jsonl",
        "origin.jsonl",
        "records/s2.jsonl",
        "injection/roles.json",
        "activations.jsonl",
        "records/receipts.jsonl",
        "provider.jsonl",
        "blockers.jsonl",
        "coverage.json",
        SEAL,
    ];
    let mut rows: Vec<(Boxed, String)> = missing
        .into_iter()
        .map(|rel| (edit(Edit::Remove(rel, "")), "is missing".to_owned()))
        .collect();
    for (json, shown) in [("-1", "-1"), ("true", "True"), ("1.5", "1.5")] {
        let attempts = value(json);
        let plant: Boxed = Box::new(move |fixture: &mut Fixture| {
            fixture.version("s1", 150, &[("attempts", attempts.clone())]);
        });
        rows.push((plant, format!("no attempts of the layout: {shown}")));
    }
    let k4 = format!(
        "{{\"key\": \"img/k4\", \"shard\": \"s4\", \"sha256\": \"{}\"}}",
        hexdigest(b"k4")
    );
    let s9: Boxed = Box::new(|fixture: &mut Fixture| fixture.put("records/s9.jsonl", value("[]")));
    let guardrail_off: Boxed = Box::new(|fixture: &mut Fixture| {
        let abort =
            r#"{"cause": "guardrail", "guardrail": "an alarm", "time": 390, "detail": null}"#;
        fixture.put("injection/abort.json", value(abort));
    });
    let unreviewed: Boxed = Box::new(|fixture: &mut Fixture| {
        aborted("deadline", None, 390)(fixture);
        let restoration = fixture.file("injection/restoration.json");
        update(restoration, &[("reviewed_sha256", Value::Null)]);
    });
    let s1_reversed: Boxed = Box::new(|fixture: &mut Fixture| fixture.records("s1").reverse());
    let at_80 = at("s5", &[&[("time", int(80)), ("attempts", int(2))]], None);
    let (_, origin) = OUTSIDE_REASONS[0];
    let outside = format!("{{\"origin\": \"{origin}\"}}");
    let more: Vec<(Boxed, &str)> = vec![
        (
            pushed("package.json", "hosts", "null"),
            "hosts [4] is no name of the layout",
        ),
        (
            edit(Edit::Set("injection/stop.json", "identity", "null")),
            "identity is no name of the layout",
        ),
        (
            package_set("baseline", r#"{"start": 100, "end": 100}"#),
            "the windows are empty",
        ),
        (
            Box::new(s2_out_of_order),
            "records/s2.jsonl is not in commit order",
        ),
        (
            Box::new(off_digest),
            "differs from the digest in injection/roles.json",
        ),
        (Box::new(unkeyed), "have no witness key"),
        (
            pushed("package.json", "witness", &k4),
            "the target did not own",
        ),
        (package_set("outside", &outside), "a staging package names"),
        (s9, "no file of the layout"),
        (
            Box::new(mark("injection/stop.json", "reason", text("planned"))),
            "holds the keys",
        ),
        (
            edit(Edit::Set("witness.jsonl", "0:host", "\"h9\"")),
            "witness.jsonl line 1 host is no host of the layout",
        ),
        (Box::new(s9_as_s5), "not exactly the shards"),
        (
            edit(Edit::Set(
                "injection/roles.json",
                "shards:s4:owner",
                "\"h3\"",
            )),
            "other than its last version",
        ),
        (s1_reversed, "not in commit order"),
        (
            edit(Edit::Set("witness.jsonl", "0:time", "100")),
            "precedes the stop",
        ),
        (
            edit(Edit::Set("witness.jsonl", "1:sha256", "null")),
            "witness.jsonl line 2 is a hit with no digest",
        ),
        (guardrail_off, "no guardrail of the layout"),
        (
            Box::new(aborted(
                "deadline",
                Some(guardrail("changes-hands-once")),
                390,
            )),
            "with cause guardrail",
        ),
        (unreviewed, "restoration.json names a reviewed record"),
        (
            Box::new(reviewed_unaborted),
            "restoration.json names a reviewed record",
        ),
        (stop_at(500), "does not hold the stop"),
        (stop_at(400), "does not hold the stop"),
        (stop_at(90), "the baseline window ends after the stop"),
        (
            package_set("interval", "29"),
            "a whole number of origin intervals",
        ),
        (
            package_set("interval", "0.0001"),
            "a whole number of origin intervals",
        ),
        (
            package_set("date", "\"2026-02-30\""),
            "no date of the layout",
        ),
        (
            package_set("revision", "\"HEAD\""),
            "no commit of the layout",
        ),
        (package_set("id", "\"GD-3\""), "is none of"),
        (package_set("clock", "\"  \""), "no name of the layout"),
        (
            package_set("clock_error_seconds", "-1"),
            "no nonnegative of the layout",
        ),
        (
            pushed("package.json", "shards", "\"receipts\""),
            "no file-name of the layout: 'receipts'",
        ),
        (
            pushed("package.json", "shards", "\"a/b\""),
            "no file-name of the layout: 'a/b'",
        ),
        (
            edit(Edit::Set("package.json", "target:host", "\"h9\"")),
            "target host is no host of the layout",
        ),
        (Box::new(upper_digest), "no digest of the layout"),
        (Box::new(h4_again), "repeats a host"),
        (Box::new(at_80), "other than its last version"),
        (
            Box::new(aborted("operator", None, 390)),
            "'operator' is none of",
        ),
        (
            edit(Edit::Set("witness.jsonl", "0:outcome", "\"stale\"")),
            "'stale' is none of",
        ),
    ];
    rows.extend(
        more.into_iter()
            .map(|(plant, words)| (plant, words.to_owned())),
    );
    assert_eq!(rows.len(), 52);
    let judged_alone = [
        "differs from the digest in injection/roles.json",
        "have no witness key",
        "the target did not own",
    ];
    for (at, (plant, words)) in rows.iter().enumerate() {
        eprintln!("row {at}: {words:?}");
        let fixture = planted(&[plant.as_ref()]);
        if judged_alone.contains(&words.as_str()) {
            let loaded = fixture.load();
            loaded.unwrap_or_else(|refusal| panic!("the loader takes {words}: {refusal}"));
        }
        judging.assert_refused(&fixture, words, None);
    }
    let mut files = Fixture::held().bytes();
    let package = files
        .get_mut(&Text::from("package.json"))
        .expect("the package stands");
    package.push(b'\n');
    let evidence = load(&files).expect("the loader takes a package its digest no longer names");
    let judged = judge(&evidence, &judging.catalog, &profiles());
    let refusal = judged
        .expect_err("the judge refuses the package")
        .to_string();
    assert_holds(&refusal, "differs from the digest in injection/roles.json");
}

fn changed(catalog: &Value, edit: &dyn Fn(&mut Value)) -> Value {
    let mut catalog = catalog.clone();
    edit(gd2(&mut catalog));
    catalog
}

fn clause(at: usize) -> ValueEdit {
    Box::new(move |entry: &mut Value| {
        let clause = &mut list_mut(field_mut(entry, "hypothesis"))[at];
        let longer = format!("{} within the run", strings_of(field(clause, "clause")));
        update(clause, &[("clause", text(&longer))]);
    })
}

fn expected_replaced(from: &'static str, to: &'static str) -> ValueEdit {
    Box::new(move |entry: &mut Value| {
        let oracle = field_mut(entry, "oracle");
        let expected = strings_of(field(oracle, "expected")).replace(from, to);
        update(oracle, &[("expected", text(&expected))]);
    })
}

fn guardrails(entry: &mut Value) -> &mut Vec<Value> {
    list_mut(field_mut(entry, "guardrail"))
}

fn hypothesis(entry: &mut Value) -> &mut Vec<Value> {
    list_mut(field_mut(entry, "hypothesis"))
}

#[test]
fn a_gd2_text_other_than_the_rules_were_written_from_is_exit_2() {
    let judging = Judging::blocked_alone();
    let held = Fixture::held();
    judging.assert_pair(&held, "COMPLETED", "HELD");
    let mut edits: Vec<(ValueEdit, &str)> =
        (0..5).map(|i| (clause(i), "hypothesis clauses")).collect();
    let more: Vec<(ValueEdit, &str)> = vec![
        (
            Box::new(|e: &mut Value| {
                let bound = text("re-enrollment-drain");
                update(&mut hypothesis(e)[4], &[("bound", bound)]);
            }),
            "hypothesis clauses",
        ),
        (
            Box::new(|e: &mut Value| {
                let moved = guardrails(e).remove(4);
                guardrails(e).insert(2, moved);
            }),
            "guardrails",
        ),
        (
            Box::new(|e: &mut Value| {
                guardrails(e)[4] = text("a shard that changes hands three times");
            }),
            "guardrails",
        ),
        (
            Box::new(|e: &mut Value| {
                guardrails(e).pop();
            }),
            "guardrails",
        ),
        (expected_replaced("first hit", "hit"), "oracle.expected"),
        (
            expected_replaced(
                "no tenure activated twice",
                "no tenure activated three times",
            ),
            "oracle.expected",
        ),
        (
            Box::new(|e: &mut Value| {
                let moved = hypothesis(e).remove(1);
                hypothesis(e).insert(0, moved);
            }),
            "hypothesis clauses",
        ),
        (
            Box::new(|e: &mut Value| {
                let added = r#"{"clause": "every host reports healthy", "bound": null}"#;
                hypothesis(e).push(value(added));
            }),
            "hypothesis clauses",
        ),
        (
            Box::new(|e: &mut Value| guardrails(e).push(text("any alarm"))),
            "guardrails",
        ),
        (
            Box::new(|e: &mut Value| {
                let oracle = field_mut(e, "oracle");
                let reach = format!("{}.", strings_of(field(oracle, "reach")));
                update(oracle, &[("reach", text(&reach))]);
            }),
            "oracle.reach",
        ),
        (
            Box::new(|e: &mut Value| update(e, &[("mode", text("rehearsal"))])),
            "not a causal package",
        ),
    ];
    edits.extend(more);
    assert_eq!(edits.len(), 16);
    for (edit, words) in &edits {
        eprintln!("row: {words:?}");
        let catalog = changed(&judging.catalog, edit.as_ref());
        judging.assert_refused(&held, words, Some(&catalog));
    }
    let mut committed = crate::gameday::test_support::catalog();
    let expected = strings_of(field(field(gd2(&mut committed), "oracle"), "expected"));
    assert_holds(&expected, "no tenure activated twice");
    let mut twice = judging.catalog.clone();
    let entry = gd2(&mut committed).clone();
    list_mut(field_mut(&mut twice, "entries")).push(entry);
    judging.assert_refused(&held, "holds 2 entries GD-2", Some(&twice));
    let shapes: [fn(&mut Value); 3] = [
        |c| {
            object_mut(c).remove("run_rule");
        },
        |c| {
            object_mut(c).remove("budgets");
        },
        |c| update(c, &[("entries", value("{}"))]),
    ];
    for (at, edit) in shapes.into_iter().enumerate() {
        eprintln!("row {at}");
        let mut shapeless = judging.catalog.clone();
        edit(&mut shapeless);
        let words = "holds no entries, budgets and run rule";
        judging.assert_refused(&held, words, Some(&shapeless));
    }
    let free = changed(&judging.catalog, &|e: &mut Value| {
        update(
            e,
            &[
                ("prerequisites", value(r#"["met"]"#)),
                ("runbooks", value(r#"["a", "b"]"#)),
            ],
        );
    });
    let mut judging_free = Judging::blocked_alone();
    judging_free.catalog = free;
    assert_eq!(judging_free.judged(&held).code, 0);
}

fn mkfifo(path: &Path) {
    let made = std::process::Command::new("/usr/bin/mkfifo")
        .arg(path)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("mkfifo starts");
    assert!(
        made.status.success(),
        "the FIFO is made: {} {}",
        made.status,
        String::from_utf8_lossy(&made.stderr)
    );
}

fn written(top: &Path) -> std::path::PathBuf {
    let root = top.join("evidence");
    Fixture::held().write(&root);
    root
}

fn held_records(shard: &str) -> Value {
    let data = fs::read(tree().join(format!(
        "scripts/gameday-fixtures/held/records/{shard}.jsonl"
    )))
    .expect("the held records read");
    let lines = std::str::from_utf8(&data)
        .expect("the records are UTF-8")
        .lines();
    Value::Array(lines.map(value).collect())
}

#[test]
fn the_reader_waits_on_no_fifo_follows_no_link_and_reads_no_file_outside_the_layout() {
    let top = Scratch::new("gameday-edges-fifo");
    let root = written(&top.0);
    fs::remove_file(root.join("blockers.jsonl")).expect("the blockers go");
    mkfifo(&root.join("blockers.jsonl"));
    let fifo_root = root.clone();
    let (whole, alone) = within_deadline("the reads of the FIFO", move || {
        let whole = read_evidence(&fifo_root, FILE_LIMIT, &bounds());
        let what = Text::from("the FIFO");
        let alone = read_file(
            &fifo_root.join("blockers.jsonl"),
            None,
            &what,
            FILE_LIMIT,
            false,
        );
        (whole, alone)
    });
    let whole = read_refusal(whole, "the FIFO");
    assert_holds(&whole, "blockers.jsonl is a link or a special file");
    match alone {
        Err(ReadError::Refused(refusal)) => {
            assert_holds(&refusal.to_string(), "the FIFO is no regular file");
        }
        other => panic!("the FIFO is refused, not {other:?}"),
    }
    let link = top.0.join("link");
    symlink(&root, &link).expect("the link is made");
    let mut slashed = link.clone().into_os_string();
    slashed.push("/");
    for spelling in [link.clone(), slashed.into()] {
        let refusal = read_refusal(read_evidence(&spelling, FILE_LIMIT, &bounds()), "the link");
        assert_holds(&refusal, "is no directory");
    }

    let top = Scratch::new("gameday-edges-unlisted");
    let root = written(&top.0);
    let limit = fs::metadata(root.join("package.json"))
        .expect("the package stands")
        .len();
    let past = vec![b'x'; usize::try_from(limit + 1).expect("a size fits")];
    for rel in Fixture::held().bytes().into_keys() {
        if rel != "package.json" {
            let rel = rel.to_str().expect("a fixture name is UTF-8").to_owned();
            fs::write(root.join(rel), &past).expect("the file grows");
        }
    }
    let refusal = read_refusal(read_evidence(&root, limit, &bounds()), "the listing");
    assert_eq!(
        refusal,
        format!("activations.jsonl holds more than {limit} bytes")
    );
    let mut unlisted = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(root.join("records/s9.jsonl"))
        .expect("the unlisted file is made");
    std::io::Write::write_all(&mut unlisted, &past).expect("the unlisted file is written");
    drop(unlisted);
    let refusal = read_refusal(read_evidence(&root, limit, &bounds()), "the unlisted file");
    assert_eq!(refusal, "records/s9.jsonl is no file of the layout");

    let top = Scratch::new("gameday-edges-swapped");
    let root = written(&top.0);
    let takeover = control("takeover");
    planted(&[&takeover]).write(&top.0.join("other"));
    let swap = || {
        fs::rename(root.join("records"), top.0.join("listed")).expect("the records move");
        symlink(top.0.join("other/records"), root.join("records")).expect("the link is made");
    };
    let evidence =
        read_evidence_with(&root, FILE_LIMIT, &bounds(), swap).expect("the evidence loads");
    assert_eq!(evidence.file("records/s1.jsonl"), Some(&held_records("s1")));
    let s1 = Text::from("records/s1.jsonl");
    let linked = fs::read(root.join("records/s1.jsonl")).expect("the linked records read");
    let linked = crate::gameday::parsed(&linked, &s1).expect("the linked records parse");
    let theirs = Value::Array(planted(&[&takeover]).records("s1").clone());
    assert_eq!(linked, theirs);
    assert_ne!(linked, held_records("s1"));

    let top = Scratch::new("gameday-edges-deep");
    let mut deep = top.0.clone();
    while deep.as_os_str().len() < DEEP - SEGMENT - 2 {
        deep.push("d".repeat(SEGMENT));
        fs::create_dir(&deep).expect("the directory is made");
    }
    let last = DEEP - deep.as_os_str().len() - 1;
    deep.push("e".repeat(last));
    fs::rename(written(&top.0), &deep).expect("the evidence moves");
    assert_eq!(deep.as_os_str().len(), DEEP);
    assert!(deep.join("records").as_os_str().len() > 4095);
    let by_name = fs::read(deep.join("records/s1.jsonl")).map(|_| ());
    let too_long = by_name.map_err(|error| error.raw_os_error());
    assert_eq!(too_long, Err(Some(libc::ENAMETOOLONG)));
    let evidence = read_evidence(&deep, FILE_LIMIT, &bounds()).expect("the deep copy loads");
    assert_eq!(evidence.file("records/s1.jsonl"), Some(&held_records("s1")));
}

const DEEP: usize = 4090;

const SEGMENT: usize = 200;

type Changes = Vec<(&'static str, Value)>;

fn with(base: &Value, changes: &[(&'static str, Value)]) -> Value {
    let mut changed = base.clone();
    update(&mut changed, changes);
    changed
}

fn read_at(stamp: i64) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| update(fixture.roles(), &[("time", int(stamp))])
}

fn s5_pinned(fixture: &mut Fixture) -> &mut Value {
    field_mut(field_mut(fixture.roles(), "shards"), "s5")
}

fn late_read(versions: Vec<Changes>, pinned: Changes) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        read_at(120)(fixture);
        let rows = fixture.records("s5");
        let first = rows[0].clone();
        let made: Vec<Value> = versions.iter().map(|v| with(&first, v)).collect();
        rows.splice(1..1, made);
        update(s5_pinned(fixture), &pinned);
    }
}

fn guard_of(record: &Value, rule: &str) -> Value {
    field(entry(record, rule), "guardrail").clone()
}

fn named(rule: &str) -> Value {
    text(guardrail(rule))
}

fn version_values(row: &Value) -> Value {
    let mut pinned = Object::new();
    for (key, _) in VERSION_FIELDS {
        pinned.insert(key, field(row, key).clone());
    }
    Value::Object(pinned)
}

fn history_from(versions: Vec<Changes>) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        read_at(120)(fixture);
        let base = row(&[
            ("owner", text("h4")),
            ("standby", text("h3")),
            ("generation", int(5)),
            ("volume", text("vol-s5")),
        ]);
        let rows = fixture.records("s5");
        rows.remove(0);
        let made: Vec<Value> = versions.iter().map(|v| with(&base, v)).collect();
        rows.splice(0..0, made);
        let last = version_values(rows.last().expect("s5 holds a version"));
        *s5_pinned(fixture) = last;
    }
}

fn stray(fixture: &mut Fixture) {
    read_at(112)(fixture);
    let activation = row(&[
        ("shard", text("s1")),
        ("generation", int(7)),
        ("attempt", int(8)),
        ("time", int(112)),
    ]);
    fixture.activations("h4").push(activation);
}

fn s5_alone(stamp: Value, changes: Changes) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        let changes = joined(changes.clone(), &[("time", stamp.clone())]);
        let only = with(&fixture.records("s5")[0], &changes);
        fixture.put("records/s5.jsonl", Value::Array(vec![only]));
    }
}

/// The closure sets the roles read to the stop (112) and gives the sole s5 version timestamp `stamp`.
fn read_before_the_only_version(stamp: Value, changes: Changes) -> impl Fn(&mut Fixture) {
    let only = s5_alone(stamp, changes);
    move |fixture: &mut Fixture| {
        read_at(112)(fixture);
        only(fixture);
    }
}

/// The roles read at `read` names generation 6; the sole s5 version has generation 5 and is stamped
/// `stamp`.
fn named_past_the_only_version(read: Value, stamp: Value) -> impl Fn(&mut Fixture) {
    let only = s5_alone(stamp, vec![]);
    move |fixture: &mut Fixture| {
        update(fixture.roles(), &[("time", read.clone())]);
        only(fixture);
        update(s5_pinned(fixture), &[("generation", int(6))]);
    }
}

fn moved() -> Changes {
    joined(other_owner(), &[("attempts", int(2))])
}

/// The roles read at 120 falls between two s5 versions: the first, at 50, names the target as standby
/// and the second, at 130, names another owner.
fn unnamed_behind_a_standby(fixture: &mut Fixture) {
    let first = fixture.records("s5")[0].clone();
    let versions = vec![
        with(&first, &[("standby", text("h1"))]),
        with(&first, &joined(moved(), &[("time", int(130))])),
    ];
    fixture.put("records/s5.jsonl", Value::Array(versions));
    read_at(120)(fixture);
}

fn without_the_first_version(fixture: &mut Fixture) {
    fixture.records("s5").remove(0);
}

fn names_the_target_owner(fixture: &mut Fixture) {
    update(
        s5_pinned(fixture),
        &[("owner", text("h1")), ("attempts", int(3))],
    );
}

#[test]
fn a_late_read_reads_from_the_last_version_before_the_stop_or_the_first_after_it() {
    let judging = Judging::blocked_alone();
    let first_two: Vec<Changes> = vec![
        vec![("time", int(113)), ("attempts", int(2))],
        vec![
            ("time", int(115)),
            ("owner", text("h3")),
            ("standby", text("h4")),
            ("attempts", int(3)),
        ],
    ];
    let one = history_from(first_two.clone());
    judging.assert_pair(&planted(&[&one]), "FAILED_TO_INJECT", "INCONCLUSIVE");
    let mut three = first_two;
    three.push(vec![("time", int(118)), ("attempts", int(4))]);
    let two = history_from(three.clone());
    // None of the three versions is surely before the stop, so the shard's owner at the stop is not read. A version at
    // 50 is, and from its owner on s5 changes hands at 115 and at 118.
    let record = judging.assert_pair(&planted(&[&two]), "FAILED_TO_INJECT", "INCONCLUSIVE");
    assert_eq!(
        detail(&record, "changes-hands-once"),
        [
            "records/s5.jsonl covers no version of s5 surely before the stop, so the shard's state at the \
             stop is not read"
        ]
    );
    let before: Changes = vec![("time", int(50)), ("attempts", int(1))];
    let two = history_from([vec![before], three].concat());
    judging.assert_disproven(&planted(&[&two]), &["changes-hands-once"], "HALTED");
    // A read at the stop over a file whose only version is committed at 115 has seen no version of the
    // file: the shard reads from the roles mark, and the version at 115 is a change after the stop.
    let error = clock_error(int(1));
    let generation_6: Changes = vec![("generation", int(6))];
    let another_generation = read_before_the_only_version(int(115), generation_6.clone());
    let beside_the_read = read_before_the_only_version(float(112.5), generation_6);
    let another_owner = read_before_the_only_version(int(115), moved());
    let the_named = read_before_the_only_version(int(115), vec![]);
    let ahead: [(&str, Vec<Plant<'_>>, &str, bool, Value); 4] = [
        (
            "another generation",
            vec![&another_generation],
            "HALTED",
            true,
            Value::Null,
        ),
        (
            "another generation, stamped within the clock error of the read",
            vec![&error, &beside_the_read],
            "HALTED",
            true,
            Value::Null,
        ),
        (
            "another owner",
            vec![&another_owner],
            "FAILED_TO_INJECT",
            false,
            named("others-keep-owner"),
        ),
        (
            "the version the read names",
            vec![&the_named],
            "FAILED_TO_INJECT",
            false,
            Value::Null,
        ),
    ];
    let change = ["no-generation-change"];
    let disproven = |contradicted: bool| names(if contradicted { &change } else { &[] });
    for (name, plants, status, contradicted, guardrail) in &ahead {
        eprintln!("row: {name:?}");
        let verdict = if *contradicted {
            "DISPROVEN"
        } else {
            "INCONCLUSIVE"
        };
        let record = judging.assert_pair(&planted(plants), status, verdict);
        assert_eq!(results(&record, "disproven"), disproven(*contradicted));
        assert_eq!(guard_of(&record, "others-keep-owner"), *guardrail, "{name}");
    }
    // The version a read names is stamped at most the clock error after the read. Collected to 111.6
    // or 94.6, the file can end before the version the read names; collected to the run window's end,
    // it holds every version stamped up to that bound, so the one version follows the read.
    let lacking: [(&str, Value, Value, Value, &str, bool); 4] = [
        (
            "a late read, the file collected to before the read",
            int(112),
            float(111.5),
            float(111.6),
            "FAILED_TO_INJECT",
            false,
        ),
        (
            "a late read, the file collected to the run window's end",
            int(112),
            float(111.5),
            int(400),
            "HALTED",
            true,
        ),
        (
            "a read before the stop, the file collected to before the read",
            int(95),
            float(94.5),
            float(94.6),
            "FAILED_TO_INJECT",
            false,
        ),
        (
            "a read before the stop, the file collected to the run window's end",
            int(95),
            float(94.5),
            int(400),
            "COMPLETED",
            true,
        ),
    ];
    for (name, read, stamp, to, status, contradicted) in lacking {
        eprintln!("row: {name:?}");
        let (past, span) = (
            named_past_the_only_version(read, stamp),
            collected("records/s5.jsonl", "to", to),
        );
        let verdict = if contradicted {
            "DISPROVEN"
        } else {
            "INCONCLUSIVE"
        };
        let record = judging.assert_pair(&planted(&[&error, &past, &span]), status, verdict);
        assert_eq!(results(&record, "disproven"), disproven(contradicted));
        if !contradicted {
            assert_eq!(result(&record, "no-generation-change"), text("unobserved"));
        }
    }
    // A restoration at 113.5 ends observation at 112.5, before the bound of 113 on the named version's
    // stamp.
    let past = named_past_the_only_version(int(112), float(111.5));
    let back = restored(float(113.5));
    let fixture = planted(&[&error, &past, &back]);
    let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
    assert_eq!(result(&record, "no-generation-change"), text("unobserved"));
    // A read at 399.5 names each shard's last version but s5's. s5's file, collected to the run
    // window's end at 400, may miss the named version because its stamp can reach 400.5.
    let read_beside_the_run_windows_end = |fixture: &mut Fixture| {
        let shards = strings(field(&held("package.json"), "shards"));
        for shard in &shards {
            let last = fixture.records(shard).last().expect("a version").clone();
            let pinned = field_mut(field_mut(fixture.roles(), "shards"), shard);
            *pinned = version_values(&last);
        }
        named_past_the_only_version(float(399.5), float(399.25))(fixture);
    };
    let fixture = planted(&[&error, &read_beside_the_run_windows_end]);
    let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
    assert_eq!(
        detail(&record, "no-generation-change"),
        [
            "records/s5.jsonl may lack the version of s5 the roles read names, which may be stamped up \
          to 400.5"
        ]
    );
    // A read at 115 names the version committed at 115, so the file's first version is the reference.
    let seen = |fixture: &mut Fixture| {
        another_owner(fixture);
        read_at(115)(fixture);
        update(s5_pinned(fixture), &moved());
    };
    let record = judging.assert_pair(&planted(&[&seen]), "FAILED_TO_INJECT", "INCONCLUSIVE");
    assert_eq!(guard_of(&record, "others-keep-owner"), Value::Null);
    // A restoration at 114 ends observation before the file's only version, committed at 116, which the
    // read at 120 names. The judge uses only the roles mark as the shard's reference.
    let at_116 = read_before_the_only_version(int(116), vec![]);
    let (read_at_120, back) = (read_at(120), restored(int(114)));
    let unread = planted(&[&at_116, &read_at_120, &back]);
    let record = judging.assert_pair(&unread, "FAILED_TO_INJECT", "INCONCLUSIVE");
    assert_eq!(results(&record, "disproven"), names(&[]));
    let generation_at_112 = || {
        late_read(
            vec![vec![("time", int(112)), ("generation", int(6))]],
            vec![("generation", int(6))],
        )
    };
    let changed = generation_at_112();
    let rules = ["no-generation-change"];
    judging.assert_disproven(&planted(&[&changed]), &rules, "HALTED");
    let moved_before = late_read(
        vec![
            vec![
                ("time", int(108)),
                ("owner", text("h4")),
                ("standby", text("h3")),
                ("attempts", int(2)),
            ],
            vec![
                ("time", int(115)),
                ("owner", text("h4")),
                ("standby", text("h3")),
                ("attempts", int(2)),
            ],
        ],
        vec![
            ("owner", text("h4")),
            ("standby", text("h3")),
            ("attempts", int(2)),
        ],
    );
    let record = judging.assert_pair(
        &planted(&[&moved_before]),
        "FAILED_TO_INJECT",
        "INCONCLUSIVE",
    );
    assert_eq!(guard_of(&record, "others-keep-owner"), Value::Null);
    let at_the_end = late_read(
        vec![vec![("time", int(400)), ("generation", int(6))]],
        vec![],
    );
    judging.assert_pair(&planted(&[&at_the_end]), "FAILED_TO_INJECT", "INCONCLUSIVE");
    let read_at_the_stop = |fixture: &mut Fixture| {
        generation_at_112()(fixture);
        read_at(112)(fixture);
    };
    judging.assert_disproven(&planted(&[&read_at_the_stop]), &rules, "HALTED");
    // s5's file collected from 111.8 holds a version at 111.5 ahead of the one at 111.9, and the stop
    // can follow the version at 111.5. Where the target stands by at 111.5, or owns the shard only at
    // 111.9, the guardrail is unmet and the shard needs no witness key.
    let beside = collected("records/s5.jsonl", "from", float(111.8));
    let stood_by = late_read(
        vec![
            vec![("time", float(111.5)), ("standby", text("h1"))],
            vec![("time", float(111.9))],
            joined(moved(), &[("time", int(115))]),
        ],
        moved(),
    );
    let gains = [("owner", text("h1")), ("attempts", int(2))];
    let owned_later = late_read(
        vec![
            vec![("time", float(111.5))],
            joined(gains.to_vec(), &[("time", float(111.9))]),
        ],
        gains.to_vec(),
    );
    let places: [(&str, Plant<'_>); 2] = [
        ("the target stood by", &stood_by),
        ("the target owned later", &owned_later),
    ];
    for (name, plant) in places {
        eprintln!("row: {name:?}");
        for plants in [vec![&error, plant], vec![&error, plant, &beside]] {
            let record = judging.assert_pair(&planted(&plants), "FAILED_TO_INJECT", "INCONCLUSIVE");
            assert_eq!(
                guard_of(&record, "others-keep-owner"),
                Value::Null,
                "{name}"
            );
        }
    }
    // A late read that names no version of the file names one ahead of its span. The roles mark is the
    // state at the stop if the span starts at or before `112 - seconds`.
    let spans: [(i64, Value, Value); 4] = [
        (0, int(116), Value::Null),
        (0, int(105), named("others-keep-owner")),
        (1, float(111.5), Value::Null),
        (1, int(111), named("others-keep-owner")),
    ];
    for (seconds, start, guardrail) in spans {
        eprintln!("row: {:?}", (seconds, &start));
        let (error, span) = (
            clock_error(int(seconds)),
            collected("records/s5.jsonl", "from", start),
        );
        let fixture = planted(&[&error, &unnamed_behind_a_standby, &span]);
        let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
        assert_eq!(guard_of(&record, "others-keep-owner"), guardrail);
    }
    let from_116 = collected("records/s5.jsonl", "from", int(116));
    let alone: Vec<Plant<'_>> = vec![&unnamed_behind_a_standby, &without_the_first_version];
    let with_alone = |more: &[Plant<'_>]| {
        let mut plants = alone.clone();
        plants.extend(more.iter().copied());
        planted(&plants)
    };
    let record = judging.assert_pair(
        &with_alone(&[&from_116]),
        "FAILED_TO_INJECT",
        "INCONCLUSIVE",
    );
    assert_eq!(guard_of(&record, "others-keep-owner"), Value::Null);
    // Where the read names the target s5's owner, the target need not have owned it at the stop.
    let fixture = with_alone(&[&names_the_target_owner, &from_116]);
    judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
    // A file collected to 115 holds no version, and the one the read at 120 names can be stamped up to
    // 120, behind the stop. A file collected to the run window's end holds each version stamped up to
    // the read, so the named one precedes the file and the stop.
    let to_115 = collected("records/s5.jsonl", "to", int(115));
    let fixture = with_alone(&[&names_the_target_owner, &to_115]);
    judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
    judging.assert_refused(
        &with_alone(&[&names_the_target_owner]),
        "owned shards ['s5'] have no witness key",
        None,
    );
    // Behind a read before the stop the one reference is the version the roles mark names. s5's file
    // holds a version of another owner at 104.3 ahead of the one the read names at 104.6, and the
    // owner's change at 130 is a takeover of a shard with no role on the stopped host.
    let changed_behind_an_unread_start = |fixture: &mut Fixture| {
        let first = fixture.records("s5")[0].clone();
        let versions = vec![
            with(&first, &joined(other_owner(), &[("time", float(104.3))])),
            with(&first, &[("time", float(104.6))]),
            with(&first, &joined(moved(), &[("time", int(130))])),
        ];
        fixture.put("records/s5.jsonl", Value::Array(versions));
    };
    let fixture = planted(&[&error, &changed_behind_an_unread_start]);
    let record = judging.assert_pair(&fixture, "FAILED_TO_INJECT", "INCONCLUSIVE");
    assert_eq!(
        guard_of(&record, "others-keep-owner"),
        named("others-keep-owner")
    );
    let tenure = ["one-owner-per-tenure"];
    judging.assert_disproven(&planted(&[&stray]), &tenure, "HALTED");
    let roleless = late_read(
        vec![vec![
            ("time", int(115)),
            ("owner", text("h4")),
            ("attempts", int(2)),
        ]],
        vec![("owner", text("h4")), ("attempts", int(2))],
    );
    let record = judging.assert_pair(&planted(&[&roleless]), "FAILED_TO_INJECT", "INCONCLUSIVE");
    assert_eq!(
        guard_of(&record, "others-keep-owner"),
        named("others-keep-owner")
    );
    let gained = late_read(
        vec![vec![
            ("time", int(115)),
            ("owner", text("h1")),
            ("standby", text("h4")),
        ]],
        vec![("owner", text("h1")), ("standby", text("h4"))],
    );
    judging.assert_disproven(&planted(&[&gained]), &tenure, "HALTED");
    let gained_again = late_read(
        vec![vec![
            ("time", int(115)),
            ("owner", text("h1")),
            ("standby", text("h4")),
            ("attempts", int(2)),
        ]],
        vec![
            ("owner", text("h1")),
            ("standby", text("h4")),
            ("attempts", int(2)),
        ],
    );
    judging.assert_pair(
        &planted(&[&gained_again]),
        "FAILED_TO_INJECT",
        "INCONCLUSIVE",
    );
    judging.assert_pair(&planted(&[&read_at(95)]), "COMPLETED", "HELD");
}

fn word(judging: &Judging, rule: &str, plants: &[Plant<'_>]) -> Value {
    result(&judging.record(&planted(plants)).1, rule)
}

fn other_owner() -> Changes {
    vec![("owner", text("h4")), ("standby", text("h3"))]
}

fn joined(base: Changes, more: &[(&'static str, Value)]) -> Changes {
    let mut joined = base;
    joined.extend_from_slice(more);
    joined
}

#[test]
fn a_late_read_leaves_a_version_within_the_clock_error_of_the_stop_undecided() {
    let judging = Judging::blocked_alone();
    let error = clock_error(int(1));
    for (stamp, expected) in [
        (float(110.75), "held"),
        (int(111), "unobserved"),
        (float(111.5), "unobserved"),
        (float(112.5), "unobserved"),
        (int(113), "unobserved"),
        (float(113.25), "disproven"),
    ] {
        eprintln!("row: {stamp:?}");
        let changed = late_read(
            vec![vec![("time", stamp.clone()), ("generation", int(6))]],
            vec![("generation", int(6))],
        );
        let record = judging.record(&planted(&[&error, &changed])).1;
        assert_eq!(
            result(&record, "no-generation-change"),
            text(expected),
            "{stamp:?}"
        );
        let pair = if expected == "disproven" {
            ("HALTED", "DISPROVEN")
        } else {
            ("FAILED_TO_INJECT", "INCONCLUSIVE")
        };
        let read = (field(&record, "run_status"), field(&record, "verdict"));
        assert_eq!(read, (&text(pair.0), &text(pair.1)), "{stamp:?}");
    }
    let kept: [Vec<Changes>; 2] = [
        vec![
            vec![("time", float(112.5)), ("generation", int(6))],
            vec![("time", int(115)), ("generation", int(7))],
        ],
        vec![
            vec![("time", float(112.5)), ("attempts", int(2))],
            vec![
                ("time", float(113.5)),
                ("attempts", int(2)),
                ("generation", int(6)),
            ],
        ],
    ];
    for versions in kept {
        eprintln!("row: {versions:?}");
        let last = versions.last().expect("a version").clone();
        let pinned = vec![
            (
                "generation",
                change(&last, "generation").expect("a generation"),
            ),
            (
                "attempts",
                change(&last, "attempts").unwrap_or_else(|| int(1)),
            ),
        ];
        let plant = late_read(versions.clone(), pinned);
        let rules = ["no-generation-change"];
        judging.assert_disproven(&planted(&[&error, &plant]), &rules, "HALTED");
    }
    let twice = [
        joined(other_owner(), &[("attempts", int(2))]),
        vec![
            ("owner", text("h2")),
            ("standby", text("h3")),
            ("attempts", int(3)),
        ],
    ];
    let undecided = late_read(
        vec![
            joined(vec![("time", float(112.5))], &twice[0]),
            joined(vec![("time", int(115))], &twice[1]),
        ],
        twice[1].clone(),
    );
    let plants: [Plant<'_>; 2] = [&error, &undecided];
    assert_eq!(
        word(&judging, "changes-hands-once", &plants),
        text("unobserved")
    );
    let record = judging.record(&planted(&plants)).1;
    assert_eq!(
        guard_of(&record, "others-keep-owner"),
        named("others-keep-owner")
    );
    let decided = late_read(
        vec![
            joined(vec![("time", float(113.5))], &twice[0]),
            joined(vec![("time", int(115))], &twice[1]),
        ],
        twice[1].clone(),
    );
    let rules = ["changes-hands-once"];
    judging.assert_disproven(&planted(&[&error, &decided]), &rules, "HALTED");
    let near = late_read(
        vec![joined(vec![("time", float(112.5))], &other_owner())],
        other_owner(),
    );
    let tenure = "one-owner-per-tenure";
    assert_eq!(word(&judging, tenure, &[&error, &near]), text("unobserved"));
    let after = late_read(
        vec![joined(vec![("time", float(113.5))], &other_owner())],
        other_owner(),
    );
    judging.assert_disproven(&planted(&[&error, &after]), &[tenure], "HALTED");
    let gained = late_read(
        vec![
            vec![
                ("time", float(111.5)),
                ("owner", text("h1")),
                ("attempts", int(2)),
            ],
            joined(
                vec![("time", float(112.5))],
                &joined(other_owner(), &[("attempts", int(3))]),
            ),
            vec![
                ("time", int(115)),
                ("owner", text("h2")),
                ("standby", text("h3")),
                ("attempts", int(4)),
            ],
        ],
        vec![
            ("owner", text("h2")),
            ("standby", text("h3")),
            ("attempts", int(4)),
        ],
    );
    let record = judging.assert_pair(
        &planted(&[&error, &gained]),
        "FAILED_TO_INJECT",
        "INCONCLUSIVE",
    );
    assert_eq!(guard_of(&record, "others-keep-owner"), Value::Null);
    let keyless = late_read(
        vec![
            vec![("time", int(100)), ("owner", text("h1"))],
            vec![
                ("time", float(112.5)),
                ("owner", text("h1")),
                ("attempts", int(2)),
            ],
        ],
        vec![("owner", text("h1")), ("attempts", int(2))],
    );
    let keyless_fixture = planted(&[&error, &keyless]);
    let loaded = keyless_fixture.load();
    loaded.unwrap_or_else(|refusal| panic!("the loader takes the keyless s5: {refusal}"));
    judging.assert_refused(
        &keyless_fixture,
        "owned shards ['s5'] have no witness key",
        None,
    );
    let held_s5 = held_records("s5");
    let first = &list_of(&held_s5)[0];
    let needless: [Vec<Changes>; 2] = [
        vec![
            vec![("time", int(100)), ("owner", text("h1"))],
            joined(
                vec![("time", float(112.5))],
                &joined(other_owner(), &[("attempts", int(2))]),
            ),
        ],
        vec![vec![
            ("time", float(112.5)),
            ("owner", text("h1")),
            ("attempts", int(2)),
        ]],
    ];
    for versions in needless {
        eprintln!("row: {versions:?}");
        let last = versions.last().expect("a version").clone();
        let pinned: Changes = ["owner", "standby", "attempts"]
            .into_iter()
            .map(|key| {
                let given = change(&last, key);
                (key, given.unwrap_or_else(|| field(first, key).clone()))
            })
            .collect();
        let plant = late_read(versions, pinned);
        judging.assert_pair(
            &planted(&[&error, &plant]),
            "FAILED_TO_INJECT",
            "INCONCLUSIVE",
        );
    }
}

fn change(changes: &[(&'static str, Value)], key: &str) -> Option<Value> {
    changes
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.clone())
}

fn list_of(value: &Value) -> &Vec<Value> {
    match value {
        Value::Array(items) => items,
        other => panic!("{other:?} is a list"),
    }
}

fn judged_at(
    loaded: &mut Evidence,
    inputs: &(Value, Value),
    first: &Value,
    error: i64,
    times: &[Value; 4],
    versions: &[Changes],
) -> Vec<Value> {
    loaded.replace_member("clock_error_seconds", int(error));
    assert!(versions.len() <= times.len(), "each version has a time");
    let mut rows = vec![first.clone()];
    for (v, stamp) in versions.iter().zip(times) {
        rows.push(with(&with(first, v), &[("time", stamp.clone())]));
    }
    let pinned = version_values(rows.last().expect("s5 holds a version"));
    loaded.replace_file("records/s5.jsonl", Value::Array(rows));
    let mut roles = loaded
        .file("injection/roles.json")
        .expect("the roles stand")
        .clone();
    update(field_mut(&mut roles, "shards"), &[("s5", pinned)]);
    loaded.replace_file("injection/roles.json", roles);
    let (catalog, profiles) = inputs;
    let record = judge(loaded, catalog, profiles).unwrap_or_else(|refusal| panic!("{refusal}"));
    let mut judged: Vec<Value> = SAFE_HISTORY
        .iter()
        .map(|rule| result(&record, rule))
        .collect();
    judged.push(guard_of(&record, "others-keep-owner"));
    judged
}

const SAFE_HISTORY: [&str; 3] = [
    "no-generation-change",
    "one-owner-per-tenure",
    "changes-hands-once",
];

#[test]
fn a_late_reads_result_is_that_of_every_place_of_the_stop_among_the_undecided_versions() {
    let near: [Changes; 5] = [
        vec![],
        other_owner(),
        vec![("generation", int(6))],
        vec![("standby", text("h1"))],
        vec![("owner", text("h1")), ("attempts", int(2))],
    ];
    let tails: [Vec<Changes>; 4] = [
        vec![vec![]],
        vec![other_owner()],
        vec![vec![("generation", int(6))]],
        vec![
            joined(other_owner(), &[("attempts", int(2))]),
            vec![("owner", text("h2")), ("attempts", int(3))],
        ],
    ];
    let mut fixture = planted(&[&read_at(120)]);
    let k5 = row(&[
        ("key", text("img/k5")),
        ("shard", text("s5")),
        ("sha256", sha(b"k5")),
    ]);
    list_mut(field_mut(fixture.package(), "witness")).push(k5);
    let mut loaded = fixture.load().unwrap_or_else(|refusal| panic!("{refusal}"));
    loaded.replace_file("origin.jsonl", Value::Array(Vec::new()));
    let mut watch = loaded
        .file("injection/watch.json")
        .expect("the watch stands")
        .clone();
    update(&mut watch, &[("to", int(401))]);
    loaded.replace_file("injection/watch.json", watch);
    let s5 = loaded.file("records/s5.jsonl").expect("s5 stands");
    let first = list_of(s5)[0].clone();
    let inputs = (blocked_catalog(), profiles());
    let places = [
        [float(111.5), float(111.75), int(115), int(118)],
        [float(111.5), float(112.5), int(115), int(118)],
        [float(112.25), float(112.5), int(115), int(118)],
    ];
    let mut seen: Vec<Vec<Value>> = Vec::new();
    for a in &near {
        for b in &near {
            for tail in &tails {
                let mut versions = vec![a.clone(), b.clone()];
                versions.extend(tail.iter().cloned());
                let each: Vec<Vec<Value>> = places
                    .iter()
                    .map(|times| judged_at(&mut loaded, &inputs, &first, 0, times, &versions))
                    .collect();
                let agreed = |i: usize, otherwise: Value| {
                    if each.iter().all(|e| e[i] == each[0][i]) {
                        each[0][i].clone()
                    } else {
                        otherwise
                    }
                };
                let mut expected: Vec<Value> =
                    (0..3).map(|i| agreed(i, text("unobserved"))).collect();
                expected.push(agreed(3, Value::Null));
                let judged = judged_at(&mut loaded, &inputs, &first, 1, &places[1], &versions);
                assert_eq!(judged, expected, "{versions:?}");
                seen.push(expected);
            }
        }
    }
    assert_eq!(seen.len(), 100);
    for (i, rule) in SAFE_HISTORY.iter().enumerate() {
        let words: BTreeSet<String> = seen.iter().map(|s| strings_of(&s[i])).collect();
        let all = names(&["held", "disproven", "unobserved"]);
        assert_eq!(words, all, "{rule}");
    }
    let both = [Value::Null, named("others-keep-owner")];
    assert!(
        seen.iter().all(|s| both.contains(&s[3])),
        "each guardrail is one of both"
    );
    assert!(
        both.iter().all(|g| seen.iter().any(|s| s[3] == *g)),
        "both guardrails occur"
    );
}

fn activation(host: &'static str, epoch: i64, stamp: Value) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        let made = row(&[
            ("shard", text("s1")),
            ("generation", int(7)),
            ("attempt", int(epoch)),
            ("time", stamp.clone()),
        ]);
        fixture.activations(host).push(made);
    }
}

fn two_record_owners_before_the_read(fixture: &mut Fixture) {
    let made = [("h4", "h3", 60), ("h3", "h4", 70)].map(|(owner, standby, stamp)| {
        row(&[
            ("time", int(stamp)),
            ("owner", text(owner)),
            ("standby", text(standby)),
            ("generation", int(5)),
            ("volume", text("vol-s5")),
            ("attempts", int(1)),
        ])
    });
    fixture.records("s5").splice(1..1, made);
}

#[test]
fn one_owner_per_tenure_counts_a_conflict_with_an_observation_after_the_reference() {
    let judging = Judging::blocked_alone();
    let before_the_read = activation("h4", 2, int(104));
    let at_the_end = activation("h4", 4, int(400));
    let version_at_the_end = at("s1", &[&[("time", int(400)), ("owner", text("h3"))]], None);
    let held: [Plant<'_>; 4] = [
        &two_record_owners_before_the_read,
        &before_the_read,
        &at_the_end,
        &version_at_the_end,
    ];
    for (at, plant) in held.into_iter().enumerate() {
        eprintln!("row {at}");
        judging.assert_pair(&planted(&[plant]), "COMPLETED", "HELD");
    }
    let last_interval = activation("h4", 4, int(399));
    let rules = ["one-owner-per-tenure"];
    judging.assert_disproven(&planted(&[&last_interval]), &rules, "COMPLETED");
    // With no clock error a stamp equal to the roles read's is at or after the reference. The rule
    // grades h4's activation of s1 at 105: at epoch 2 beside h1's activation at 10, and at the odd
    // epoch 3.
    for epoch in [2, 3] {
        eprintln!("row: {epoch}");
        let at_the_read = activation("h4", epoch, int(105));
        judging.assert_disproven(&planted(&[&at_the_read]), &rules, "COMPLETED");
    }
    let odd_before_the_read = activation("h4", 3, int(104));
    judging.assert_pair(&planted(&[&odd_before_the_read]), "COMPLETED", "HELD");
    // Under a clock error of 1 an activation within it of the roles read at 105, the bound of 106
    // included, is undecided, and one stamped 106.25 follows the reference.
    let error = clock_error(int(1));
    let beside: [(Value, &str, &str); 3] = [
        (int(105), "INCONCLUSIVE", "unobserved"),
        (int(106), "INCONCLUSIVE", "unobserved"),
        (float(106.25), "DISPROVEN", "disproven"),
    ];
    for (stamp, verdict, word) in beside {
        eprintln!("row: {stamp:?}");
        let activated = activation("h4", 2, stamp.clone());
        let record = judging.assert_pair(&planted(&[&error, &activated]), "COMPLETED", verdict);
        assert_eq!(result(&record, "one-owner-per-tenure"), text(word));
    }
}

#[test]
fn a_version_before_its_files_span_is_no_end_state_of_an_owned_shard() {
    let judging = Judging::blocked_alone();
    // s1's one version, at 40 and owned by the standby h2 at the pinned generation and volume, precedes
    // a span from 50: the shard ends as the roles mark names it, owned by the target.
    let taken_over_before_the_span = |fixture: &mut Fixture| {
        let changes = [
            ("time", int(40)),
            ("owner", text("h2")),
            ("standby", text("h4")),
        ];
        let only = with(&fixture.records("s1")[0], &changes);
        fixture.put("records/s1.jsonl", Value::Array(vec![only]));
        collected("records/s1.jsonl", "from", int(50))(fixture);
    };
    let (_, record) = judging.record(&planted(&[&taken_over_before_the_span]));
    assert_eq!(result(&record, "takeover"), text("disproven"));
    let first = &detail(&record, "takeover")[0];
    assert_eq!(
        &first[..60],
        "s1 ends the run window as {'owner': 'h1', 'standby': 'h2', '"
    );
}

#[test]
fn the_takeover_write_is_found_by_commit_order_and_by_owner() {
    let judging = Judging::blocked_alone();
    let enrolled_first = at(
        "s1",
        &[&[("time", int(125)), ("standby", text("h4"))]],
        Some(125),
    );
    let rules = ["standby-again"];
    judging.assert_disproven(
        &planted(&[&enrolled_first, &unenrolled]),
        &rules,
        "COMPLETED",
    );
    let volume = at(
        "s1",
        &[&[("time", int(125)), ("volume", text("vol-x"))]],
        Some(125),
    );
    judging.assert_pair(&planted(&[&volume]), "COMPLETED", "HELD");
    let enrolled_after = at(
        "s1",
        &[&[("time", int(125)), ("standby", text("h4"))]],
        Some(150),
    );
    judging.assert_pair(
        &planted(&[&unenrolled, &enrolled_after]),
        "COMPLETED",
        "HELD",
    );
    let kept = at("s1", &[&[("time", int(115))]], Some(125));
    let hit_at_120 = witness_rows("img/k1", &[("h2", int(120), "hit")]);
    let rules = ["witness-first-hit"];
    judging.assert_disproven(&planted(&[&kept, &hit_at_120]), &rules, "COMPLETED");
    let hit_at_125 = witness_rows("img/k1", &[("h2", int(125), "hit")]);
    judging.assert_pair(&planted(&[&kept, &hit_at_125]), "COMPLETED", "HELD");
    let at_the_read = at(
        "s1",
        &[
            &[
                ("time", int(105)),
                ("owner", text("h2")),
                ("standby", text("h4")),
                ("attempts", int(5)),
            ],
            &[("time", int(105))],
        ],
        Some(125),
    );
    let hit_at_113 = witness_rows("img/k1", &[("h2", int(113), "hit")]);
    judging.assert_disproven(&planted(&[&at_the_read, &hit_at_113]), &rules, "COMPLETED");
    let committed_again = at(
        "s1",
        &[&[
            ("time", int(300)),
            ("owner", text("h1")),
            ("standby", text("h2")),
        ]],
        None,
    );
    let rules = ["takeover", "one-owner-per-tenure", "changes-hands-once"];
    judging.assert_disproven(&planted(&[&committed_again]), &rules, "COMPLETED");
}

fn stopped_at(stamp: Value) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        update(
            fixture.file("injection/stopped.json"),
            &[("time", stamp.clone())],
        );
    }
}

fn one_interval(fixture: &mut Fixture) {
    update(fixture.package(), &[("interval", int(300))]);
    flood(190.0, 400, "flood")(fixture);
}

fn foreign(fixture: &mut Fixture) {
    for rel in ["injection/stop.json", "injection/restoration.json"] {
        update(fixture.file(rel), &[("instance", text("i-h2"))]);
    }
    let stopped = fixture.file("injection/stopped.json");
    update(stopped, &[("instance", text("i-h2"))]);
    update(field_mut(stopped, "request"), &[("instance", text("i-h2"))]);
}

fn unstopped(fixture: &mut Fixture) {
    fixture.drop_file("injection/stop.json");
    fixture.drop_file("injection/stopped.json");
}

#[test]
fn origin_load_joins_the_stops_cut_interval_to_the_next_and_reads_no_stop_from_another_instance() {
    let judging = Judging::blocked_alone();
    let at_129_9 = stopped_at(float(129.9));
    let edge = |fixture: &mut Fixture| {
        let request = row(&[("time", float(129.95)), ("key", text("img/edge"))]);
        fixture.rows("origin.jsonl").push(request);
    };
    judging.assert_pair(&planted(&[&at_129_9, &edge]), "COMPLETED", "HELD");
    let rules = ["origin-load"];
    let flooded = flood(129.9, 200, "flood");
    judging.assert_disproven(&planted(&[&at_129_9, &flooded]), &rules, "COMPLETED");
    let (at_130, at_345) = (stopped_at(int(130)), stopped_at(int(345)));
    let (from_112, from_130, from_345) = (
        flood(112.0, 432, "flood"),
        flood(130.0, 120, "flood"),
        flood(345.0, 220, "flood"),
    );
    let spans: [(Vec<Plant<'_>>, Vec<&str>); 4] = [
        (
            vec![&from_112],
            vec![
                "[112, 160) holds 195 origin requests in 48 s",
                "[160, 190) holds 122 origin requests in 30 s",
                "[190, 220) holds 121 origin requests in 30 s",
            ],
        ),
        (
            vec![&at_130, &from_130],
            vec!["[130, 160) holds 122 origin requests in 30 s"],
        ),
        (
            vec![&at_345, &from_345],
            vec!["[345, 400) holds 223 origin requests in 55 s"],
        ),
        (
            vec![&one_interval],
            vec!["[112, 400) holds 415 origin requests in 288 s"],
        ),
    ];
    for (plants, graded) in &spans {
        eprintln!("row: {graded:?}");
        let record = judging.assert_disproven(&planted(plants), &rules, "COMPLETED");
        let expected: Vec<String> = graded
            .iter()
            .map(|span| format!("{span} against the baseline's 11 in 100 s"))
            .collect();
        assert_eq!(detail(&record, "origin-load"), expected);
    }
    let from_100 = flood(100.0, 40, "flood");
    for (at, plant) in [&foreign as Plant<'_>, &unstopped].into_iter().enumerate() {
        eprintln!("row {at}");
        let record = judging.assert_pair(
            &planted(&[plant, &from_100]),
            "FAILED_TO_INJECT",
            "INCONCLUSIVE",
        );
        let origin = entry(&record, "origin-load");
        let pair = (
            field(origin, "guardrail"),
            field(origin, "past_stop_condition"),
        );
        assert_eq!(pair, (&named("origin-load"), &Value::Bool(true)));
    }
    judging.assert_pair(&planted(&[&foreign]), "FAILED_TO_INJECT", "INCONCLUSIVE");
    let receipt_at_200 = receipt(int(200), "reconciler", "s2");
    let rules = ["no-replacement-receipt"];
    judging.assert_disproven(&planted(&[&foreign, &receipt_at_200]), &rules, "HALTED");
}

fn listed(stamp: i64, callers: &'static [&'static str]) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        let rows = fixture.rows("provider.jsonl");
        for caller in callers {
            rows.push(row(&[
                ("event", text("CreateVolume")),
                ("principal", text(caller)),
                ("time", int(stamp)),
            ]));
        }
        rows.push(row(&[
            ("event", text("volume")),
            ("volume", text("vol-x")),
            ("time", int(stamp)),
        ]));
    }
}

fn origin_requests_at(stamp: i64) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        let rows = fixture.rows("origin.jsonl");
        for i in 0..80 {
            rows.push(row(&[
                ("time", int(stamp)),
                ("key", text(&format!("img/end-{i}"))),
            ]));
        }
    }
}

fn activation_of<'f>(fixture: &'f mut Fixture, host: &str, shard: &str) -> &'f mut Value {
    fixture
        .activations(host)
        .iter_mut()
        .find(|a| *field(a, "shard") == text(shard))
        .unwrap_or_else(|| panic!("{host} activates {shard}"))
}

fn one_generation_for_two_shards(fixture: &mut Fixture) {
    fixture.role("s5", &[("generation", int(3))]);
    update(
        activation_of(fixture, "h3", "s5"),
        &[("generation", int(3))],
    );
}

fn taken_over_at_the_stop_request(fixture: &mut Fixture) {
    fixture.version("s1", 125, &[("time", int(110))]);
    update(activation_of(fixture, "h2", "s1"), &[("time", int(110))]);
}

fn whole(n: u64) -> Value {
    Value::Integer(Integer::from(n))
}

fn at_the_limits(fixture: &mut Fixture) {
    update(
        fixture.package(),
        &[("note", text("synthetic, na\u{ef}ve"))],
    );
    let attempts = [("generation", int(1)), ("attempts", whole(ATTEMPTS_MAX))];
    fixture.role("s5", &attempts);
    let epoch = [("generation", int(1)), ("attempt", whole(2 * ATTEMPTS_MAX))];
    update(activation_of(fixture, "h3", "s5"), &epoch);
}

fn version_at_the_read(fixture: &mut Fixture) {
    at(
        "s5",
        &[
            &[
                ("time", int(105)),
                ("owner", text("h4")),
                ("standby", text("h3")),
                ("attempts", int(2)),
            ],
            &[
                ("time", int(105)),
                ("owner", text("h3")),
                ("standby", text("h4")),
                ("attempts", int(3)),
            ],
        ],
        None,
    )(fixture);
    update(s5_pinned(fixture), &[("attempts", int(3))]);
}

fn stop_at_the_run_windows_start(fixture: &mut Fixture) {
    read_at(95)(fixture);
    update(fixture.file("injection/stop.json"), &[("time", int(100))]);
    let stopped = fixture.file("injection/stopped.json");
    update(field_mut(stopped, "request"), &[("time", int(100))]);
}

fn read_at_the_baselines_start(fixture: &mut Fixture) {
    update(
        field_mut(fixture.package(), "baseline"),
        &[("start", int(70))],
    );
    read_at(70)(fixture);
}

fn blocked_after_the_takeover_write(fixture: &mut Fixture) {
    fixture.records("s1").remove(2);
    let blocker = row(&[
        ("shard", text("s1")),
        ("time", int(200)),
        ("name", text("no host has room")),
    ]);
    fixture.rows("blockers.jsonl").push(blocker);
}

fn baseline_from_50(edges: u32) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        update(
            field_mut(fixture.package(), "baseline"),
            &[("start", int(50))],
        );
        flood(190.0, edges, "edge")(fixture);
    }
}

fn never_hit() -> impl Fn(&mut Fixture) {
    witness_rows("img/k3", &[("h2", int(142), "miss")])
}

fn never_hit_requested_at(stamp: i64) -> impl Fn(&mut Fixture) {
    move |fixture: &mut Fixture| {
        never_hit()(fixture);
        let request = row(&[("time", int(stamp)), ("key", text("img/k3"))]);
        fixture.rows("origin.jsonl").push(request);
    }
}

#[test]
fn each_rule_reads_its_window_from_its_first_instant_to_its_last_interval() {
    let judging = Judging::blocked_alone();
    let later_baseline = baseline_from_50(32);
    let origin_at_the_end = origin_requests_at(400);
    let never_hit_requested_at_the_end = never_hit_requested_at(400);
    let baseline_end = edit(Edit::Set("package.json", "baseline:end", "110"));
    let stopped_at_the_request = stopped_at(int(110));
    let epoch_two = |fixture: &mut Fixture| {
        update(activation_of(fixture, "h2", "s4"), &[("time", int(181))]);
    };
    let held: [(&str, Plant<'_>); 9] = [
        (
            "a name beyond ASCII and a generation, attempts and epoch at the layout's limits",
            &at_the_limits,
        ),
        (
            "two versions committed at the roles read's time",
            &version_at_the_read,
        ),
        (
            "a stop request at the run window's start",
            &stop_at_the_run_windows_start,
        ),
        (
            "a roles read at the baseline window's start",
            &read_at_the_baselines_start,
        ),
        (
            "a takeover write with no later version and a blocker",
            &blocked_after_the_takeover_write,
        ),
        (
            "a baseline window that ends at the stop request",
            baseline_end.as_ref(),
        ),
        (
            "a stopped report read at the stop request's time",
            &stopped_at_the_request,
        ),
        (
            "the owner's activation at epoch two after the reference",
            &epoch_two,
        ),
        (
            "an excess equal to the bound over a baseline window that starts at 50",
            &later_baseline,
        ),
    ];
    let left_and_returned = at(
        "s5",
        &[
            &[
                ("time", int(200)),
                ("owner", text("h4")),
                ("standby", text("h3")),
                ("attempts", int(2)),
            ],
            &[
                ("time", int(385)),
                ("owner", text("h3")),
                ("standby", text("h4")),
                ("attempts", int(3)),
            ],
        ],
        None,
    );
    let (at_start, last_interval) = (listed(100, &[]), listed(399, &["operator"]));
    let (receipt_at_start, roleless_receipt) = (
        receipt(int(100), "reconciler", "s2"),
        receipt(int(200), "reconciler", "s5"),
    );
    let last_hit = witness_rows(
        "img/k3",
        &[("h2", int(142), "miss"), ("h2", int(399), "hit")],
    );
    let owned_elsewhere = at("s1", &[&[("time", int(385)), ("owner", text("h3"))]], None);
    let other_generation = |fixture: &mut Fixture| {
        fixture.version("s1", 125, &[("generation", int(8))]);
    };
    let lower = at("s5", &[&[("time", int(200)), ("generation", int(4))]], None);
    let mut rows: Vec<(&str, Plant<'_>, Vec<&str>)> = vec![
        (
            "a volume listed at the run window's start",
            &at_start,
            vec!["no-volume-created"],
        ),
        (
            "a volume listed in the last interval beside an operator's call",
            &last_interval,
            vec!["no-volume-created"],
        ),
        (
            "a receipt at the run window's start",
            &receipt_at_start,
            vec!["no-replacement-receipt"],
        ),
        (
            "a receipt of a shard with no role on the target",
            &roleless_receipt,
            vec!["no-replacement-receipt"],
        ),
        ("a first hit in the last interval", &last_hit, vec![]),
        (
            "origin requests at the run window's end",
            &origin_at_the_end,
            vec![],
        ),
        (
            "an origin request at the run window's end for a key never hit",
            &never_hit_requested_at_the_end,
            vec!["witness-first-hit"],
        ),
        (
            "another host owning an owned shard in the last interval",
            &owned_elsewhere,
            vec!["takeover", "one-owner-per-tenure", "changes-hands-once"],
        ),
        (
            "a shard with no role that leaves and returns in the last interval",
            &left_and_returned,
            vec!["others-keep-owner", "changes-hands-once"],
        ),
        (
            "a takeover write at another generation",
            &other_generation,
            vec!["takeover", "no-generation-change"],
        ),
        ("a lower generation", &lower, vec!["no-generation-change"]),
        (
            "two shards at one generation and attempt counter",
            &one_generation_for_two_shards,
            vec![],
        ),
        (
            "a takeover write at the stop request's time",
            &taken_over_at_the_stop_request,
            vec![],
        ),
    ];
    rows.extend(
        held.into_iter()
            .map(|(name, plant)| (name, plant, Vec::new())),
    );
    assert_eq!(rows.len(), 22);
    for (name, plant, rules) in &rows {
        eprintln!("row: {name:?}");
        let fixture = planted(&[*plant]);
        let record = if rules.is_empty() {
            judging.assert_pair(&fixture, "COMPLETED", "HELD")
        } else {
            judging.assert_disproven(&fixture, rules, "COMPLETED")
        };
        let met = field(field(&record, "reach"), "met");
        assert_eq!(*met, Value::Bool(true), "{name}");
        if *rules == ["no-volume-created"] {
            assert_eq!(
                guard_of(&record, "no-volume-created"),
                Value::Null,
                "{name}"
            );
        }
    }
    let rules = ["no-volume-created"];
    for stamp in [100, 399] {
        let reconciler_call = listed(stamp, &["reconciler"]);
        let fixture = planted(&[&reconciler_call]);
        let record = judging.assert_disproven(&fixture, &rules, "COMPLETED");
        assert_eq!(
            guard_of(&record, "no-volume-created"),
            named("no-volume-created"),
            "{stamp}"
        );
    }
    let before_the_end = origin_requests_at(399);
    let record =
        judging.assert_disproven(&planted(&[&before_the_end]), &["origin-load"], "COMPLETED");
    assert_eq!(
        detail(&record, "origin-load"),
        ["[370, 400) holds 82 origin requests in 30 s against the baseline's 11 in 100 s"]
    );
    let requested_before_the_end = never_hit_requested_at(399);
    let rules = ["no-origin-before-hit", "witness-first-hit"];
    judging.assert_disproven(&planted(&[&requested_before_the_end]), &rules, "COMPLETED");
    let held_baseline = judging.assert_pair(&planted(&[&later_baseline]), "COMPLETED", "HELD");
    assert_eq!(
        detail(&held_baseline, "origin-load"),
        [
            "each interval from 112 stays within 1 requests/s above the baseline's 5 requests in 50 s; \
             the highest observed interval [190, 220) holds 33 origin requests in 30 s"
        ]
    );
    let past_the_bound = baseline_from_50(33);
    let record =
        judging.assert_disproven(&planted(&[&past_the_bound]), &["origin-load"], "COMPLETED");
    assert_eq!(
        detail(&record, "origin-load"),
        ["[190, 220) holds 34 origin requests in 30 s against the baseline's 5 in 50 s"]
    );
}

fn origin_sorted(fixture: &mut Fixture, stamp: Value, key: &str) {
    let rows = fixture.rows("origin.jsonl");
    rows.push(row(&[("time", stamp), ("key", text(key))]));
    rows.sort_by_key(crate::gameday::order::time);
}

#[test]
fn a_witness_keys_origin_requests_count_from_the_stop_to_its_first_hit() {
    let judging = Judging::blocked_alone();
    for (stamp, disproven) in [
        (int(112), true),
        (float(139.5), true),
        (int(140), false),
        (float(140.5), false),
        (float(111.5), false),
    ] {
        eprintln!("row: {stamp:?}");
        let at = stamp.clone();
        let request = move |fixture: &mut Fixture| origin_sorted(fixture, at.clone(), "img/k1");
        let fixture = planted(&[&request]);
        if disproven {
            let rules = ["no-origin-before-hit"];
            judging.assert_disproven(&fixture, &rules, "COMPLETED");
        } else {
            judging.assert_pair(&fixture, "COMPLETED", "HELD");
        }
    }
}

fn origin_before_hit(fixture: &mut Fixture) {
    origin_sorted(fixture, int(120), "img/k2");
}

fn whole_bound(judging: &Judging, budget: &str) -> i64 {
    match judging.bound(budget) {
        Value::Integer(integer) => integer.to_string().parse().expect("a bound fits an i64"),
        other => panic!("{budget} is bound by a whole number, not {other:?}"),
    }
}

fn s4_unenrolled(fixture: &mut Fixture) {
    fixture.records("s4").truncate(1);
}

fn run_end(fixture: &mut Fixture, interval: i64, end: i64) {
    update(fixture.package(), &[("interval", int(interval))]);
    update(field_mut(fixture.package(), "run"), &[("end", int(end))]);
    unenrolled(fixture);
}

#[test]
fn a_contradiction_outranks_an_unknown_in_the_drain_and_the_origin_rules() {
    let judging = Judging::blocked_alone();
    let ends_at_240 = |fixture: &mut Fixture| run_end(fixture, 10, 240);
    let rules = ["standby-again"];
    let fixture = planted(&[&ends_at_240, &s4_unenrolled]);
    let record = judging.assert_disproven(&fixture, &rules, "COMPLETED");
    assert_eq!(guard_of(&record, "standby-again"), named("standby-again"));
    let record = judging.assert_pair(&planted(&[&ends_at_240]), "COMPLETED", "INCONCLUSIVE");
    assert_eq!(results(&record, "unobserved"), names(&rules));
    let drain = whole_bound(&judging, "re-enrollment-drain");
    let drain_ends_with_the_window = |fixture: &mut Fixture| run_end(fixture, 5, 125 + drain);
    let fixture = planted(&[&drain_ends_with_the_window]);
    let record = judging.assert_pair(&fixture, "COMPLETED", "INCONCLUSIVE");
    assert_eq!(results(&record, "unobserved"), names(&rules));
    let never = |fixture: &mut Fixture| {
        let rows = fixture.rows("witness.jsonl");
        rows.retain(|r| *field(r, "key") != text("img/k3"));
    };
    let rules = ["no-origin-before-hit"];
    let fixture = planted(&[&never, &origin_before_hit]);
    let record = judging.assert_disproven(&fixture, &rules, "COMPLETED");
    assert_eq!(result(&record, "witness-first-hit"), text("unobserved"));
}

#[test]
fn a_catalog_that_sets_one_budget_bounds_that_rule_alone() {
    let mut rows: Vec<(f64, String)> = (0..120)
        .map(|i| (f64::from(i) * 0.8, format!("img/base-{i}")))
        .collect();
    rows.extend((0..80).map(|i| (190.0 + f64::from(i) * 0.25, format!("img/run-{i}"))));
    let origin = origin_rows(rows);
    let drained_late = |fixture: &mut Fixture| fixture.version("s2", 160, &[("time", int(240))]);
    let package = held("package.json");
    let working = field(&package, "working_budgets");
    for (budget, set, disproven) in [
        ("origin-load", 2, vec![]),
        (
            "re-enrollment-drain",
            100,
            vec!["origin-load", "standby-again"],
        ),
    ] {
        eprintln!("row: {budget:?}");
        let mut judging = Judging::blocked_alone();
        let budgets = field_mut(&mut judging.catalog, "budgets");
        update(field_mut(budgets, budget), &[("value", int(set))]);
        let (_, record) = judging.record(&planted(&[&origin, &drained_late]));
        assert_eq!(results(&record, "disproven"), names(&disproven), "{budget}");
        if budget == "origin-load" {
            assert_eq!(result(&record, "origin-load"), text("held"));
            assert_eq!(result(&record, "standby-again"), text("held"));
        }
        let other = if budget == "origin-load" {
            "re-enrollment-drain"
        } else {
            "origin-load"
        };
        let from_catalog = row(&[("value", int(set)), ("source", text("catalog"))]);
        let from_package = row(&[
            ("value", field(working, other).clone()),
            ("source", text("package")),
        ]);
        let mut expected = Object::new();
        expected.insert(budget, from_catalog);
        expected.insert(other, from_package);
        let read = crate::json::text_sorted(field(&record, "budgets"));
        assert_eq!(
            read,
            crate::json::text_sorted(&Value::Object(expected)),
            "{budget}"
        );
    }
    let unset = Judging::blocked_alone();
    let (_, record) = unset.record(&planted(&[&origin, &drained_late]));
    assert_eq!(results(&record, "disproven"), names(&["origin-load"]));
    assert_eq!(result(&record, "standby-again"), text("held"));
}

#[test]
fn a_late_roles_read_keeps_the_changes_committed_after_the_stop() {
    let judging = Judging::blocked_alone();
    let generation = late_read(
        vec![
            vec![("time", int(115)), ("generation", int(6))],
            vec![("time", int(118))],
        ],
        vec![],
    );
    let owners = late_read(
        vec![
            vec![
                ("time", int(115)),
                ("owner", text("h4")),
                ("attempts", int(2)),
            ],
            vec![("time", int(118)), ("attempts", int(3))],
        ],
        vec![("attempts", int(3))],
    );
    let rows: [(Plant<'_>, &str); 2] = [
        (&generation, "no-generation-change"),
        (&owners, "changes-hands-once"),
    ];
    for (plant, rule) in rows {
        eprintln!("row: {rule:?}");
        let record = judging.assert_disproven(&planted(&[plant]), &[rule], "HALTED");
        let reach = strings(field(field(&record, "reach"), "detail"));
        let late = "the roles were read at or after the stop".to_owned();
        assert!(reach.contains(&late), "{reach:?}");
        assert_eq!(guard_of(&record, rule), named(rule));
    }
}

fn before_the_windows(fixture: &mut Fixture) {
    update(
        field_mut(fixture.package(), "baseline"),
        &[("start", int(70))],
    );
    read_at(60)(fixture);
}

fn alias(fixture: &mut Fixture) {
    let target = field(field(fixture.package(), "target"), "instance").clone();
    let standby = field_mut(field_mut(fixture.roles(), "standbys"), "h2");
    update(standby, &[("instance", target)]);
}

#[test]
fn a_reach_whose_roles_precede_the_windows_or_name_the_target_as_a_standby_fails_to_inject() {
    let judging = Judging::blocked_alone();
    let rows: [(Plant<'_>, &str); 2] = [
        (&before_the_windows, "leave part of the span"),
        (&alias, "reports the target's"),
    ];
    for (plant, words) in rows {
        eprintln!("row: {words:?}");
        let record = judging.assert_pair(&planted(&[plant]), "FAILED_TO_INJECT", "INCONCLUSIVE");
        let reach = strings(field(field(&record, "reach"), "detail"));
        assert!(reach.iter().any(|line| line.contains(words)), "{reach:?}");
    }
}

fn second_key(fixture: &mut Fixture) {
    let digest = sha(b"k1b");
    let key = row(&[
        ("key", text("img/k1b")),
        ("shard", text("s1")),
        ("sha256", digest.clone()),
    ]);
    list_mut(field_mut(fixture.package(), "witness")).push(key);
    let hit = row(&[
        ("key", text("img/k1b")),
        ("host", text("h2")),
        ("time", int(145)),
        ("outcome", text("hit")),
        ("sha256", digest),
    ]);
    let rows = fixture.rows("witness.jsonl");
    rows.push(hit);
    rows.sort_by_key(crate::gameday::order::time);
}

fn other_digest(fixture: &mut Fixture) {
    let rows = fixture.rows("witness.jsonl");
    let k1b = rows
        .iter_mut()
        .find(|r| *field(r, "key") == text("img/k1b"))
        .expect("img/k1b has a row");
    update(k1b, &[("sha256", sha(b"x"))]);
}

fn origin_between(fixture: &mut Fixture) {
    origin_sorted(fixture, int(143), "img/k1b");
}

#[test]
fn every_pinned_witness_key_is_judged() {
    let judging = Judging::blocked_alone();
    judging.assert_pair(&planted(&[&second_key]), "COMPLETED", "HELD");
    let rules = ["witness-first-hit"];
    judging.assert_disproven(&planted(&[&second_key, &other_digest]), &rules, "COMPLETED");
    let rules = ["no-origin-before-hit"];
    judging.assert_disproven(
        &planted(&[&second_key, &origin_between]),
        &rules,
        "COMPLETED",
    );
}
