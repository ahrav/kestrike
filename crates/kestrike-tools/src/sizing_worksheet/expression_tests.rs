//! The tests compare expression parsing and evaluation against expectations from
//! `expression_recorded.json`, whose first member names the commit, the interpreter's release, the
//! machine, the C library and the recording command.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use super::{Derived, Expression, MAX_EXPRESSION, names};
use crate::hit_gate::Kind;
use crate::json::{self, Object, Value};
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse(include_str!("expression_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn member<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object holds {key}"))
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn text(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a text, not {other:?}"),
    }
}

fn rows(section: &str) -> &'static [Value] {
    match member(&RECORDED, section) {
        Value::Array(rows) if !rows.is_empty() => rows,
        other => panic!("the recorded document holds rows of {section}, not {other:?}"),
    }
}

fn row(section: &str, wanted: &str) -> &'static Object {
    rows(section)
        .iter()
        .map(object)
        .find(|row| *text(member(row, "text")) == wanted)
        .unwrap_or_else(|| panic!("a recorded row of {section} reads {wanted:?}"))
}

fn provenance(document: &Object) -> Result<(), String> {
    let Some((key, Value::Object(recorded))) = document.iter().next() else {
        return Err("a first member that is an object".to_owned());
    };
    if *key != "recorded" {
        return Err("a first member named recorded".to_owned());
    }
    for field in ["commit", "python", "machine", "command"] {
        match recorded.get(field) {
            Some(Value::String(value)) if !value.is_empty() => {}
            _ => return Err(field.to_owned()),
        }
    }
    let commit = text(member(recorded, "commit")).to_string();
    if commit.len() != 40
        || !commit
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err("commit".to_owned());
    }
    match recorded.get("libc") {
        Some(Value::Array(release))
            if release.len() == 2
                && release
                    .iter()
                    .all(|part| matches!(part, Value::String(part) if !part.is_empty())) =>
        {
            Ok(())
        }
        _ => Err("libc".to_owned()),
    }
}

#[test]
fn the_recorded_document_names_its_commit_interpreter_machine_and_command() {
    assert_eq!(provenance(&RECORDED), Ok(()));
    let recorded = object(member(&RECORDED, "recorded"));
    assert_eq!(*text(member(recorded, "python")), "3.9.25");
    for field in ["commit", "python", "machine", "libc", "command"] {
        let mut stripped = Object::new();
        let mut kept = recorded.clone();
        kept.remove(field);
        stripped.insert("recorded", Value::Object(kept));
        assert!(provenance(&stripped).is_err(), "a document without {field}");
    }
    for (field, value) in [
        ("commit", Value::String(Text::from("407bacd5"))),
        (
            "libc",
            Value::Array(vec![
                Value::String(Text::from("glibc")),
                Value::String(Text::new()),
            ]),
        ),
    ] {
        let mut changed = recorded.clone();
        changed.insert(field, value);
        let mut document = Object::new();
        document.insert("recorded", Value::Object(changed));
        assert!(
            provenance(&document).is_err(),
            "a document with a short {field}"
        );
    }
    let mut later = Object::new();
    later.insert("names", Value::Array(Vec::new()));
    later.insert("recorded", Value::Object(recorded.clone()));
    assert!(
        provenance(&later).is_err(),
        "a document whose first member is no record"
    );
}

fn names_text(names: &BTreeSet<Text>) -> Vec<String> {
    names.iter().map(Text::to_string).collect()
}

fn listed(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().map(|item| text(item).to_string()).collect(),
        other => panic!("a list of names, not {other:?}"),
    }
}

fn line(outcome: &Object) -> Option<u32> {
    outcome.get("refused").map(|line| match line {
        Value::Integer(line) => line.to_string().parse().expect("a line number"),
        other => panic!("a line number, not {other:?}"),
    })
}

/// When a row omits `library`, `names` matches the script's names or its refusal sentence from line
/// 180 or 191. When a row includes `library`, `names` returns the refusal sentence recorded there, and
/// a row that also omits `differs` holds a script refusal of line 184 or 198.
#[test]
fn each_recorded_text_gives_the_recorded_names_or_sentence() {
    for row in rows("names").iter().map(object) {
        let given = text(member(row, "text"));
        let script = object(member(row, "script"));
        let got = names(given);
        assert!(
            script.get("names").is_some()
                || (line(script).is_some() && script.get("sentence").is_some()),
            "{given:?} records the script's names or its line and sentence"
        );
        let Some(library) = row.get("library").map(object) else {
            match (script.get("names"), &got) {
                (Some(expected), Ok(found)) => {
                    assert_eq!(names_text(found), listed(expected), "{given:?}");
                }
                (None, Err(refusal)) => {
                    assert!(matches!(line(script), Some(180 | 191)), "{given:?}");
                    assert_eq!(refusal.sentence(), text(member(script, "sentence")));
                    assert_eq!(refusal.kind(), Kind::Refused);
                }
                _ => panic!("{given:?} gives {got:?} where the script gives {script:?}"),
            }
            continue;
        };
        if row.get("differs").is_none() {
            assert!(matches!(line(script), Some(184 | 198)), "{given:?}");
        }
        let refusal = got.expect_err("the library refuses the text");
        assert_eq!(
            refusal.sentence(),
            text(member(library, "sentence")),
            "{given:?}"
        );
        assert_eq!(refusal.kind(), Kind::Refused);
    }
}

#[test]
fn the_rows_of_the_library_s_own_sentence_and_of_each_stated_difference_are_counted() {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for row in rows("names").iter().map(object) {
        let Some(library) = row.get("library").map(object) else {
            continue;
        };
        let script = object(member(row, "script"));
        assert_ne!(script.get("sentence"), library.get("sentence"));
        let key = match row.get("differs") {
            Some(differs) => format!("differs {}", text(differs)),
            None => format!("line {}", line(script).expect("a refused row")),
        };
        *counts.entry(key).or_default() += 1;
    }
    for row in rows("derive").iter().map(object) {
        if let Some(differs) = row.get("differs") {
            *counts
                .entry(format!("derive differs {}", text(differs)))
                .or_default() += 1;
        }
    }
    let expected = [
        ("derive differs 213", 1),
        ("derive differs 219", 2),
        ("differs 182", 8),
        ("differs 191", 15),
        ("differs order", 10),
        ("differs repr", 1),
        ("line 184", 160),
        ("line 198", 46),
    ];
    let expected: BTreeMap<String, usize> = expected
        .iter()
        .map(|(key, count)| ((*key).to_owned(), *count))
        .collect();
    assert_eq!(counts, expected);
}

fn env(inputs: &Object) -> BTreeMap<Text, Value> {
    inputs
        .iter()
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

fn bits(value: &Value) -> u64 {
    let digits = text(value).to_string();
    assert!(
        digits.len() == 16 && digits.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "16 hexadecimal digits, not {digits:?}"
    );
    u64::from_str_radix(&digits, 16).expect("16 hexadecimal digits")
}

/// Any NaN matches a recorded NaN regardless of sign or payload; all other values match bit for bit.
fn same_double(found: f64, recorded: &Value) -> bool {
    let recorded = f64::from_bits(bits(recorded));
    if recorded.is_nan() {
        found.is_nan()
    } else {
        found.to_bits() == recorded.to_bits()
    }
}

fn assert_outcome(given: &Text, got: &Result<Derived, crate::hit_gate::Refusal>, outcome: &Object) {
    match got {
        Ok(Derived::Value { value, partials }) => {
            assert!(
                same_double(*value, member(outcome, "value")),
                "{given:?}: {value}"
            );
            let recorded = object(member(outcome, "partials"));
            assert_eq!(partials.len(), recorded.len(), "{given:?}");
            for (name, partial) in partials {
                let expected = recorded
                    .get_text(name)
                    .unwrap_or_else(|| panic!("{given:?} records a partial by {name}"));
                assert!(
                    same_double(*partial, expected),
                    "{given:?}: d/d{name} {partial}"
                );
            }
        }
        Ok(Derived::Unbounded) => assert_eq!(
            outcome.get("unbounded"),
            Some(&Value::Bool(true)),
            "{given:?}"
        ),
        Ok(Derived::Overflow) => assert_eq!(
            outcome.get("overflow"),
            Some(&Value::Bool(true)),
            "{given:?}"
        ),
        Err(refusal) => {
            let class = text(member(outcome, "fault")).to_string();
            assert_eq!(refusal.kind(), Kind::Fault);
            if class != "library" {
                assert_eq!(fault_class(refusal), class, "{given:?}: {refusal}");
            }
        }
    }
}

/// The class of the exception the script raises at the operand whose fault the library words.
fn fault_class(refusal: &crate::hit_gate::Refusal) -> &'static str {
    let sentence = refusal.sentence().to_string();
    let holds = |kind: &str| sentence.starts_with("input '") && sentence.ends_with(kind);
    if sentence.starts_with("input '") && sentence.ends_with("' has no value") {
        "KeyError"
    } else if holds("' holds a text, no number")
        || sentence == "the ceiling of a NaN has no integer value"
    {
        "ValueError"
    } else if [
        "' holds a list, no number",
        "' holds an object, no number",
        "' holds null, no number",
    ]
    .iter()
    .any(|kind| holds(kind))
    {
        "TypeError"
    } else {
        panic!("a fault sentence of the library, not {sentence:?}")
    }
}

/// The library gives the script's outcome, or the outcome a row's `library` member records beside the
/// row's `differs` member, and a value carries a partial derivative by each name the text reads.
#[test]
fn each_recorded_evaluation_gives_the_recorded_outcome_by_bits() {
    for row in rows("derive").iter().map(object) {
        let given = text(member(row, "text"));
        let expression = Expression::read(given).expect("a recorded evaluation reads");
        let got = expression.derive(&env(object(member(row, "inputs"))));
        let script = object(member(row, "script"));
        let kinds = ["value", "unbounded", "overflow", "fault"];
        assert_eq!(
            kinds
                .iter()
                .filter(|kind| script.get(kind).is_some())
                .count(),
            1,
            "{given:?} records one outcome of the script"
        );
        if script.get("value").is_some() {
            object(member(script, "partials"));
        }
        let outcome = match row.get("library") {
            Some(library) => {
                assert!(row.get("differs").is_some(), "{given:?}");
                object(library)
            }
            None => object(member(row, "script")),
        };
        assert_outcome(given, &got, outcome);
        if let Ok(Derived::Value { partials, .. }) = &got {
            let keys: BTreeSet<Text> = partials.keys().cloned().collect();
            assert_eq!(keys, expression.names(), "{given:?}");
        }
    }
}

fn script_names(given: &str) -> &'static Object {
    object(member(row("names", given), "script"))
}

#[test]
fn each_refusal_sentence_fires_beside_a_taken_text_that_differs_in_one_form() {
    let long = "a".repeat(MAX_EXPRESSION + 1);
    let pairs = [
        (long.as_str(), &long[1..], Some(180)),
        ("f(a)", "ceil(a)", Some(191)),
        ("a * 3", "a * 2", None),
    ];
    for (refused, taken, script_line) in pairs {
        assert!(script_names(taken).get("names").is_some(), "{taken:?}");
        assert!(names(&Text::from(taken)).is_ok(), "{taken:?}");
        let refusal = names(&Text::from(refused)).expect_err("the text is refused");
        let script = script_names(refused);
        match script_line {
            Some(expected) => {
                assert_eq!(line(script), Some(expected));
                assert_eq!(refusal.sentence(), text(member(script, "sentence")));
            }
            None => {
                assert_eq!(line(script), Some(198));
                assert_eq!(
                    refusal.sentence().to_string(),
                    "malformed sizing worksheet: expression 'a * 3' is not arithmetic of names and (1, 2)"
                );
            }
        }
    }
}

fn same_input(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Float(left), Value::Float(right)) => left.to_bits() == right.to_bits(),
        _ => left == right,
    }
}

fn recorded_evaluation(given: &str, inputs: &[(&str, Value)]) -> &'static Object {
    rows("derive")
        .iter()
        .map(object)
        .find(|row| {
            let recorded = object(member(row, "inputs"));
            *text(member(row, "text")) == given
                && recorded.len() == inputs.len()
                && inputs.iter().all(|(name, value)| {
                    recorded
                        .get(name)
                        .is_some_and(|found| same_input(found, value))
                })
        })
        .unwrap_or_else(|| panic!("a recorded evaluation of {given:?} over {inputs:?}"))
}

fn evaluated(given: &str, row: &Object) -> Result<Derived, crate::hit_gate::Refusal> {
    Expression::read(&Text::from(given))
        .expect("a recorded evaluation reads")
        .derive(&env(object(member(row, "inputs"))))
}

fn assert_stops_beside_a_value(given: &str, stops: &Object, gives: &Object, kind: &str) {
    let script = object(member(stops, "script"));
    assert!(script.get(kind).is_some(), "{given:?} over {stops:?}");
    let got = evaluated(given, stops);
    assert_outcome(&Text::from(given), &got, script);
    assert_eq!(got.is_err(), kind == "fault", "{given:?} over {stops:?}");
    assert!(object(member(gives, "script")).get("value").is_some());
    let got = evaluated(given, gives);
    assert!(
        matches!(got, Ok(Derived::Value { .. })),
        "{given:?} over {gives:?}"
    );
}

#[test]
fn each_outcome_of_derive_stands_beside_an_evaluation_that_gives_a_value() {
    let one = ("a", Value::Float(1.0));
    let pairs = [
        (
            "a / b",
            vec![one.clone(), ("b", Value::Float(0.0))],
            vec![one.clone(), ("b", Value::Float(5e-324))],
            "unbounded",
        ),
        (
            "a / b",
            vec![one.clone(), ("b", Value::Float(-0.0))],
            vec![one.clone(), ("b", Value::Float(f64::NAN))],
            "unbounded",
        ),
        (
            "ceil(a)",
            vec![("a", Value::Float(f64::INFINITY))],
            vec![("a", Value::Float(1e308))],
            "overflow",
        ),
        (
            "ceil(a)",
            vec![("a", Value::Float(f64::NAN))],
            vec![("a", Value::Float(-0.5))],
            "fault",
        ),
        (
            "a",
            vec![],
            vec![("a", Value::Integer(0_u64.into()))],
            "fault",
        ),
        (
            "a",
            vec![("a", Value::Null)],
            vec![("a", Value::Bool(true))],
            "fault",
        ),
    ];
    for (given, stops, gives, kind) in pairs {
        let stops = recorded_evaluation(given, &stops);
        let gives = recorded_evaluation(given, &gives);
        assert_stops_beside_a_value(given, stops, gives, kind);
    }
}

#[test]
fn names_takes_each_row_expression_of_the_committed_worksheet() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../verification/measurement/sizing.json");
    let worksheet = std::fs::read_to_string(&path).expect("the committed worksheet reads");
    let worksheet = json::parse(&worksheet).expect("the committed worksheet is JSON");
    let rows = object(member(object(&worksheet), "rows"));
    assert!(!rows.is_empty());
    for (name, row) in rows.iter() {
        let expression = text(member(object(row), "value"));
        if let Err(refusal) = names(expression) {
            panic!("row {name}: {refusal}");
        }
    }
}

/// Runs `case` on a thread of a 2 MiB stack, the default of a test thread, whatever stack the runner
/// gives the calling thread.
fn on_a_small_stack(case: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(case)
        .expect("the thread starts")
        .join()
        .expect("the case passes on a 2 MiB stack");
}

/// Expressions nested 200 levels deep parse, evaluate and drop on a 2 MiB stack in the dev profile's
/// build of this crate, at `opt-level = 2`.
#[test]
fn the_deepest_nesting_reads_evaluates_and_drops() {
    on_a_small_stack(|| {
        for given in [
            format!("{}a * b{}", "(".repeat(200), ")".repeat(200)),
            format!("{}a / 2{}", "ceil(".repeat(200), ")".repeat(200)),
        ] {
            let row = row("derive", &given);
            let expression =
                Expression::read(&Text::from(given.as_str())).expect("200 open parentheses read");
            let got = expression.derive(&env(object(member(row, "inputs"))));
            assert_outcome(
                &Text::from(given.as_str()),
                &got,
                object(member(row, "script")),
            );
            assert_eq!(
                expression.names().len(),
                1 + usize::from(given.contains('b'))
            );
            drop(expression);
        }
        let deeper = format!("{}a{}", "(".repeat(201), ")".repeat(201));
        assert!(names(&Text::from(deeper.as_str())).is_err());
        let open = format!("{}a", "ceil(".repeat(200));
        assert!(names(&Text::from(open.as_str())).is_err());
    });
}

#[test]
fn a_chain_of_1024_names_evaluates() {
    on_a_small_stack(|| {
        let chain: Vec<String> = (0..1024)
            .map(|index| char::from(b'a' + (index % 26) as u8).to_string())
            .collect();
        let given = chain.join("+");
        let row = row("derive", &given);
        assert_eq!(text(member(row, "differs")).to_string(), "219");
        let expression = Expression::read(&Text::from(given.as_str())).expect("the chain reads");
        let got = expression.derive(&env(object(member(row, "inputs"))));
        assert_outcome(
            &Text::from(given.as_str()),
            &got,
            object(member(row, "library")),
        );
    });
}

#[test]
fn a_fault_names_its_input_or_the_ceiling_of_a_nan() {
    let cases = [
        ("a", vec![], "input 'a' has no value"),
        (
            "a",
            vec![("a", Value::String(Text::from("3")))],
            "input 'a' holds a text, no number",
        ),
        (
            "a",
            vec![("a", Value::Array(Vec::new()))],
            "input 'a' holds a list, no number",
        ),
        (
            "a",
            vec![("a", Value::Object(Object::new()))],
            "input 'a' holds an object, no number",
        ),
        (
            "a",
            vec![("a", Value::Null)],
            "input 'a' holds null, no number",
        ),
        (
            "ceil(a)",
            vec![("a", Value::Float(f64::NAN))],
            "the ceiling of a NaN has no integer value",
        ),
        ("b + a", vec![], "input 'b' has no value"),
        (
            "a + b",
            vec![("a", Value::Float(1.0))],
            "input 'b' has no value",
        ),
        (
            "b * a",
            vec![("b", Value::Null)],
            "input 'b' holds null, no number",
        ),
    ];
    for (given, inputs, sentence) in cases {
        let inputs: BTreeMap<Text, Value> = inputs
            .into_iter()
            .map(|(name, value)| (Text::from(name), value))
            .collect();
        let refusal = Expression::read(&Text::from(given))
            .expect("the text reads")
            .derive(&inputs)
            .expect_err("the evaluation faults");
        assert_eq!(refusal.kind(), Kind::Fault);
        assert_eq!(refusal.sentence().to_string(), sentence);
    }
}
