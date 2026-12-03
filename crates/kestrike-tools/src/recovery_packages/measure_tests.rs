use std::collections::BTreeSet;
use std::sync::LazyLock;

use sha1::Sha1;

use super::{
    Checkpoint, Line, Lines, checkpoint_fields, hexadecimal, measure, object, verdicts, whole,
};
use crate::hit_gate::run_support::at as member;
use crate::json::{self, Object, Value};
use crate::recovery_packages::test_support::{self, captured, example, lines_file};
use crate::recovery_packages::{Injection, Kind, Refusal};
use crate::red_green::tree::blob_id;
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("measure_recorded.json")).expect("the recorded file is JSON")
});

const KINDS: [&str; 5] = [
    "safety",
    "containment",
    "retention",
    "progress",
    "residuals",
];
const NAMES: [&str; 4] = ["retained", "residual", "persisted", "injection"];
const FAILING: [&str; 14] = [
    "ExactBytes",
    "CoveredObjectMisses",
    "DisjointAllocation",
    "InjectionObserved",
    "PersistenceWitnessed",
    "RestorationDeclared",
    "RetainedSetServed",
    "RecoveredFromTheCheckpoint",
    "UnaffectedBytesServed",
    "LoadCounts",
    "FirstWarmHit",
    "FillAtLive",
    "ResidualsZero",
    "ResidualsAfterTheInjection",
];

fn text(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a text, not {other:?}"),
    }
}

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("a list, not {other:?}"),
    }
}

fn count(value: &Value) -> u64 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a count of 64 bits"),
        other => panic!("a count, not {other:?}"),
    }
}

fn rows(function: &str) -> impl Iterator<Item = &'static Value> {
    let function = Text::from(function);
    items(member(&RECORDED, "rows"))
        .iter()
        .filter(move |row| *text(member(row, "function")) == function)
}

fn name(row: &Value) -> &Text {
    text(member(row, "name"))
}

fn row(named: &Text) -> &'static Value {
    items(member(&RECORDED, "rows"))
        .iter()
        .find(|row| name(row) == named)
        .unwrap_or_else(|| panic!("the row {named:?} is recorded"))
}

fn control(row_: &Value) -> Option<&'static Value> {
    match row_ {
        Value::Object(object) => object.get("control").map(|named| row(text(named))),
        other => panic!("a row is an object, not {other:?}"),
    }
}

fn injection(row: &Value) -> Injection {
    Injection::named(text(member(row, "injection"))).expect("a row names one of the two injections")
}

/// `details` returns the example details of the row's injection in the order of [`NAMES`], with `edits`
/// applied in turn.
fn details(row: &Value, edits: &[Value]) -> [Text; 4] {
    let injection = injection(row);
    let mut details = NAMES.map(|name| Text::from(example(injection, name, "r1")));
    for edit in edits {
        let [line, from, to] = items(edit) else {
            panic!("an edit names its line, the text it replaces and the new text");
        };
        let at = NAMES
            .iter()
            .position(|name| *text(line) == *name)
            .expect("an edit names one of the four lines");
        assert!(details[at].contains(text(from)), "{:?}", name(row));
        details[at] = details[at].replace(text(from), text(to));
    }
    details
}

fn placed(row: &Value, details: &[Text; 4]) -> Lines {
    let line = |name: &str| {
        let at = NAMES
            .iter()
            .position(|named| *named == name)
            .expect("one of the four lines");
        Line {
            detail: details[at].clone(),
            position: usize::try_from(count(member(member(row, "positions"), name)))
                .expect("a position"),
        }
    };
    Lines {
        retained: line("retained"),
        residual: line("residual"),
        persisted: line("persisted"),
        injection: line("injection"),
    }
}

fn lines(row: &Value) -> Lines {
    placed(row, &details(row, items(member(row, "edits"))))
}

/// `pieces` splits a detail behind each space and each slash, so the served and the eligible count of
/// `S 23/23` are two pieces.
fn pieces(detail: &Text) -> Vec<&str> {
    let detail = detail.to_str().expect("a detail in UTF-8");
    detail.split_inclusive([' ', '/']).collect()
}

/// `differing` returns the place of each piece of `edited` that differs from the piece of `plain` at
/// its place, as the index of its line in [`NAMES`] and of the piece in that line.
fn differing(edited: &[Text; 4], plain: &[Text; 4]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    for (line, (edited, plain)) in edited.iter().zip(plain).enumerate() {
        let (edited, plain) = (pieces(edited), pieces(plain));
        assert_eq!(edited.len(), plain.len(), "{edited:?} beside {plain:?}");
        let changed = edited.iter().zip(&plain).enumerate();
        found.extend(
            changed
                .filter(|(_, (edited, plain))| edited != plain)
                .map(|(piece, _)| (line, piece)),
        );
    }
    found
}

fn expected(row: &Value) -> Result<&Value, &Text> {
    match member(row, "expected") {
        Value::Object(expected) => match (expected.get("value"), expected.get("refusal")) {
            (Some(value), None) => Ok(value),
            (None, Some(sentence)) => Err(text(sentence)),
            _ => panic!("a row records one value or one refusal"),
        },
        other => panic!("an object, not {other:?}"),
    }
}

#[track_caller]
fn agrees(row: &Value, given: Result<Value, Refusal>) {
    match (given, expected(row)) {
        (Ok(given), Ok(recorded)) => {
            assert_eq!(json::line(&given), json::line(recorded), "{:?}", name(row));
            assert_eq!(json::line_sorted(&given), json::line_sorted(recorded));
        }
        (Err(refusal), Err(sentence)) => {
            assert_eq!(refusal.sentence(), sentence, "{:?}", name(row));
            assert_eq!(refusal.kind(), Kind::Refused, "{:?}", name(row));
        }
        (given, recorded) => panic!("{:?}: {given:?}, recorded {recorded:?}", name(row)),
    }
}

fn judged(row: &Value) -> Object {
    let lines = lines(row);
    let injection = injection(row);
    let measurements = measure(injection, &lines)
        .unwrap_or_else(|refusal| panic!("{:?} is measured: {refusal}", name(row)));
    verdicts(
        injection,
        &lines,
        &measurements,
        member(row, "recorded"),
        member(row, "declared"),
    )
}

#[test]
fn the_retained_line_decodes_each_field_by_name() {
    let line = "S 21/23 bytes 924 wrong 2 eligible-bytes 1012 unaffected-bytes 968 affected-bytes 44 damaged-units 3 \
                omitted 4 installed 20 covered-miss false reserved 17 overlapping 5 first-hit-us 2737 session 0x9 \
                over checkpoint session 0x8 authority restart coverage fenced episode r1";
    let found = |injection: Injection, retained: &str| {
        let line = |detail: String, position: usize| Line {
            detail: Text::from(detail),
            position,
        };
        Lines {
            retained: line(retained.to_owned(), 0),
            residual: line(example(injection, "residual", "r1"), 1),
            persisted: line(example(injection, "persisted", "r1"), 2),
            injection: line(example(injection, "injection", "r1"), 3),
        }
    };
    let measured = |injection: Injection, retained: &str| {
        measure(injection, &found(injection, retained))
            .expect("the lines are measured")
            .value()
    };
    let m = measured(Injection::ControllerDisable, line);
    let decoded = json::parse(
        r#"{"served": 21, "eligible": 23, "bytes": 924, "wrong": 2, "eligible_bytes": 1012,
            "damaged_units": 3, "omitted": 4, "installed": 20, "reserved": 17, "overlapping": 5,
            "unaffected_bytes": 968, "affected_bytes": 44, "covered_miss": false, "first_hit_us": 2737,
            "authority": "restart", "coverage": "fenced", "episode": "r1"}"#,
    )
    .expect("the decoded fields are JSON");
    let Value::Object(decoded) = decoded else {
        panic!("the decoded fields are an object");
    };
    assert_eq!(decoded.len(), 17);
    for (key, value) in decoded.iter() {
        let key = key.to_str().expect("a field's name is UTF-8");
        assert_eq!(member(&m, key), value, "{key}");
    }
    let unhit = line.replace("first-hit-us 2737", "first-hit-us none");
    assert_eq!(
        member(
            &measured(Injection::ControllerDisable, &unhit),
            "first_hit_us"
        ),
        &Value::Null
    );
    let captured = captured();
    assert_eq!(
        json::line(member(&m, "injection")),
        format!(
            r#"{{"cc": {}, "csts": 0, "after": "{captured}"}}"#,
            0x46_0000
        )
    );
    let killed = measured(Injection::Sigkill, line);
    assert_eq!(
        json::line(member(&killed, "injection")),
        format!(r#"{{"signal": 9, "pid": 7, "after": "{captured}"}}"#)
    );
}

#[test]
fn new_the_recorded_file_names_the_lines_file_it_was_recorded_over() {
    let recorded = member(&RECORDED, "recorded");
    assert_eq!(
        *text(member(recorded, "lines_blob")),
        blob_id::<Sha1>(&lines_file()).as_str(),
        "{} changed: record the rows again with the recorder that measure_recorded.json holds as its \
         member `recorder`",
        test_support::LINES
    );
    assert_eq!(text(member(recorded, "commit")).len(), 40);
    assert_eq!(*text(member(recorded, "python")), "3.9.25");
    let recorder = text(member(recorded, "recorder"));
    assert!(recorder.contains(&Text::from("measure_recorded.json")));
}

#[test]
fn new_every_row_names_a_function_a_case_runs_and_no_name_twice() {
    let all = items(member(&RECORDED, "rows"));
    let run: usize = ["measure", "verdicts", "hexadecimal", "checkpoint_fields"]
        .iter()
        .map(|function| rows(function).count())
        .sum();
    assert_eq!(run, all.len());
    let names: BTreeSet<&Text> = all.iter().map(name).collect();
    assert_eq!(names.len(), all.len());
}

/// `off` returns the name of each row for which `held` panics, so a case names every row that is off
/// its recorded outcome.
fn off(
    rows: impl Iterator<Item = &'static Value>,
    held: impl Fn(&'static Value),
) -> Vec<&'static Text> {
    rows.filter(|row| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| held(row))).is_err())
        .map(name)
        .collect()
}

#[test]
fn new_each_row_of_measure_gives_the_recorded_measurements_or_sentence() {
    let taken = std::cell::Cell::new(0);
    let refused = std::cell::Cell::new(0);
    let failed = off(rows("measure"), |row| {
        let given = measure(injection(row), &lines(row));
        let count = if given.is_ok() { &taken } else { &refused };
        count.set(count.get() + 1);
        agrees(row, given.map(|measurements| measurements.value()));
    });
    assert_eq!(failed, Vec::<&Text>::new());
    assert_eq!((taken.get(), refused.get()), (51, 121));
}

/// `alone` returns the sentence with which `measure` refuses each of the row's two faults beside the
/// unedited lines. The row's edits change two pieces of the unedited details; each sentence is that
/// of the lines with one of the two pieces changed.
fn alone(row: &Value) -> [Text; 2] {
    let plain = details(row, &[]);
    let edited = details(row, items(member(row, "edits")));
    let [first, second] = differing(&edited, &plain)[..] else {
        panic!("{:?} changes two pieces of the unedited details", name(row));
    };
    [first, second].map(|(line, piece)| {
        let mut one = pieces(&plain[line]);
        one[piece] = pieces(&edited[line])[piece];
        let mut single = plain.clone();
        single[line] = Text::from(one.concat());
        match measure(injection(row), &placed(row, &single)) {
            Err(refusal) => refusal.sentence().clone(),
            Ok(_) => panic!("{:?}: {:?} is a fault alone", name(row), single[line]),
        }
    })
}

#[test]
fn new_each_refused_row_of_measure_differs_from_a_taken_row_in_one_detail() {
    let (mut paired, mut doubled) = (0, 0);
    for row in rows("measure") {
        let Some(control) = control(row) else {
            if let Err(sentence) = expected(row) {
                let named = name(row).to_str().expect("a row's name is UTF-8");
                assert!(
                    named.starts_with("two faults: "),
                    "{named} is refused beside no taken row"
                );
                let [first, second] = alone(row);
                assert_ne!(first, second, "{named}");
                assert!(
                    [&first, &second].contains(&sentence),
                    "{named}: {sentence:?} is the refusal of one of its two faults"
                );
                doubled += 1;
            }
            continue;
        };
        assert!(expected(row).is_err(), "{:?} is refused", name(row));
        assert!(expected(control).is_ok(), "{:?} is taken", name(control));
        assert_eq!(injection(row), injection(control));
        let (refused, taken) = (lines(row), lines(control));
        let pairs = [
            (&refused.retained, &taken.retained),
            (&refused.residual, &taken.residual),
            (&refused.persisted, &taken.persisted),
            (&refused.injection, &taken.injection),
        ];
        let differing: Vec<_> = pairs
            .iter()
            .filter(|(refused, taken)| refused.detail != taken.detail)
            .collect();
        let [(refused_line, taken_line)] = differing[..] else {
            panic!("{:?} differs from its control in one line", name(row));
        };
        let sentence = expected(row).expect_err("a refused row");
        if !sentence
            .to_str()
            .is_some_and(|s| s.ends_with(" is off its shape"))
        {
            let (refused, taken) = (pieces(&refused_line.detail), pieces(&taken_line.detail));
            assert_eq!(refused.len(), taken.len(), "{:?}", name(row));
            let changed = refused.iter().zip(&taken).filter(|(a, b)| a != b).count();
            assert_eq!(
                changed,
                1,
                "{:?} differs from its control in one text between spaces and slashes",
                name(row)
            );
        }
        assert!(
            pairs
                .iter()
                .all(|(refused, taken)| refused.position == taken.position)
        );
        paired += 1;
    }
    assert_eq!((paired, doubled), (73, 48));
}

#[test]
fn new_a_shape_refuses_each_of_the_five_line_names() {
    let refused: BTreeSet<String> = rows("measure")
        .filter_map(|row| expected(row).err())
        .filter_map(|sentence| {
            let sentence = sentence.to_str()?;
            let (name, _) = sentence
                .strip_suffix(" is off its shape")?
                .split_once(" line ")?;
            Some(name.to_owned())
        })
        .collect();
    assert_eq!(
        refused.iter().map(String::as_str).collect::<Vec<_>>(),
        [
            "the controller-reset",
            "the persisted",
            "the process-kill",
            "the residual",
            "the retained"
        ]
    );
}

#[test]
fn new_each_row_of_verdicts_gives_the_recorded_verdicts() {
    let mut count = 0;
    for row in rows("verdicts") {
        let given = judged(row);
        let kinds: Vec<&str> = given
            .iter()
            .map(|(kind, _)| kind.to_str().expect("a kind is UTF-8"))
            .collect();
        assert_eq!(kinds, KINDS, "{:?}", name(row));
        assert_ne!(
            given.get("containment"),
            Some(&Value::String(Text::from("pass"))),
            "the restoration's observation is unmeasured in {:?}",
            name(row)
        );
        agrees(row, Ok(Value::Object(given)));
        count += 1;
    }
    assert_eq!(count, 80);
}

#[test]
fn new_each_rule_that_can_fail_fails_alone_beside_its_control_row() {
    let passing = r#"{"safety": "pass", "containment": "inconclusive", "retention": "pass", "progress": "pass", "residuals": "pass"}"#;
    let mut failed = BTreeSet::new();
    for row in rows("verdicts") {
        let Some(control) = control(row) else {
            continue;
        };
        let (given, beside) = (judged(row), judged(control));
        let differing: Vec<&str> = KINDS
            .into_iter()
            .filter(|kind| given.get(kind) != beside.get(kind))
            .collect();
        let [kind] = differing[..] else {
            panic!(
                "{:?} differs from its control row in {differing:?}",
                name(row)
            );
        };
        let verdict = text(given.get(kind).expect("each kind has a verdict"))
            .to_str()
            .expect("a verdict is UTF-8");
        if let Some(rule) = verdict.strip_prefix("fail ") {
            assert_eq!(
                json::line(&Value::Object(beside)),
                passing,
                "{:?}",
                name(row)
            );
            assert!(
                name(row)
                    .to_str()
                    .is_some_and(|name| name.starts_with(&format!("{rule}: "))),
                "{:?} fails {rule}",
                name(row)
            );
            failed.insert(rule.to_owned());
        }
    }
    let failed: Vec<&str> = failed.iter().map(String::as_str).collect();
    let mut rules = FAILING;
    rules.sort_unstable();
    assert_eq!(failed, rules);
}

#[test]
fn new_measurements_of_the_other_injection_fail_the_injection_rule() {
    for (measured, judged) in [
        (Injection::ControllerDisable, Injection::Sigkill),
        (Injection::Sigkill, Injection::ControllerDisable),
    ] {
        let lines = test_support::lines(measured, "r1");
        let measurements = measure(measured, &lines).expect("the example lines are measured");
        let restoration = Value::Null;
        let verdict = |injection| {
            verdicts(injection, &lines, &measurements, &restoration, &restoration)
                .get("containment")
                .cloned()
        };
        assert_eq!(
            verdict(measured),
            Some(Value::String(Text::from("inconclusive")))
        );
        assert_eq!(
            verdict(judged),
            Some(Value::String(Text::from("fail InjectionObserved")))
        );
    }
}

#[test]
fn new_the_measurements_give_the_three_words_of_the_retained_line() {
    let lines = test_support::lines(Injection::ControllerDisable, "campaign-CR-1-r2");
    let measurements =
        measure(Injection::ControllerDisable, &lines).expect("the lines are measured");
    assert_eq!(*measurements.episode(), "campaign-CR-1-r2");
    assert_eq!(*measurements.authority(), "restart");
    assert_eq!(*measurements.coverage(), "fenced");
}

/// `beside` asserts that a refused row names a control, that the control is taken, and that the two
/// hold the same inputs other than `text`, whatever the order of their members.
fn beside(row: &'static Value) {
    let Some(control) = control(row) else {
        assert!(
            expected(row).is_ok(),
            "{:?} is refused beside no taken row",
            name(row)
        );
        return;
    };
    assert!(expected(row).is_err(), "{:?} is refused", name(row));
    assert!(expected(control).is_ok(), "{:?} is taken", name(control));
    let (Value::Object(row_), Value::Object(control_)) = (row, control) else {
        panic!("a row is an object");
    };
    let inputs = |object: &'static Object| {
        let mut inputs: Vec<_> = object
            .iter()
            .filter(|(key, _)| {
                !["name", "control", "expected", "text"]
                    .iter()
                    .any(|k| *key == *k)
            })
            .collect();
        inputs.sort_by(|(left, _), (right, _)| left.cmp(right));
        inputs
    };
    assert_eq!(inputs(row_), inputs(control_), "{:?}", name(row));
    assert_ne!(member(row, "text"), member(control, "text"));
}

#[test]
fn new_a_hexadecimal_text_above_its_bound_or_with_a_leading_zero_is_refused() {
    let mut count_ = 0;
    for row in rows("hexadecimal") {
        let high = count(member(row, "high"));
        let (digits, what) = (text(member(row, "text")), text(member(row, "what")));
        let (digits, what) = (
            digits.to_str().expect("UTF-8"),
            what.to_str().expect("UTF-8"),
        );
        agrees(row, hexadecimal(digits, high, what).map(whole));
        beside(row);
        count_ += 1;
    }
    assert_eq!(count_, 5);
}

#[test]
fn new_a_checkpoint_off_its_shape_or_outside_its_types_is_refused() {
    let fields = |checkpoint: Checkpoint| {
        Value::Object(object([
            ("slot", whole(checkpoint.slot)),
            ("session", whole(checkpoint.session)),
            ("capture", whole(checkpoint.capture)),
            ("units", whole(checkpoint.units)),
            ("entries", whole(checkpoint.entries)),
        ]))
    };
    let mut count = 0;
    for row in rows("checkpoint_fields") {
        let checkpoint = text(member(row, "text")).to_str().expect("UTF-8");
        agrees(row, checkpoint_fields(checkpoint).map(fields));
        beside(row);
        count += 1;
    }
    assert_eq!(count, 5);
}

#[test]
fn new_a_refused_detail_shows_an_unassigned_code_point_as_it_is() {
    let mut lines = test_support::lines(Injection::ControllerDisable, "r1");
    lines.residual.detail = Text::from("filling \u{378}");
    let refusal =
        measure(Injection::ControllerDisable, &lines).expect_err("the detail is off its shape");
    assert_eq!(
        *refusal.sentence(),
        "the residual line 'filling \u{378}' is off its shape"
    );
}
