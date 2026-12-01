use std::sync::LazyLock;

use super::*;
use crate::acceptance::context_support::{
    context, context_of, keeping_digest, members, names_context, record, recorded,
};
use crate::hit_gate::Kind;
use crate::json::{self, Object, Value};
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

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn text(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a text, not {other:?}"),
    }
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

fn world() -> Value {
    let mut world = Object::new();
    world.insert("record", Value::Object(record()));
    world.insert("ctx", members());
    Value::Object(world)
}

fn step<'v>(value: &'v mut Value, key: &Value) -> &'v mut Value {
    match (value, key) {
        (Value::Object(object), Value::String(key)) => object
            .get_mut(key.to_str().expect("an edit's key is UTF-8"))
            .unwrap_or_else(|| panic!("the edit's path holds {key:?}")),
        (Value::Array(items), Value::Integer(at)) => {
            let at: usize = at.to_string().parse().expect("an index fits in usize");
            &mut items[at]
        }
        (value, key) => panic!("the edit's path steps by {key:?} into {value:?}"),
    }
}

/// `apply` edits `world` as the recording command's edits do: `set` assigns a member in place or
/// appends it to its object, `delete` removes it, `append` pushes onto an array and `remove` drops
/// the first member of an array equal to the value.
fn apply(world: &mut Value, edit: &[Value]) {
    let path = items(&edit[1]);
    let (last, steps) = path.split_last().expect("an edit's path is not empty");
    let mut holder = world;
    for key in steps {
        holder = step(holder, key);
    }
    match (
        text(&edit[0]).to_str().expect("an edit names its kind"),
        holder,
        last,
    ) {
        ("set", Value::Object(object), Value::String(key)) => {
            object.insert(key.clone(), edit[2].clone())
        }
        ("set", Value::Array(array), Value::Integer(at)) => {
            let at: usize = at.to_string().parse().expect("an index fits in usize");
            array[at] = edit[2].clone();
        }
        ("delete", Value::Object(object), Value::String(key)) => {
            object
                .remove(key.to_str().expect("an edit's key is UTF-8"))
                .expect("a deleted member is present");
        }
        ("append", holder, key) => match step(holder, key) {
            Value::Array(array) => array.push(edit[2].clone()),
            other => panic!("an append onto an array, not {other:?}"),
        },
        ("remove", holder, key) => match step(holder, key) {
            Value::Array(array) => {
                let at = array
                    .iter()
                    .position(|item| crate::python::equal(item, &edit[2]))
                    .expect("a removed member is present");
                array.remove(at);
            }
            other => panic!("a remove from an array, not {other:?}"),
        },
        (kind, holder, key) => panic!("the edit {kind} of {key:?} in {holder:?}"),
    }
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

/// The outcomes of a row's calls, in order, and the owner they leave.
fn run(row: &Object) -> (Vec<Value>, Value) {
    let mut world = world();
    for edit in items(row.get("edits").expect("a row holds its edits")) {
        apply(&mut world, items(edit));
    }
    let world = object(&world);
    let record = object(world.get("record").expect("the world holds the record"));
    let ctx = context_of(world.get("ctx").expect("the world holds the context"));
    let mut owner = row
        .get("owner")
        .map_or_else(Object::new, |owner| object(owner).clone());
    let member = |holder: &str, name: &Text| {
        let held = object(
            record
                .get(holder)
                .expect("the record holds the member a call names"),
        );
        held.get_text(name)
            .expect("the record holds the value a call names")
            .clone()
    };
    let mut outcomes = Vec::new();
    for call in items(row.get("calls").expect("a row holds its calls")) {
        let call = items(call);
        let name = text(&call[1]);
        let result = match text(&call[0]).to_str().expect("a call names its check") {
            "check_source" => {
                check_source(name, &member("sources", name), record, &ctx, &mut owner)
                    .map(|()| Value::Null)
            }
            "check_citation" => {
                let class = member("classes", name);
                check_citation(
                    name,
                    object(&class),
                    text(&call[2]),
                    text(&call[3]),
                    &call[4],
                    record,
                    &ctx,
                )
                .map(|(judge, item)| Value::Array(vec![judge, Value::String(item)]))
            }
            "check_class" => {
                check_class(name, &member("classes", name), record, &ctx).map(|()| Value::Null)
            }
            other => panic!("a row calls {other}"),
        };
        outcomes.push(outcome(result));
    }
    (outcomes, Value::Object(owner))
}

/// The recorded outcomes with each `raised` class read as the library's unnamed fault.
fn expected(row: &Object) -> Vec<Value> {
    items(row.get("expected").expect("a row holds its outcomes"))
        .iter()
        .map(|outcome| match object(outcome).get("raised") {
            Some(_) => {
                let mut raised = Object::new();
                raised.insert("raised", Value::Null);
                Value::Object(raised)
            }
            None => outcome.clone(),
        })
        .collect()
}

fn name(row: &Object) -> &str {
    text(row.get("row").expect("a row has a name"))
        .to_str()
        .expect("a row's name is UTF-8")
}

#[test]
fn each_row_gives_the_recorded_sentence_result_or_fault() {
    let mut differing = Vec::new();
    for row in rows().iter().map(object) {
        if STATED.contains(&name(row)) {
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
    assert_eq!(rows().len(), 308, "the count of recorded rows");
}

/// Each tuple holds a refusal's number, the row where it fires alone, and the control row that
/// passes and differs from it in the one member the rule reads.
const REFUSALS: [(u32, &str, &str); 35] = [
    (185, "185 source is an array", "source cycles passes"),
    (188, "188 a key is added", "source cycles passes"),
    (
        189,
        "189 issue matches no ticket",
        "189 ticket issue passes",
    ),
    (
        191,
        "191 package judge of simulation evidence",
        "source packages passes",
    ),
    (193, "193 unknown class", "source cycles passes"),
    (194, "194 unknown column", "source cycles passes"),
    (195, "195 store source outside #123", "store source passes"),
    (
        197,
        "197 package source quotes #122",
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
        "207 store record without a #123 property",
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
        "216 #122 source binds other families",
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

/// The fault row whose fault reads a member that no passing value of the same call can hold: a
/// column outside the five beside a class without a package refuses under any column of the five.
const FAULTS_WITHOUT_CONTROL: [&str; 1] = ["235 a column outside the five beside no package"];

fn single(row: &&Object) -> bool {
    items(row.get("calls").expect("a row holds its calls")).len() == 1
}

/// Each single-call fault row outside [`FAULTS_WITHOUT_CONTROL`] has a passing single-call row one
/// member apart.
#[test]
fn each_fault_fires_beside_a_control_that_passes() {
    let passing: Vec<&Object> = rows()
        .iter()
        .map(object)
        .filter(single)
        .filter(|row| object(&expected(row)[0]).get("result").is_some())
        .collect();
    let mut faults = 0;
    for row in rows().iter().map(object).filter(single) {
        let raised = object(&expected(row)[0]).get("raised").is_some();
        if !raised || FAULTS_WITHOUT_CONTROL.contains(&name(row)) {
            continue;
        }
        faults += 1;
        assert!(
            passing.iter().any(|control| apart(row, control) == 1),
            "{} stands beside a passing row one member apart",
            name(row)
        );
    }
    assert!(
        faults > 70,
        "the rows hold the recorded faults, {faults} of them"
    );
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
    let refused = object(&expected(beside_false)[0]).get("refused").is_some();
    assert!(
        refused,
        "the recorded outcome of {} is a refusal",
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
    let mut pairs: Vec<(&str, &str)> = ISSUES.to_vec();
    pairs.sort_unstable();
    pairs.dedup();
    assert_eq!(pairs.len(), ISSUES.len(), "ISSUES holds each pair once");
    let pairs = Value::Array(
        pairs
            .iter()
            .map(|&(issue, kind)| listed(&[issue, kind]))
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
        ("ISSUES", pairs),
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

/// `keeping_digest` changes the document of one kind and keeps every digest.
#[test]
fn an_edit_of_a_record_document_keeps_its_digest() {
    let ctx = context();
    let edited = keeping_digest(&ctx.records, RecordKind::Frame, |document| {
        *document = Value::Null;
    });
    for kind in RecordKind::ALL {
        assert_eq!(edited.get(kind).sha256(), ctx.records.get(kind).sha256());
    }
    assert_eq!(*edited.get(RecordKind::Frame).document(), Value::Null);
    assert_eq!(
        edited.get(RecordKind::Policy).document(),
        ctx.records.get(RecordKind::Policy).document()
    );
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
