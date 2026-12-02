use std::path::PathBuf;
use std::sync::LazyLock;

use super::*;
use crate::hit_gate::Kind;
use crate::json::Object;
use crate::measurement_frame::edits_support::{name, string};
use crate::measurement_frame::test_support::{items, members};
use crate::readiness::check_pins;
use crate::readiness::record_support::{CONTEXT, admitted_rows, context};

const ROWS: &str = include_str!("pin_recorded.json");

static DOCUMENT: LazyLock<Object> =
    LazyLock::new(|| admitted_rows(ROWS, CONTEXT).unwrap_or_else(|why| panic!("{why}")));

fn committed() -> &'static str {
    text_of(
        DOCUMENT
            .get("record")
            .expect("the rows file holds the record"),
    )
}

fn text_of(value: &Value) -> &str {
    string(value).to_str().expect("a recorded text is UTF-8")
}

fn rows() -> &'static [Value] {
    items(DOCUMENT.get("rows").expect("the rows file holds its rows"))
}

fn row(named: &str) -> &'static Value {
    rows()
        .iter()
        .find(|row| name(row) == named)
        .unwrap_or_else(|| panic!("the rows hold {named}"))
}

fn of_case(case: &str) -> Vec<&'static Value> {
    let found: Vec<_> = rows()
        .iter()
        .filter(
            |row| matches!(members(row).get("case"), Some(Value::String(named)) if *named == case),
        )
        .collect();
    assert!(!found.is_empty(), "the rows hold the case {case}");
    found
}

/// `text` with each `[find, replace]` of `steps` applied in turn, where `find` stands once in the text
/// it is applied to.
fn replaced(text: &str, steps: &Value) -> String {
    let mut text = text.to_owned();
    for step in items(steps) {
        let [find, replace] = items(step) else {
            panic!("a step is a pair, not {step:?}");
        };
        let (find, replace) = (text_of(find), text_of(replace));
        assert_eq!(text.matches(find).count(), 1, "{find:?} stands once");
        text = text.replacen(find, replace, 1);
    }
    text
}

fn record_text(row: &Value) -> String {
    match members(row).get("record").expect("a row holds its record") {
        Value::String(whole) => whole.to_str().expect("a record is UTF-8").to_owned(),
        steps => replaced(committed(), steps),
    }
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("a byte in hexadecimal"))
        .collect()
}

fn record_bytes(row: &Value) -> Vec<u8> {
    let text = record_text(row);
    let row = members(row);
    let mut data = match row.get("encoding").map(string) {
        None => text.into_bytes(),
        Some(code) if *code == "utf-16-le" => {
            text.encode_utf16().flat_map(u16::to_le_bytes).collect()
        }
        Some(code) if *code == "utf-16" => [0xff, 0xfe]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect(),
        Some(code) if *code == "utf-32-le" => text
            .chars()
            .flat_map(|c| u32::from(c).to_le_bytes())
            .collect(),
        Some(other) => panic!("no encoding {other}"),
    };
    if let Some(step) = row.get("bytes") {
        let [find, replace] = items(step) else {
            panic!("a byte step is a pair");
        };
        let find = text_of(find).as_bytes();
        let at: Vec<_> = data
            .windows(find.len())
            .enumerate()
            .filter(|(_, w)| *w == find)
            .collect();
        assert_eq!(at.len(), 1, "the byte step's text stands once");
        let at = at[0].0;
        data.splice(at..at + find.len(), hex(text_of(replace)));
    }
    data
}

fn files(row: &Value) -> Vec<(&'static str, Option<Vec<u8>>)> {
    let stand_ins = members(
        DOCUMENT
            .get("files")
            .expect("the rows file holds the files"),
    );
    let given = members(members(row).get("files").expect("a row holds its files"));
    PINS.iter()
        .map(|(key, ..)| {
            let held = given
                .get(key)
                .or_else(|| stand_ins.get(key))
                .expect("a stand-in of each pin");
            let data = match held {
                Value::Null => None,
                text => Some(text_of(text).as_bytes().to_vec()),
            };
            (*key, data)
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Pinned(String, Vec<(String, String)>),
    Refused(String),
    Fault,
}

fn outcome(found: Result<Pinned, Refusal>) -> Outcome {
    match found {
        Ok((text, changed)) => Outcome::Pinned(
            text,
            changed
                .into_iter()
                .map(|(key, digest)| (key.to_owned(), digest))
                .collect(),
        ),
        Err(refusal) if refusal.kind() == Kind::Refused => {
            Outcome::Refused(refusal.sentence().to_string())
        }
        Err(_) => Outcome::Fault,
    }
}

fn recorded(row: &Value, expected: &Object) -> Outcome {
    if let Some(sentence) = expected.get("refusal") {
        return Outcome::Refused(text_of(sentence).to_owned());
    }
    if expected.get("fault").is_some() {
        return Outcome::Fault;
    }
    let after = replaced(
        &record_text(row),
        expected.get("text").expect("a pinned row holds its text"),
    );
    assert_eq!(
        python::hexdigest(after.as_bytes()),
        text_of(
            expected
                .get("sha256")
                .expect("a pinned row holds its digest")
        ),
        "{}: the steps give the text the script returned",
        name(row)
    );
    let changed = items(
        expected
            .get("changed")
            .expect("a pinned row holds its changed pins"),
    )
    .iter()
    .map(|pair| match items(pair) {
        [key, digest] => (text_of(key).to_owned(), text_of(digest).to_owned()),
        other => panic!("a changed pin is a pair, not {other:?}"),
    })
    .collect();
    Outcome::Pinned(after, changed)
}

fn wanted(row: &Value) -> Outcome {
    let row_members = members(row);
    let expected = row_members
        .get("library")
        .or_else(|| row_members.get("expected"));
    recorded(row, members(expected.expect("a row records its outcome")))
}

fn script(row: &Value) -> Outcome {
    recorded(
        row,
        members(
            members(row)
                .get("expected")
                .expect("a row records its outcome"),
        ),
    )
}

/// `through_spans` runs the row's record through [`rewritten`] with the spans of [`pin_spans`], each pin
/// that the row's `spans` names taking the span of the pin it maps to.
fn through_spans(row: &Value, given: &Object) -> Result<Pinned, Refusal> {
    let data = record_bytes(row);
    let files = files(row);
    let record = recovery_packages::parse(&data, &Text::from(SUBJECT)).expect("the record is JSON");
    let pins = member(&record, "pins").expect("the record holds pins");
    let digests: Vec<_> = pin_digests(pins, &files, &PINS)
        .collect::<Result<_, _>>()
        .expect("the pins agree");
    let text = std::str::from_utf8(&data).expect("the record is ASCII");
    let found = pin_spans(text).expect("the walk finds the pins");
    let mut spans = found.clone();
    for (key, other) in given.iter() {
        let span = found
            .iter()
            .find(|(name, _)| name == string(other))
            .expect("the other pin's span")
            .1
            .clone();
        let at = spans
            .iter()
            .position(|(name, _)| name == key)
            .expect("the pin's span");
        spans[at].1 = span;
    }
    let changed = changed_pins(pins, &digests)?;
    rewritten(text, &spans, &changed, record.clone(), &digests).map(|text| (text, changed))
}

fn found(row: &Value) -> Outcome {
    outcome(match members(row).get("spans") {
        Some(given) => through_spans(row, members(given)),
        None => pinned(&record_bytes(row), &files(row)),
    })
}

fn assert_row(row: &Value) {
    assert_eq!(found(row), wanted(row), "{}", name(row));
}

fn checked(data: &[u8], files: Vec<(&'static str, Option<Vec<u8>>)>) -> Option<String> {
    let Value::Object(record) =
        recovery_packages::parse(data, &Text::from(SUBJECT)).expect("the record is JSON")
    else {
        panic!("the record is an object");
    };
    let mut ctx = context(PathBuf::new());
    ctx.files = files;
    check_pins(&record, &ctx)
        .err()
        .map(|refusal| refusal.sentence().to_string())
}

fn text_after(row: &Value) -> String {
    match found(row) {
        Outcome::Pinned(text, _) => text,
        other => panic!("{} is pinned, not {other:?}", name(row)),
    }
}

fn changed_keys(row: &Value) -> Vec<String> {
    match found(row) {
        Outcome::Pinned(_, changed) => changed.into_iter().map(|(key, _)| key).collect(),
        other => panic!("{} is pinned, not {other:?}", name(row)),
    }
}

#[test]
fn each_row_gives_the_recorded_outcome_beside_its_control() {
    assert_eq!(rows().len(), 63);
    for each in rows() {
        assert_row(each);
        if let Some(control) = members(each).get("control") {
            let control = row(text_of(control));
            assert_ne!(
                script(each),
                script(control),
                "{} differs from its control",
                name(each)
            );
        }
    }
}

#[test]
fn the_rows_file_names_the_recorded_context_and_holds_its_inputs() {
    let head = members(
        DOCUMENT
            .get("recorded")
            .expect("the rows file holds its head"),
    );
    assert_eq!(
        head.get("python").map(string).map(|t| t.to_string()),
        Some("3.9.25".to_owned())
    );
    for key in ["script", "command", "program"] {
        assert!(
            matches!(head.get(key), Some(Value::String(_))),
            "the head names its {key}"
        );
    }
    let stand_ins = members(
        DOCUMENT
            .get("files")
            .expect("the rows file holds the files"),
    );
    let keys: Vec<_> = stand_ins.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(
        keys,
        PINS.iter()
            .map(|(key, ..)| (*key).to_owned())
            .collect::<Vec<_>>()
    );
    assert!(committed().is_ascii() && committed().matches("\"pins\"").count() == 1);
    assert!(ROWS.len() < 1 << 20);
}

#[test]
fn a_wrong_pin_fails_check_and_the_pin_the_command_writes_passes() {
    let rows = of_case("a_wrong_pin_fails_check_and_the_pin_the_command_writes_passes");
    assert_eq!(rows.len(), PINS.len());
    for (each, (key, path, _)) in rows.into_iter().zip(PINS) {
        assert_row(each);
        let check = members(
            members(each)
                .get("check")
                .expect("the row records the check"),
        );
        let refused = checked(&record_bytes(each), files(each));
        assert_eq!(
            refused,
            Some(format!(
                "malformed readiness record: pin {key} is not the SHA-256 of {path}"
            ))
        );
        assert_eq!(refused.as_deref(), check.get("before").map(text_of));
        let after = text_after(each);
        assert_eq!(checked(after.as_bytes(), files(each)), None);
        assert_eq!(check.get("after"), Some(&Value::Null));
        assert_eq!(changed_keys(each), [key]);
        let right = if key == "alarms_sha256" {
            "every pin at its digest"
        } else {
            "the base record"
        };
        assert_eq!(after, record_text(row(right)), "{key}");
    }
}

#[test]
fn pin_changes_no_byte_of_a_record_whose_pins_are_right() {
    let rows = of_case("pin_changes_no_byte_of_a_record_whose_pins_are_right");
    assert_eq!(rows.len(), 2);
    for each in rows
        .into_iter()
        .chain([row("a right pin spelled with an escape")])
    {
        assert_row(each);
        assert_eq!(
            found(each),
            Outcome::Pinned(record_text(each), Vec::new()),
            "{}",
            name(each)
        );
    }
    let null = record_text(row("the base record"));
    assert!(null.contains("\"alarms_sha256\": null"));
    assert!(
        files(row("the base record"))[5].1.is_some(),
        "the null pin's file exists"
    );
}

#[test]
fn pin_writes_every_pin_check_reads() {
    let [each] = of_case("pin_writes_every_pin_check_reads")[..] else {
        panic!("one row writes every pin");
    };
    assert_row(each);
    let check = members(
        members(each)
            .get("check")
            .expect("the row records the check"),
    );
    let refused = checked(&record_bytes(each), files(each));
    assert!(refused.is_some());
    assert_eq!(refused.as_deref(), check.get("before").map(text_of));
    let after = text_after(each);
    assert_eq!(checked(after.as_bytes(), files(each)), None);
    assert_eq!(changed_keys(each), PINS.map(|(key, ..)| key));
    assert_eq!(after, record_text(row("every pin at its digest")));
    let pins = member(
        &recovery_packages::parse(&record_bytes(each), &Text::from(SUBJECT)).expect("JSON"),
        "pins",
    )
    .cloned()
    .expect("the record holds pins");
    let kinds: std::collections::HashSet<_> = match pins {
        Value::Object(pins) => pins
            .into_members()
            .map(|(_, pin)| std::mem::discriminant(&pin))
            .collect(),
        other => panic!("the pins are an object, not {other:?}"),
    };
    assert_eq!(kinds.len(), 5);
    assert!(kinds.contains(&std::mem::discriminant(&Value::Bool(false))));
}

#[test]
fn each_pin_is_written_from_the_bytes_its_own_file_holds() {
    let rows = of_case("each_pin_is_written_from_the_bytes_its_own_file_holds");
    assert_eq!(rows.len(), PINS.len());
    let every = record_text(row("every pin at its digest"));
    for (each, (key, ..)) in rows.into_iter().zip(PINS) {
        assert_row(each);
        let data = files(each)
            .into_iter()
            .find(|(name, _)| *name == key)
            .and_then(|(_, data)| data);
        let digest = python::hexdigest(&data.expect("the changed file stands"));
        let Outcome::Pinned(text, changed) = found(each) else {
            panic!("{key} is pinned");
        };
        assert_eq!(changed, [(key.to_owned(), digest.clone())]);
        let old = files(row("every pin at its digest"))
            .into_iter()
            .find(|(name, _)| *name == key)
            .and_then(|(_, data)| data)
            .map(|data| python::hexdigest(&data))
            .expect("the stand-in stands");
        assert_eq!(every.matches(old.as_str()).count(), 1);
        assert_eq!(text, every.replacen(old.as_str(), &digest, 1), "{key}");
    }
}

#[test]
fn an_absent_file_is_refused_unless_its_pin_reads_null_and_the_record_stays_as_it_was() {
    let rows = of_case(
        "an_absent_file_is_refused_unless_its_pin_reads_null_and_the_record_stays_as_it_was",
    );
    assert_eq!(rows.len(), 4);
    for each in &rows {
        assert_row(each);
    }
    let unpinned = row("the runbook index absent under a null pin");
    assert_eq!(changed_keys(unpinned), ["gamedays_sha256"]);
    assert!(text_after(unpinned).contains("\"runbooks_sha256\": null"));
    assert_eq!(
        found(row("a null pin of an always-pinned file")),
        Outcome::Refused(
            "malformed readiness record: pin acceptance_sha256 is null: \
             verification/measurement/acceptance.json is always pinned"
                .to_owned()
        )
    );
}

#[test]
fn pin_refuses_a_malformed_or_unwritable_record_and_leaves_it_as_it_was() {
    let rows = of_case("pin_refuses_a_malformed_or_unwritable_record_and_leaves_it_as_it_was");
    assert_eq!(rows.len(), 15);
    for each in rows {
        assert_row(each);
    }
    for (named, sentence) in [
        ("the text cut short", "readiness record is not JSON: "),
        ("a pin more", "malformed readiness record: pins are not "),
        (
            "a byte outside ASCII",
            "malformed readiness record: the record holds a byte outside ASCII",
        ),
        (
            "a byte outside ASCII and every pin right",
            "malformed readiness record: the record holds a byte outside ASCII",
        ),
        (
            "a span given another pin's span",
            "malformed readiness record: `pin` would change the record",
        ),
    ] {
        let Outcome::Refused(found) = found(row(named)) else {
            panic!("{named} is refused");
        };
        assert!(found.starts_with(sentence), "{named}: {found}");
    }
}

#[test]
fn check_and_pin_take_each_digest_from_one_function() {
    let mut pinned_rows = 0;
    for each in rows()
        .iter()
        .filter(|each| members(each).get("spans").is_none())
    {
        let Outcome::Pinned(text, changed) = found(each) else {
            continue;
        };
        pinned_rows += 1;
        assert_eq!(
            checked(text.as_bytes(), files(each)),
            None,
            "{}",
            name(each)
        );
        let before =
            recovery_packages::parse(&record_bytes(each), &Text::from(SUBJECT)).expect("JSON");
        let files = files(each);
        let digests: Vec<_> = pin_digests(member(&before, "pins").expect("pins"), &files, &PINS)
            .collect::<Result<_, _>>()
            .expect("the pins agree");
        let after = recovery_packages::parse(text.as_bytes(), &Text::from(SUBJECT)).expect("JSON");
        let pins = member(&after, "pins").expect("pins");
        for (key, digest) in &digests {
            let value = digest
                .clone()
                .map_or(Value::Null, |digest| Value::String(Text::from(digest)));
            assert!(
                python::equal(member(pins, key).expect("the pin"), &value),
                "{}: {key}",
                name(each)
            );
        }
        for (key, digest) in &changed {
            let given = digests
                .iter()
                .find(|(name, _)| name == key)
                .and_then(|(_, digest)| digest.as_ref());
            assert_eq!(given, Some(digest), "{}: {key}", name(each));
        }
    }
    assert_eq!(pinned_rows, 42);
}

#[test]
fn the_walk_reads_the_pins_as_the_reader_reads_the_record() {
    let rows = of_case("the_walk_reads_the_pins_as_the_reader_reads_the_record");
    assert_eq!(rows.len(), 24);
    for each in rows {
        assert_row(each);
    }
    for (named, value) in [
        ("a pin that is an object", "{\"sha256\": null}"),
        ("a pin that is an array", "[1, {\"a\": \"}\"}]"),
        ("a pin that is a number", "-1.5e3"),
    ] {
        let before = record_text(row(named));
        assert_eq!(before.matches(value).count(), 1, "{named}");
        let digest = python::hexdigest(
            files(row(named))[3]
                .1
                .as_deref()
                .expect("the game-day file stands"),
        );
        assert_eq!(
            found(row(named)),
            Outcome::Pinned(
                before.replacen(
                    value,
                    &json::line(&Value::String(Text::from(digest.as_str()))),
                    1
                ),
                vec![("gamedays_sha256".to_owned(), digest.clone())]
            ),
            "{named}"
        );
    }
    assert!(
        text_after(row("a lone surrogate written as an escape")).contains("\"lone\": \"\\ud800\"")
    );
    assert_eq!(
        changed_keys(row("the pins in another order")),
        ["acceptance_sha256", "gamedays_sha256", "alarms_sha256"]
    );
    assert_eq!(
        changed_keys(row("the first and the last pin changed together")),
        ["acceptance_sha256", "alarms_sha256"]
    );
    assert!(!text_after(row("no final line feed")).ends_with('\n'));
}

#[test]
fn each_stated_difference_holds_its_row() {
    let rows = of_case("each_stated_difference_holds_its_row");
    assert_eq!(rows.len(), 5);
    let differing: Vec<_> = self::rows()
        .iter()
        .filter(|each| members(each).get("library").is_some())
        .map(name)
        .collect();
    assert_eq!(
        differing,
        [
            "the text cut short",
            "the record in UTF-16",
            "the record in UTF-16 with its byte order mark",
            "the record in UTF-32",
            "a lone surrogate in a text",
            "a record nested past the interpreter's recursion limit",
        ]
    );
    for each in rows.into_iter().chain([row("the text cut short")]) {
        assert!(
            members(each).get("library").is_some(),
            "{} records the library's outcome",
            name(each)
        );
        assert_row(each);
        assert_ne!(
            found(each),
            script(each),
            "{} differs from the script",
            name(each)
        );
    }
}

#[test]
fn a_files_table_without_a_pin_s_key_is_a_fault() {
    let data = record_bytes(row("pin gamedays_sha256 wrong"));
    let every = files(row("the base record"));
    assert!(matches!(
        outcome(pinned(&data, &every)),
        Outcome::Pinned(..)
    ));
    let short: Vec<_> = every
        .into_iter()
        .filter(|(key, _)| *key != "runbooks_sha256")
        .collect();
    assert_eq!(outcome(pinned(&data, &short)), Outcome::Fault);
}

#[test]
fn a_walk_that_finds_no_one_top_level_pins_object_is_a_fault() {
    assert_eq!(
        pin_spans("{\"pins\": {\"a\": 1}}").map(|spans| spans.len()),
        Ok(1)
    );
    for text in [
        "[1]",
        "{\"a\": 1}",
        "{\"pins\": {}, \"pins\": {}}",
        "{\"pins\": 1}",
        "{\"pins\": {\"a\"",
    ] {
        let refusal = pin_spans(text).expect_err(text);
        assert_eq!(refusal.kind(), Kind::Fault, "{text}");
    }
}

#[test]
fn a_changed_pin_without_a_span_is_a_fault() {
    let text = "{\"pins\": {\"a\": 1}}";
    let spans = pin_spans(text).expect("the pins' spans");
    let record = recovery_packages::parse(text.as_bytes(), &Text::from(SUBJECT)).expect("JSON");
    let digest = "0".repeat(64);
    let changed = [("a", digest.clone())];
    let digests = [("a", Some(digest.clone()))];
    assert_eq!(
        rewritten(text, &spans, &changed, record.clone(), &digests),
        Ok(format!("{{\"pins\": {{\"a\": \"{digest}\"}}}}"))
    );
    let refusal = rewritten(text, &[], &changed, record, &digests).expect_err("no span");
    assert_eq!(refusal.kind(), Kind::Fault);
}

const SPLICED: &str = r#"{"pins": {"a": "x"}, "o": {"b": 1}}"#;

fn spliced(spans: &[(Text, Range<usize>)]) -> Result<String, Refusal> {
    let record = recovery_packages::parse(SPLICED.as_bytes(), &Text::from(SUBJECT)).expect("JSON");
    let digest = "d".repeat(64);
    rewritten(
        SPLICED,
        spans,
        &[("a", digest.clone())],
        record,
        &[("a", Some(digest))],
    )
}

fn refused(found: Result<String, Refusal>) -> String {
    let refusal = found.expect_err("the rewrite is refused");
    assert_eq!(refusal.kind(), Kind::Refused);
    refusal.sentence().to_string()
}

#[test]
fn rewritten_holds_the_whole_record_to_the_given_one_with_its_pins_at_their_digests() {
    let a = |span: Range<usize>| (Text::from("a"), span);
    assert_eq!(pin_spans(SPLICED), Ok(vec![a(15..18)]));
    let right = SPLICED.replacen("\"x\"", &format!("\"{}\"", "d".repeat(64)), 1);
    assert_eq!(spliced(&[a(15..18)]), Ok(right.clone()));
    assert_eq!(
        refused(spliced(&[a(15..33)])),
        "malformed readiness record: `pin` would change the record outside its pins' values"
    );
    assert_eq!(spliced(&[a(26..34), a(15..18)]), Ok(right));
    for span in [16..17, 100..200] {
        let sentence = refused(spliced(&[a(span.clone())]));
        assert!(
            sentence.starts_with("readiness record is not JSON: "),
            "{span:?}: {sentence}"
        );
    }
    let digest = "d".repeat(64);
    let fault = rewritten(
        SPLICED,
        &[a(15..18)],
        &[("a", digest.clone())],
        Value::Null,
        &[("a", Some(digest))],
    )
    .expect_err("a record that is no object");
    assert_eq!(fault.kind(), Kind::Fault);
}
