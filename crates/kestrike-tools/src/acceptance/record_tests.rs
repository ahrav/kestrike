use std::sync::LazyLock;

use super::*;
use crate::acceptance::context_support::{
    context, edited, keeping_digest, names_context, record, recorded,
};
use crate::hit_gate::Kind;
use crate::json::{self, Object, Value};
use crate::measurement_frame::edits_support::string as text;
use crate::measurement_frame::test_support::{items, members as object};
use crate::measurement_frame::{CLASSES, RecordKind};
use crate::python::hexdigest;
use crate::recovery_packages::KINDS;
use crate::text::Text;

static VALUES: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("record_recorded.json"))
        .expect("the recorded rows are JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded rows are an object, not {other:?}"),
    }
});

/// The library faults on both rows. Each row places a frame class's `cold` of `0` beside a class
/// `cold` of `0`, which the recorded identity test passes, or of `false`, which it refuses.
const STATED: [&str; 2] = [
    "253 frame class cold that is no boolean",
    "253 frame class cold that is no boolean beside a false cold",
];

/// Each row puts into a hardware retention term's strata the list `['\u0378']` beside a text
/// stratum and a citation of one spelling of it. The interpreter writes the list's row name with
/// the escape and the library with the code point, so the recorded class passes on the escaped
/// spelling and is refused on the raw one, and the library gives the reverse.
const UNASSIGNED: [&str; 2] = [
    "273 a list stratum with an unassigned code point beside its escaped spelling",
    "273 a list stratum with an unassigned code point beside its raw spelling",
];

/// Each row writes the list `['\u0378']` into its refusal: an owner entry of a record at 203 and a
/// source's kind at 224. The interpreter writes the escape and the library the code point itself.
const ESCAPED: [&str; 2] = [
    "203 owner holds a list with an unassigned code point",
    "224 source kind is a list with an unassigned code point",
];

fn stated(row: &Object) -> bool {
    STATED.contains(&name(row)) || UNASSIGNED.contains(&name(row)) || ESCAPED.contains(&name(row))
}

fn rows() -> &'static [Value] {
    items(VALUES.get("rows").expect("the values file holds rows"))
}

fn row(name: &str) -> &'static Object {
    rows()
        .iter()
        .map(object)
        .find(|row| *text(row.get("row").expect("a row has a name")) == name)
        .unwrap_or_else(|| panic!("the values file holds the row {name}"))
}

/// The outcome of one call as a values file records it: `result`, `refused` with the sentence, or
/// `raised` for a fault, whose class the library leaves unnamed.
fn outcome(result: Result<Value, Refusal>) -> Value {
    let mut outcome = Object::new();
    match result {
        Ok(value) => outcome.insert("result", value),
        Err(refusal) if refusal.kind() == Kind::Refused => {
            outcome.insert("refused", Value::String(refusal.sentence().clone()));
        }
        Err(_) => outcome.insert("raised", Value::Null),
    }
    Value::Object(outcome)
}

fn results(row: &Object) -> (Vec<Result<Value, Refusal>>, Value) {
    shaped(row);
    let (record, ctx) = edited(items(row.get("edits").expect("a row holds its edits")));
    let record = object(&record);
    let mut owner = row
        .get("owner")
        .map_or_else(Object::new, |owner| object(owner).clone());
    let mut results = Vec::new();
    for call in items(row.get("calls").expect("a row holds its calls")) {
        let result = match items(call) {
            [check, source] if *text(check) == "check_source" => {
                let source = text(source);
                let held = member_of(record, "sources", source);
                check_source(source, held, record, &ctx, &mut owner).map(|()| Value::Null)
            }
            [check, class, kind, column, cite] if *text(check) == "check_citation" => {
                let class = text(class);
                let held = object(member_of(record, "classes", class));
                check_citation(class, held, text(kind), text(column), cite, record, &ctx)
                    .map(|(judge, item)| Value::Array(vec![judge, Value::String(item)]))
            }
            [check, class] if *text(check) == "check_class" => {
                let class = text(class);
                let held = member_of(record, "classes", class);
                check_class(class, held, record, &ctx).map(|()| Value::Null)
            }
            other => panic!("the row {} makes the call {other:?}", name(row)),
        };
        results.push(result);
    }
    (results, Value::Object(owner))
}

fn member_of<'r>(record: &'r Object, holder: &str, name: &Text) -> &'r Value {
    object(
        record
            .get(holder)
            .expect("the record holds the member a call names"),
    )
    .get_text(name)
    .expect("the record holds the value a call names")
}

/// `run` returns the outcomes in call order and the owner after the last call.
fn run(row: &Object) -> (Vec<Value>, Value) {
    let (results, owner) = results(row);
    (results.into_iter().map(outcome).collect(), owner)
}

/// The replay accepts these exception classes in recorded `raised` outcomes and compares each such
/// outcome as `{"raised": null}`.
const RAISED: [&str; 3] = ["KeyError", "TypeError", "AttributeError"];

fn expected(row: &Object) -> Vec<Value> {
    items(row.get("expected").expect("a row holds its outcomes"))
        .iter()
        .map(|outcome| {
            let entries: Vec<_> = object(outcome).iter().collect();
            let [(key, value)] = entries.as_slice() else {
                panic!("the row {} records the outcome {outcome:?}", name(row));
            };
            match (key.to_str(), value) {
                (Some("result"), _) | (Some("refused"), Value::String(_)) => outcome.clone(),
                (Some("raised"), Value::String(class)) if RAISED.iter().any(|&at| *class == at) => {
                    let mut raised = Object::new();
                    raised.insert("raised", Value::Null);
                    Value::Object(raised)
                }
                _ => panic!("the row {} records the outcome {outcome:?}", name(row)),
            }
        })
        .collect()
}

fn name(row: &Object) -> &str {
    text(row.get("row").expect("a row has a name"))
        .to_str()
        .expect("a row's name is UTF-8")
}

fn calls_a_source(row: &Object) -> bool {
    items(row.get("calls").expect("a row holds its calls"))
        .iter()
        .any(|call| *text(&items(call)[0]) == "check_source")
}

#[test]
fn each_row_gives_the_recorded_sentence_result_or_fault() {
    let mut differing = Vec::new();
    let names: std::collections::BTreeSet<&str> = rows().iter().map(object).map(name).collect();
    assert_eq!(names.len(), rows().len(), "each row has a name of its own");
    for row in rows().iter().map(object) {
        assert_eq!(
            row.get("owner_after").is_some(),
            calls_a_source(row),
            "{} records owner_after exactly where it calls check_source",
            name(row)
        );
        if stated(row) {
            continue;
        }
        let (outcomes, owner) = run(row);
        if outcomes != expected(row) {
            differing.push(format!("{}: {outcomes:?}", name(row)));
        }
        if let Some(after) = row.get("owner_after")
            && owner != *after
        {
            differing.push(format!("{}: owner {owner:?}", name(row)));
        }
    }
    assert!(differing.is_empty(), "rows that differ: {differing:#?}");
    assert_eq!(rows().len(), 383, "the count of recorded rows");
}

/// Each tuple holds a refusal's number, the row where it fires alone, and the control row that
/// passes and differs from it in the one member the rule reads.
const REFUSALS: [(u32, &str, &str); 35] = [
    (185, "185 source is an array", "source cycles passes"),
    (188, "188 a key is added", "source cycles passes"),
    (189, "189 origin is no name", "189 a named origin passes"),
    (
        191,
        "191 package judge of simulation evidence",
        "source packages passes",
    ),
    (193, "193 unknown class", "source cycles passes"),
    (194, "194 unknown column", "source cycles passes"),
    (
        195,
        "195 store source outside store-qualification",
        "store source passes",
    ),
    (
        197,
        "197 package source quotes cross-model-invariants",
        "source packages passes",
    ),
    (200, "200 empty records", "source cycles passes"),
    (201, "201 unknown record", "source cycles passes"),
    (
        203,
        "203 a record an earlier source owns",
        "203 a record the same source owns passes",
    ),
    (
        205,
        "205 simulation source over a quint record",
        "205 simulation source over a long-run record",
    ),
    (
        207,
        "207 store record without a store-qualification property",
        "store source passes",
    ),
    (211, "211 empty families", "source components passes"),
    (
        212,
        "212 a case the Quint manifest lacks",
        "source components passes",
    ),
    (215, "215 family without cases", "source components passes"),
    (
        216,
        "216 cross-model-invariants source binds other families",
        "source components passes",
    ),
    (
        223,
        "223 citation names an unknown source",
        "citation of an obligation source",
    ),
    (
        224,
        "224 citation under another kind",
        "citation of an obligation source",
    ),
    (
        226,
        "226 class outside the source's classes",
        "citation of an obligation source",
    ),
    (
        228,
        "228 column outside the source's columns",
        "citation of an obligation source",
    ),
    (
        229,
        "229 cold read by its truth",
        "citation of a comparison source",
    ),
    (
        233,
        "233 item outside the source's records",
        "citation of an obligation source",
    ),
    (
        235,
        "235 package citation by a class without package",
        "citation of a package source",
    ),
    (
        239,
        "239 the cold class with a false cold cites the cold refill",
        "citation of the cold refill by the cold class",
    ),
    (
        241,
        "241 field the column never reads",
        "citation of a comparison source",
    ),
    (
        242,
        "242 class without frame class",
        "citation of a comparison source",
    ),
    (251, "251 class key added", "class host-loss passes"),
    (
        252,
        "252 frame class outside the frame",
        "class host-loss passes",
    ),
    (253, "253 a warm class is cold", "class host-loss passes"),
    (
        256,
        "256 package of another class",
        "class controller-reset passes",
    ),
    (259, "259 a kind cited and unrun", "class host-loss passes"),
    (264, "264 unknown column", "class host-loss passes"),
    (266, "266 repeated citation", "class host-loss passes"),
    (
        273,
        "273 hardware retention rows without a term",
        "class same-host-restart passes",
    ),
];

/// An origin is a name in text: the source `cycles` passes under each text name and is refused
/// under a number that reads as the text `nan` or `inf`, under an integer and under a name whose
/// hyphens, case or first character the owner pattern refuses.
#[test]
fn an_origin_is_a_name_in_text_and_no_number() {
    let checked = |origin: Value| {
        let (record, ctx) = edited(&[set(&["record", "sources", "cycles", "origin"], origin)]);
        let record = object(&record);
        let name = Text::from("cycles");
        let held = member_of(record, "sources", &name);
        check_source(&name, held, record, &ctx, &mut Object::new())
            .map_err(|refusal| refusal.sentence().to_string())
    };
    for name in [
        "warm-cycle-histories",
        "nan",
        "inf",
        "item-1",
        "a1-b2",
        "cycles",
    ] {
        assert_eq!(checked(word(name)), Ok(()), "{name}");
    }
    let refused = Err("malformed acceptance record: source cycles".to_owned());
    for number in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(checked(Value::Float(number)), refused, "{number}");
    }
    for name in ["a--b", "a-", "-a", "A-b", "a_b", "a b", "1a", ""] {
        assert_eq!(checked(word(name)), refused, "{name:?}");
    }
}

/// Each refusal produces the recorded sentence in its row, and its control row, one member apart,
/// passes.
#[test]
fn each_refusal_fires_alone_beside_a_control_that_passes() {
    for (line, refused, control) in REFUSALS {
        let (outcomes, _) = run(row(refused));
        let [outcome] = outcomes.as_slice() else {
            panic!("line {line}: one call in {refused}");
        };
        assert_eq!(
            *outcome,
            expected(row(refused))[0],
            "line {line}: {refused}"
        );
        assert!(
            object(outcome).get("refused").is_some(),
            "line {line}: {refused} refuses"
        );
        let (outcomes, _) = run(row(control));
        let [outcome] = outcomes.as_slice() else {
            panic!("line {line}: one call in {control}");
        };
        assert!(
            object(outcome).get("result").is_some(),
            "line {line}: {control} passes"
        );
    }
    let lines: std::collections::BTreeSet<u32> =
        REFUSALS.iter().map(|&(line, _, _)| line).collect();
    assert_eq!(lines.len(), 35, "each refusal has its own row");
    for (line, refused, control) in REFUSALS {
        assert_eq!(
            apart(row(refused), row(control)),
            1,
            "line {line}: {refused} beside {control}"
        );
    }
}

fn call_of(row: &Object) -> &[Value] {
    let calls = items(row.get("calls").expect("a row holds its calls"));
    assert_eq!(calls.len(), 1, "a row of one call");
    items(&calls[0])
}

fn paths(row: &Object) -> Vec<(String, Vec<Value>)> {
    let mut paths: Vec<(String, Vec<Value>)> = Vec::new();
    for edit in items(row.get("edits").expect("a row holds its edits")) {
        let path = json::line(&items(edit)[1]);
        match paths.iter_mut().find(|(at, _)| *at == path) {
            Some((_, edits)) => edits.push(edit.clone()),
            None => paths.push((path, vec![edit.clone()])),
        }
    }
    paths
}

/// For two single-call rows, `apart` returns `usize::MAX` if the checks they call differ.
/// Otherwise it counts the paths with different edit sequences, the unequal arguments at shared
/// positions, and one difference if the owners differ.
fn apart(one: &Object, other: &Object) -> usize {
    let (call, other_call) = (call_of(one), call_of(other));
    if call[0] != other_call[0] {
        return usize::MAX;
    }
    let arguments = call.iter().zip(other_call).filter(|(a, b)| a != b).count();
    let (held, other_held) = (paths(one), paths(other));
    let of = |paths: &[(String, Vec<Value>)], path: &String| {
        paths
            .iter()
            .find(|(at, _)| at == path)
            .map(|(_, edits)| edits.clone())
    };
    let named: std::collections::BTreeSet<&String> = held
        .iter()
        .chain(&other_held)
        .map(|(path, _)| path)
        .collect();
    let edits = named
        .into_iter()
        .filter(|path| of(&held, path) != of(&other_held, path))
        .count();
    arguments + edits + usize::from(one.get("owner") != other.get("owner"))
}

fn single(row: &&Object) -> bool {
    items(row.get("calls").expect("a row holds its calls")).len() == 1
}

/// A fault row has a passing row one member apart. A fault row named `order …` puts a raising read
/// ahead of a rule that refuses, and has instead a refusing row one member apart.
#[test]
fn each_fault_fires_beside_a_control_that_passes() {
    let with = |outcome: &'static str| -> Vec<&Object> {
        rows()
            .iter()
            .map(object)
            .filter(single)
            .filter(|row| !stated(row))
            .filter(|row| object(&expected(row)[0]).get(outcome).is_some())
            .collect()
    };
    let (passing, refusing) = (with("result"), with("refused"));
    let mut faults = 0;
    for row in rows().iter().map(object).filter(single) {
        if object(&expected(row)[0]).get("raised").is_none() {
            continue;
        }
        faults += 1;
        let controls = if name(row).starts_with("order ") {
            &refusing
        } else {
            &passing
        };
        assert!(
            controls.iter().any(|control| apart(row, control) == 1),
            "{} stands beside a control row one member apart",
            name(row)
        );
    }
    assert_eq!(faults, 90, "the count of single-call fault rows");
}

/// A frame class's `cold` that is no boolean faults, where a class `cold` of `0` beside it passes
/// the recorded identity test and a class `cold` of `false` beside it is refused; the control with
/// the boolean `false` on both sides passes and stands one member from the second row.
#[test]
fn a_frame_class_cold_that_is_no_boolean_is_a_fault() {
    let raised = vec![json::parse(r#"{"raised": null}"#).expect("JSON")];
    let passed = vec![json::parse(r#"{"result": null}"#).expect("JSON")];
    let [beside_zero, beside_false] = STATED.map(row);
    assert_eq!(
        expected(beside_zero),
        passed,
        "the recorded outcome of {}",
        STATED[0]
    );
    let refused = json::parse(
        r#"[{"refused": "malformed acceptance record: class host-loss is cold exactly when its frame class is the volume-loss control"}]"#,
    )
    .expect("JSON");
    assert_eq!(
        Value::Array(expected(beside_false)),
        refused,
        "the recorded outcome of {}",
        STATED[1]
    );
    assert_eq!(run(beside_zero).0, raised);
    assert_eq!(run(beside_false).0, raised);
    let control = row("class host-loss passes");
    assert_eq!(run(control).0, passed);
    assert_eq!(apart(beside_false, control), 1);
}

/// `need` builds its message only where the condition is false, and words the refusal
/// `malformed <what>: <message>`.
#[test]
fn need_builds_its_message_only_for_a_refusal() {
    let built = std::cell::Cell::new(false);
    let message = || {
        built.set(true);
        Text::from("the message")
    };
    assert_eq!(need(true, message, SUBJECT), Ok(()));
    assert!(!built.get(), "a passing condition builds no message");
    let refusal = need(false, message, "inputs file").expect_err("a false condition refuses");
    assert!(built.get(), "a false condition builds its message");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(*refusal.sentence(), "malformed inputs file: the message");
    assert_eq!(SUBJECT, "acceptance record");
}

fn listed(names: &[&str]) -> Value {
    Value::Array(
        names
            .iter()
            .map(|&name| Value::String(Text::from(name)))
            .collect(),
    )
}

/// `sorted` orders names by code point to match the recorded form of a set, and panics on a
/// duplicate.
fn sorted(names: &[&str]) -> Value {
    let mut sorted = names.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        sorted.len(),
        names.len(),
        "a set holds each of {names:?} once"
    );
    listed(&sorted)
}

fn mapped<'a>(pairs: impl IntoIterator<Item = (&'a str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in pairs {
        object.insert(key, value);
    }
    Value::Object(object)
}

/// The eleven tables equal the recorded ones: the ordered tables member for member, and the five
/// that hold sets as sets.
#[test]
fn the_eleven_tables_are_the_recorded_ones() {
    let recorded = object(
        recorded()
            .get("tables")
            .expect("the context records its tables"),
    );
    let mut pairs: Vec<(&str, &str)> = ORIGINS.to_vec();
    pairs.sort_unstable();
    pairs.dedup();
    assert_eq!(pairs.len(), ORIGINS.len(), "ORIGINS holds each pair once");
    let pairs = Value::Array(
        pairs
            .iter()
            .map(|&(origin, kind)| listed(&[origin, kind]))
            .collect(),
    );
    let tables = mapped([
        ("COLUMNS", listed(&COLUMNS)),
        (
            "VERDICT",
            mapped(VERDICT.map(|(column, verdict)| (column, Value::String(Text::from(verdict))))),
        ),
        (
            "JUDGES",
            mapped(JUDGES.map(|(judge, kinds)| (judge, listed(kinds)))),
        ),
        (
            "JOBS",
            mapped(JOBS.map(|(kind, jobs)| (kind, sorted(jobs)))),
        ),
        ("STORE", Value::String(Text::from(STORE))),
        ("SOURCE_KEYS", sorted(&SOURCE_KEYS)),
        ("CLASS_KEYS", sorted(&CLASS_KEYS)),
        ("ORIGINS", pairs),
        ("FAMILIES", listed(&FAMILIES)),
        ("TERMS", listed(&TERMS)),
        (
            "ROWS",
            mapped(
                ROWS.iter()
                    .map(|&(column, fields)| (column, sorted(fields))),
            ),
        ),
    ]);
    assert_eq!(tables, Value::Object(recorded.clone()));
}

#[test]
fn the_context_tables_are_the_recorded_classes_rows_and_kinds() {
    let ctx = context();
    assert_eq!(ctx.classes, CLASSES.map(|(name, _)| name));
    assert_eq!(ctx.rows, ROWS);
    assert_eq!(ctx.kinds, KINDS);
    assert_eq!(
        listed(ctx.classes),
        *recorded().get("classes").expect("recorded classes")
    );
    assert_eq!(
        listed(ctx.kinds),
        *recorded().get("kinds").expect("recorded kinds")
    );
}

/// A values file that names another commit of the context fails `names_context`.
#[test]
fn the_values_file_names_the_context_file_and_its_commit() {
    names_context(&VALUES);
    let mut other = VALUES.clone();
    let Some(Value::Object(recorded)) = other.get_mut("recorded") else {
        panic!("the values file names its recording");
    };
    let Some(Value::Object(context)) = recorded.get_mut("context") else {
        panic!("the values file names its context");
    };
    context.insert("commit", Value::String(Text::from("0".repeat(40))));
    let named = std::panic::catch_unwind(|| names_context(&other));
    assert!(named.is_err(), "a values file of another commit is refused");
}

/// The context holds each kind's recorded document and digest, and `keeping_digest` edits one
/// kind's document and keeps every digest and every other document.
#[test]
fn an_edit_of_a_record_document_keeps_its_digest() {
    let ctx = context();
    let held = object(
        recorded()
            .get("records")
            .expect("the context records its records"),
    );
    for kind in RecordKind::ALL {
        let pair = items(held.get(kind.name()).expect("a record of each kind"));
        assert_eq!(
            ctx.records.get(kind).document(),
            &pair[0],
            "{}",
            kind.name()
        );
        assert_eq!(
            Some(ctx.records.get(kind).sha256()),
            text(&pair[1]).to_str(),
            "{}",
            kind.name()
        );
    }
    let edited = keeping_digest(&ctx.records, RecordKind::Frame, |document| {
        *document = Value::Null;
    });
    for kind in RecordKind::ALL {
        assert_eq!(edited.get(kind).sha256(), ctx.records.get(kind).sha256());
    }
    assert_eq!(*edited.get(RecordKind::Frame).document(), Value::Null);
    for kind in [RecordKind::Statistics, RecordKind::Policy] {
        assert_eq!(
            edited.get(kind).document(),
            ctx.records.get(kind).document()
        );
    }
    assert_ne!(ctx.records.get(RecordKind::Frame).document(), &Value::Null);
}

#[test]
fn the_recorded_worksheet_hashes_to_its_recorded_digest() {
    let ctx = context();
    assert_eq!(hexdigest(&ctx.sizing), ctx.sizing_sha256);
}

/// `ctx.rows` decides which fields a column reads: a table without `s_membership` under retention
/// refuses the citation that the recorded table passes.
#[test]
fn the_rows_a_column_reads_are_the_context_s_own() {
    const NARROW: Table = &[("retention", &["fault_local_damage"])];
    let (record, cite) = (
        record(),
        json::parse(r#""comparisons:s_membership/recovery""#).expect("JSON"),
    );
    let class = object(record.get("classes").expect("classes"))
        .get("host-loss")
        .expect("a class");
    let (name, kind, column) = (
        Text::from("host-loss"),
        Text::from("hardware"),
        Text::from("retention"),
    );
    let mut ctx = context();
    assert!(check_citation(&name, object(class), &kind, &column, &cite, &record, &ctx).is_ok());
    ctx.rows = NARROW;
    let refusal = check_citation(&name, object(class), &kind, &column, &cite, &record, &ctx)
        .expect_err("a field the context's rows leave out is refused");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert!(
        refusal
            .sentence()
            .to_str()
            .is_some_and(|sentence| sentence.ends_with("which that row never measures"))
    );
}

#[test]
fn the_frame_classes_a_class_may_name_are_the_context_s_own() {
    const NARROW: [&str; 2] = ["same-host-restart", "volume-loss-control"];
    let record = record();
    let class = object(record.get("classes").expect("classes"))
        .get("host-loss")
        .expect("a class");
    let name = Text::from("host-loss");
    let mut ctx = context();
    assert!(check_class(&name, class, &record, &ctx).is_ok());
    ctx.classes = &NARROW;
    let refusal = check_class(&name, class, &record, &ctx)
        .expect_err("a frame class outside the context's is refused");
    assert_eq!(
        *refusal.sentence(),
        "malformed acceptance record: class host-loss frame class 'warm-takeover'"
    );
}

/// `ctx.classes` decides the frame classes a comparison row admits where the row has no
/// `row_classes` entry: a table without `warm-takeover` refuses the citation the recorded table
/// passes.
#[test]
fn the_frame_classes_a_comparison_row_admits_are_the_context_s_own() {
    const NARROW: [&str; 2] = ["same-host-restart", "volume-loss-control"];
    let (record, cite) = (
        record(),
        json::parse(r#""comparisons:s_membership/recovery""#).expect("JSON"),
    );
    let class = object(member_of(&record, "classes", &Text::from("host-loss")));
    let (name, kind, column) = (
        Text::from("host-loss"),
        Text::from("hardware"),
        Text::from("retention"),
    );
    let mut ctx = context();
    let passed = check_citation(&name, class, &kind, &column, &cite, &record, &ctx);
    assert_eq!(
        passed,
        Ok((
            Value::String(Text::from("comparison")),
            Text::from("s_membership/recovery")
        ))
    );
    ctx.classes = &NARROW;
    let refusal = check_citation(&name, class, &kind, &column, &cite, &record, &ctx)
        .expect_err("a frame class outside the context's is refused");
    assert_eq!(
        *refusal.sentence(),
        "malformed acceptance record: class host-loss cites comparisons:s_membership/recovery, \
         which is no hardware comparison row of its frame class"
    );
}

fn refusal_of(row: &Object, kind: Kind) -> Refusal {
    let (results, _) = results(row);
    let [Err(refusal)] = results.as_slice() else {
        panic!("{} gives one refusal", name(row));
    };
    assert_eq!(
        refusal.kind(),
        kind,
        "{} gives a refusal of {kind:?}",
        name(row)
    );
    refusal.clone()
}

fn fault_of(row_name: &str) -> Text {
    refusal_of(row(row_name), Kind::Fault).sentence().clone()
}

/// A fault names the member it reads: a set's member, the key sought in a row's classes, and the
/// absent `controls` of a record whose tests hold an array. The catalog check reads `controls`
/// before it checks a test with `hashable`, so the absent `controls` decides the fault.
#[test]
fn a_fault_names_the_member_it_reads() {
    assert_eq!(
        fault_of("199 a Quint test that is an array"),
        "the acceptance check looks up a member of the Quint manifest's tests, an array or an \
         object, in a set"
    );
    assert_eq!(
        fault_of("243 frame class an array against an object of row classes"),
        "the acceptance check looks up an array or an object among the keys of a row's classes"
    );
    let absent = row("210 controls absent");
    let mut edits = items(absent.get("edits").expect("a row holds its edits")).to_vec();
    edits.push(
        json::parse(r#"["set", ["ctx", "catalog", "join-capture-cut-durable-suffix-model", "tests"], [[]]]"#)
            .expect("JSON"),
    );
    let refusal = refusal_of(&replaced(absent, "edits", Value::Array(edits)), Kind::Fault);
    assert_eq!(
        *refusal.sentence(),
        "the acceptance check reads member 'controls' of a catalog record, which is no object or \
         holds no such member"
    );
    assert_eq!(
        fault_of("210 a test that is an array"),
        "the acceptance check looks up a case a catalog record names, an array or an object, in a \
         set"
    );
    for (row_name, sentence) in [
        (
            "244 evidence absent",
            "the acceptance check reads member 'evidence' of a frame field, which is no object or \
             holds no such member",
        ),
        (
            "244 fields an array",
            "the acceptance check looks up a member of the frame's fields, which is no object",
        ),
        (
            "210 tests a number",
            "the acceptance check iterates a catalog record's tests, which is no text, array or \
             object",
        ),
        (
            "243 frame class a number against a text of row classes",
            "the acceptance check searches the text a row's classes for a value that is no text",
        ),
        (
            "244 evidence a number",
            "the acceptance check searches a frame field's evidence, which is no text, array or \
             object",
        ),
        (
            "244 a stage's evidence absent",
            "the acceptance check reads member 'evidence' of a frame stage, which is no object or \
             holds no such member",
        ),
        (
            "244 a stage's evidence a number",
            "the acceptance check searches a frame stage's evidence, which is no text, array or \
             object",
        ),
    ] {
        assert_eq!(fault_of(row_name), sentence, "{row_name}");
    }
}

/// The model rules read a record's tests, controls and each control's test before they hash any
/// case, and finish one record before the next: a later control without `test` decides the fault
/// over an earlier array test, and an array test of the first record decides it over a second
/// record without `tests`.
#[test]
fn a_model_source_reads_each_record_whole_before_it_hashes_a_case() {
    assert_eq!(
        fault_of("210 a later control without test beside an earlier array test"),
        "the acceptance check reads member 'test' of a control of a catalog record, which is no \
         object or holds no such member"
    );
    let passing = row("source components passes");
    let edits = json::parse(
        r#"[["set", ["ctx", "catalog", "join-capture-cut-durable-suffix-model", "tests"], [[]]],
            ["delete", ["ctx", "catalog", "join-coverage-ack-recovered-membership-model", "tests"]]]"#,
    )
    .expect("JSON");
    let refusal = refusal_of(&replaced(passing, "edits", edits), Kind::Fault);
    assert_eq!(
        *refusal.sentence(),
        "the acceptance check looks up a case a catalog record names, an array or an object, in a \
         set"
    );
    let edits = json::parse(
        r#"[["set", ["ctx", "catalog", "join-capture-cut-durable-suffix-model", "tests"], [[]]],
            ["append", ["ctx", "catalog", "join-capture-cut-durable-suffix-model", "controls"], {}]]"#,
    )
    .expect("JSON");
    let refusal = refusal_of(&replaced(passing, "edits", edits), Kind::Fault);
    assert_eq!(
        *refusal.sentence(),
        "the acceptance check reads member 'test' of a control of a catalog record, which is no \
         object or holds no such member"
    );
}

/// The library writes the list stratum's row name with the code point U+0378 itself, where the
/// interpreter writes its escape. The library refuses the escaped row and passes the raw row; the
/// interpreter does the reverse, and both pass the row without the list.
#[test]
fn a_list_stratum_with_an_unassigned_code_point_names_its_row_with_the_code_point() {
    let passed = vec![json::parse(r#"{"result": null}"#).expect("JSON")];
    let [escaped, raw] = UNASSIGNED.map(row);
    assert_eq!(expected(escaped), passed);
    let refusal = refusal_of(escaped, Kind::Refused);
    assert_eq!(
        *refusal.sentence(),
        "malformed acceptance record: class same-host-restart cites hardware retention rows \
         without [\"s_membership/['\u{378}']\"]: retention accounts for damage and the recent \
         unprotected suffix"
    );
    let refused = json::parse(
        r#"[{"refused": "malformed acceptance record: class same-host-restart cites hardware retention rows without [\"s_membership/['\\\\u0378']\"]: retention accounts for damage and the recent unprotected suffix"}]"#,
    )
    .expect("JSON");
    assert_eq!(
        Value::Array(expected(raw)),
        refused,
        "the recorded outcome of {}",
        UNASSIGNED[1]
    );
    assert_eq!(run(raw).0, passed);
    assert_eq!(run(row("class same-host-restart passes")).0, passed);
}

/// The library's refusal on each row is the recorded sentence with the escape `\u0378` replaced by
/// U+0378, and the 203 row's final owner matches `owner_after`.
#[test]
fn a_list_with_an_unassigned_code_point_is_written_with_the_code_point() {
    for row in ESCAPED.map(row) {
        let recorded = expected(row);
        let [recorded] = recorded.as_slice() else {
            panic!("{} records one outcome", name(row));
        };
        let recorded = object(recorded)
            .get("refused")
            .map(text)
            .and_then(Text::to_str)
            .unwrap_or_else(|| panic!("{} records a refusal", name(row)));
        assert!(
            recorded.contains(r"['\u0378']"),
            "{} records the escape: {recorded}",
            name(row)
        );
        let (outcomes, owner) = run(row);
        let [outcome] = outcomes.as_slice() else {
            panic!("{} gives one outcome", name(row));
        };
        let refused = object(outcome).get("refused").map(text);
        assert_eq!(
            refused.and_then(Text::to_str),
            Some(recorded.replace(r"\u0378", "\u{378}").as_str()),
            "{} refuses with the code point",
            name(row)
        );
        if let Some(after) = row.get("owner_after") {
            assert_eq!(owner, *after, "{} leaves the recorded owner", name(row));
        }
    }
}

fn replaced(row: &Object, key: &str, value: Value) -> Object {
    let mut row = row.clone();
    row.insert(key, value);
    row
}

fn panics(run: impl FnOnce()) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).is_err()
}

/// A row's call holds two members for a source or a class and five for a citation; a citation
/// call of six or of four members panics, where the recorded call runs to its fault.
#[test]
fn a_call_of_another_shape_panics() {
    let fault = row("235 a column outside the five beside no package");
    let call = call_of(fault).to_vec();
    assert_eq!(run(fault).0, expected(fault));
    let mut longer = call.clone();
    longer.push(Value::Null);
    let shorter = call[..4].to_vec();
    for call in [longer, shorter] {
        let row = replaced(fault, "calls", Value::Array(vec![Value::Array(call)]));
        assert!(panics(|| drop(run(&row))), "a call of another shape panics");
    }
    for call in [
        r#"["check_source", "components", null]"#,
        r#"["check_class", "host-loss", null]"#,
    ] {
        let calls = Value::Array(vec![json::parse(call).expect("JSON")]);
        let row = replaced(fault, "calls", calls);
        assert!(panics(|| drop(run(&row))), "{call} panics");
    }
}

#[test]
fn an_outcome_of_another_shape_panics() {
    let fault = row("235 a column outside the five beside no package");
    assert_eq!(expected(fault).len(), 1);
    for outcome in [
        r#"{"raised": null}"#,
        r#"{"raised": "KeyError", "result": null}"#,
        r#"{"refused": 1}"#,
        r#"{"raised": ""}"#,
        r#"{"raised": "ValueError"}"#,
    ] {
        let outcome = json::parse(outcome).expect("JSON");
        let row = replaced(fault, "expected", Value::Array(vec![outcome]));
        assert!(panics(|| drop(expected(&row))), "{row:?} panics");
    }
}

fn shaped(row: &Object) {
    let calls = items(row.get("calls").expect("a row holds its calls")).len();
    assert!(calls > 0, "{} makes a call", name(row));
    assert_eq!(
        expected(row).len(),
        calls,
        "{} records one outcome for each call",
        name(row)
    );
}

/// Clearing both arrays keeps one outcome per call, so the panic comes from the rule of at least
/// one call.
#[test]
fn a_row_without_calls_panics() {
    let recorded = row("order a citation before a later kind's empty columns");
    shaped(recorded);
    let empty = replaced(
        &replaced(recorded, "calls", Value::Array(Vec::new())),
        "expected",
        Value::Array(Vec::new()),
    );
    assert!(panics(|| shaped(&empty)), "a row without calls panics");
    assert!(panics(|| drop(run(&empty))), "the replay refuses the row");
}

fn edit(line: &str) -> Value {
    json::parse(line).expect("an edit is JSON")
}

/// The nested `set` and the `delete` at `-3` target distinguishable array items, so a wrong
/// resolution changes the final array.
#[test]
fn an_edit_resolves_a_negative_index_and_deletes_an_array_item() {
    let (record, _) = edited(&[
        edit(r#"["set", ["record", "probe"], [[1, 2], [3, 4], [5, 6]]]"#),
        edit(r#"["set", ["record", "probe", -1, -2], 50]"#),
        edit(r#"["delete", ["record", "probe", -3]]"#),
        edit(r#"["delete", ["record", "probe", 0, 1]]"#),
    ]);
    assert_eq!(
        *object(&record).get("probe").expect("the edited member"),
        json::parse("[[3], [50, 6]]").expect("JSON")
    );
    for outside in [
        r#"["set", ["record", "probe", -3], 0]"#,
        r#"["set", ["record", "probe", 2], 0]"#,
    ] {
        let edits = [
            edit(r#"["set", ["record", "probe"], [1, 2]]"#),
            edit(outside),
        ];
        assert!(panics(|| drop(edited(&edits))), "{outside} panics");
    }
}

/// Varying only the member count isolates edit arity as the cause of the panic.
#[test]
fn an_edit_of_another_shape_panics() {
    let set = r#"["set", ["record", "probe"], 1]"#;
    let delete = r#"["delete", ["record", "probe"]]"#;
    drop(edited(&[edit(set), edit(delete)]));
    let records = r#"["record", "sources", "components", "records"]"#;
    let first = "join-capture-cut-durable-suffix-model";
    drop(edited(&[
        edit(&format!(r#"["append", {records}, "x"]"#)),
        edit(&format!(r#"["remove", {records}, "{first}"]"#)),
    ]));
    for edits in [
        vec![edit(set), edit(r#"["delete", ["record", "probe"], null]"#)],
        vec![edit(r#"["set", ["record", "probe"], 1, null]"#)],
        vec![edit(r#"["set", ["record", "probe"]]"#)],
        vec![edit(&format!(r#"["append", {records}, "x", null]"#))],
        vec![edit(&format!(r#"["remove", {records}, "{first}", null]"#))],
    ] {
        assert!(panics(|| drop(edited(&edits))), "{edits:?} panics");
    }
}

/// Checks at `json::MAX_DEPTH` use a thread stack of this many bytes.
const DEEP_STACK: usize = 2 << 20;

fn on_deep_stack<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(DEEP_STACK)
            .spawn_scoped(scope, work)
            .expect("the thread starts")
            .join()
            .expect("the work returns")
    })
}

fn nested_one(levels: usize) -> String {
    format!("{}1{}", "[".repeat(levels), "]".repeat(levels))
}

const JUDGE: [&str; 4] = ["record", "sources", "comparisons", "judge"];

fn set(path: &[&str], value: Value) -> Value {
    let path = path.iter().copied().map(word).collect();
    Value::Array(vec![word("set"), Value::Array(path), value])
}

/// A comparison citation of a stratum that the frame holds no cell for.
const NOWHERE: &str = "comparisons:s_membership/nowhere";
const NO_ROW: &str = "malformed acceptance record: class host-loss cites \
                      comparisons:s_membership/nowhere, which is no hardware comparison row of its \
                      frame class";

/// `check_citation` includes the entire `json::MAX_DEPTH`-level citation in its refusal. For a
/// record whose comparison judge nests to the bound, `check_citation` returns the entire judge and
/// refuses a row outside the frame class, and `check_class` compares the judge with the three judge
/// words. The calling thread builds and drops each fixture, so the thread of [`DEEP_STACK`] bytes
/// runs the checks alone.
#[test]
fn the_checks_run_on_values_at_the_nesting_bound() {
    let levels = json::MAX_DEPTH;
    let cite = json::parse(&nested_one(levels)).expect("JSON");
    let refusal_sentence = format!(
        "malformed acceptance record: class host-loss cites {}, which names no source and item",
        nested_one(levels)
    );
    let judge = json::parse(&nested_one(levels - 3)).expect("JSON");
    let (record, ctx) = edited(&[set(&JUDGE, judge)]);
    let record = object(&record);
    let class = object(member_of(record, "classes", &Text::from("host-loss")));
    let (name, kind, column) = (
        Text::from("host-loss"),
        Text::from("hardware"),
        Text::from("retention"),
    );
    let comparison = json::parse(r#""comparisons:s_membership/recovery""#).expect("JSON");
    let nowhere = word(NOWHERE);
    let (refused, returned, absent, walked) = on_deep_stack(|| {
        let cited = |cite: &Value| check_citation(&name, class, &kind, &column, cite, record, &ctx);
        let walked = check_class(&name, member_of(record, "classes", &name), record, &ctx);
        (cited(&cite), cited(&comparison), cited(&nowhere), walked)
    });
    let refusal = refused.expect_err("a nested citation is refused");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(refusal.sentence().to_str(), Some(refusal_sentence.as_str()));
    let absent = absent.expect_err("a row outside the frame class is refused");
    assert_eq!(absent.kind(), Kind::Refused);
    assert_eq!(absent.sentence().to_str(), Some(NO_ROW));
    let (returned_judge, item) = returned.expect("the comparison citation passes");
    let mut level = &returned_judge;
    for _ in 0..levels - 3 {
        let Value::Array(members) = level else {
            panic!("each level of the judge is an array");
        };
        let [inner] = members.as_slice() else {
            panic!("each level of the judge holds one member");
        };
        level = inner;
    }
    assert_eq!(*level, json::parse("1").expect("JSON"));
    assert_eq!(item, "s_membership/recovery");
    assert_eq!(walked, Ok(()));
}

fn padded(padding: usize, joined: bool) -> Value {
    let pad = "x".repeat(padding);
    if joined {
        return word(&format!("warm-host-takeover {pad}"));
    }
    Value::Array(vec![word("warm-host-takeover "), word(&pad)])
}

/// `source_bytes` returns the bytes `check_source` requests and the resulting `owner`, with
/// `property` as the catalog record's property. `source_bytes` constructs the context and `owner`
/// before counting allocations.
fn source_bytes(source: &str, record_id: &str, property: Value) -> (usize, Object) {
    let (record, ctx) = edited(&[set(&["ctx", "catalog", record_id, "property"], property)]);
    let record = object(&record);
    let name = Text::from(source);
    let held = member_of(record, "sources", &name);
    let mut owner = Object::new();
    let (result, bytes) =
        crate::heap::asked(|| check_source(&name, held, record, &ctx, &mut owner));
    assert_eq!(result, Ok(()), "{source} passes");
    (bytes, owner)
}

/// For model and simulation sources, increasing `property` padding from one byte to one mebibyte
/// preserves `owner`. `check_source` requests fewer than 64 KiB above the one-byte baseline.
#[test]
fn a_source_of_another_kind_than_store_leaves_the_property_unwritten() {
    for (source, record_id) in [
        ("components", "join-capture-cut-durable-suffix-model"),
        (
            "cycles",
            "warm-cycle-histories-judge-four-verdicts-and-conserve-at-the-boundary",
        ),
    ] {
        for joined in [false, true] {
            let (short, short_owner) = source_bytes(source, record_id, padded(1, joined));
            let (long, long_owner) = source_bytes(source, record_id, padded(1 << 20, joined));
            assert_eq!(short_owner, long_owner, "{source} leaves one owner");
            assert!(
                long.saturating_sub(short) < 64 << 10,
                "{source} asks {long} bytes beside {short}"
            );
        }
    }
}

/// `class_bytes` returns the number of bytes `check_class` requests for `host-loss` when the
/// comparisons source's judge is `judge`. `class_bytes` builds the record and context before the
/// count starts.
fn class_bytes(judge: Value) -> usize {
    let (record, ctx) = edited(&[set(&JUDGE, judge)]);
    let record = object(&record);
    let name = Text::from("host-loss");
    let class = member_of(record, "classes", &name);
    let (result, bytes) = crate::heap::asked(|| check_class(&name, class, record, &ctx));
    assert_eq!(result, Ok(()), "host-loss passes");
    bytes
}

/// A judge of 100,000 numbers, or a text judge of `100_000 * size_of::<Value>()` ASCII letters,
/// cited by each of the class's comparison citations, adds less than
/// `(100_000 * size_of::<Value>()) / 16` bytes to `check_class`'s allocation requests relative to a
/// judge of one number or one letter. Under the wide array judge, `check_class` refuses a citation
/// of a row outside the frame class.
#[test]
fn a_class_borrows_the_judge_of_each_citation() {
    let one_copy = 100_000 * std::mem::size_of::<Value>();
    let ones = |width: usize| Value::Array(vec![json::parse("1").expect("JSON"); width]);
    let letters = |width: usize| word(&"j".repeat(width));
    for (narrow, wide) in [(ones(1), ones(100_000)), (letters(1), letters(one_copy))] {
        let (narrow, wide) = (class_bytes(narrow), class_bytes(wide));
        assert!(
            wide.saturating_sub(narrow) < one_copy / 16,
            "the wide judge asks {wide} bytes beside {narrow}"
        );
    }
    let retention = r#"["record", "classes", "host-loss", "evidence", "hardware", "retention"]"#;
    let cited = edit(&format!(r#"["append", {retention}, "{NOWHERE}"]"#));
    let (record, ctx) = edited(&[set(&JUDGE, ones(100_000)), cited]);
    let (record, name) = (object(&record), Text::from("host-loss"));
    let refusal = check_class(&name, member_of(record, "classes", &name), record, &ctx)
        .expect_err("a row outside the frame class is refused");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(refusal.sentence().to_str(), Some(NO_ROW));
}
