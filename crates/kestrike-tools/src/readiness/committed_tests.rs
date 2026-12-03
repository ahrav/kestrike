use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::{Committed, context};
use crate::acceptance::{self, context_support};
use crate::hit_gate::{Kind, ObligationIds, Refusal};
use crate::json::{self, Object, Value};
use crate::measurement_frame::edits_support::{apply, string};
use crate::measurement_frame::test_support::{items, members};
use crate::python;
use crate::readiness::record_support::{self, CONTEXT, admitted_rows};
use crate::text::Text;

const ROWS: &str = include_str!("committed_recorded.json");
const RELEASE: &str = "3.9.25";
const TOP: &str = "/the-top";
const NOT_JSON: &str = " is not JSON: ";

static RECORDED: LazyLock<Object> =
    LazyLock::new(|| admitted(ROWS, CONTEXT).unwrap_or_else(|why| panic!("{why}")));

fn admitted(rows: &str, context: &str) -> Result<Object, String> {
    let rows = admitted_rows(rows, context)?;
    let named = rows.get("recorded").map(members);
    match named.and_then(|named| named.get("python")) {
        Some(Value::String(release)) if *release == RELEASE => Ok(rows),
        other => Err(format!("the rows file names another python: {other:?}")),
    }
}

fn head(key: &str) -> &'static Value {
    members(
        RECORDED
            .get("recorded")
            .expect("the rows file holds recorded"),
    )
    .get(key)
    .unwrap_or_else(|| panic!("the rows file's head holds {key}"))
}

fn rows() -> &'static [Value] {
    items(RECORDED.get("rows").expect("the rows file holds its rows"))
}

fn named(row: &Value) -> &str {
    text_of(members(row).get("name").expect("a row has a name"))
}

fn row(name: &str) -> &'static Value {
    rows()
        .iter()
        .find(|row| named(row) == name)
        .unwrap_or_else(|| panic!("a row is named {name}"))
}

fn text_of(value: &Value) -> &str {
    string(value).to_str().expect("a recorded text is UTF-8")
}

fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn texts(items: &[Text]) -> Value {
    Value::Array(items.iter().cloned().map(Value::String).collect())
}

fn object<const N: usize>(members: [(&str, Value); N]) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    Value::Object(object)
}

/// A row records a large member as an object whose `sha256` is the SHA-256 of the member's compact
/// JSON.
fn digest(value: &Value) -> Value {
    object([(
        "sha256",
        text(&python::hexdigest(json::text(value).as_bytes())),
    )])
}

fn files_value(files: &[(&'static str, Option<Vec<u8>>)]) -> Value {
    let mut object = Object::new();
    for (key, data) in files {
        let data = data.as_ref().map_or(Value::Null, |data| {
            text(std::str::from_utf8(data).expect("a recorded file is UTF-8"))
        });
        object.insert(*key, data);
    }
    Value::Object(object)
}

fn judged_value(ctx: &acceptance::Context) -> Value {
    object([
        ("manifest_sha256", text(&ctx.manifest_sha256)),
        ("quint_sha256", text(&ctx.quint_sha256)),
        ("document", ctx.document.clone()),
        ("catalog", Value::Object(ctx.catalog.clone())),
    ])
}

fn members_value(committed: &Committed) -> Value {
    let context = &committed.context;
    let cited = &context.acceptance_cited;
    let set = |set: &std::collections::BTreeSet<Text>| {
        Value::Array(set.iter().cloned().map(Value::String).collect())
    };
    object([
        ("acceptance", digest(&context.acceptance)),
        ("acceptance_gates", texts(&committed.acceptance_gates)),
        (
            "acceptance_cited",
            object([("sources", set(&cited.sources)), ("cited", set(&cited.ids))]),
        ),
        ("document", committed.document.clone()),
        ("hit_gate_open", texts(&committed.hit_gate_open)),
        ("quint_blocked", committed.quint_blocked.clone()),
        ("end_cases", Value::Array(committed.end_cases.clone())),
        ("files", digest(&files_value(&context.files))),
        ("catalog", Value::Object(context.catalog.clone())),
        ("fis", digest(&context.fis)),
        ("acceptance_ctx", judged_value(&committed.acceptance_ctx)),
        ("log", committed.log.clone()),
        (
            "gamedays",
            context.gamedays.as_ref().map_or(Value::Null, digest),
        ),
    ])
}

/// `judged` applies the row's `judged` edits to `head("judged")`, then copies `manifest_sha256`,
/// `quint_sha256`, `document` and `catalog` into the recorded acceptance context.
fn judged(row: &Object) -> acceptance::Context {
    let mut judged = head("judged").clone();
    if let Some(edits) = row.get("judged") {
        apply(&mut judged, edits);
    }
    let judged = members(&judged);
    let member = |key: &str| judged.get(key).expect("the judged members hold each key");
    let mut ctx = context_support::context();
    ctx.manifest_sha256 = text_of(member("manifest_sha256")).to_owned();
    ctx.quint_sha256 = text_of(member("quint_sha256")).to_owned();
    ctx.document = member("document").clone();
    ctx.catalog = members(member("catalog")).clone();
    ctx
}

fn given<T>(row: &Object, name: &str, value: T) -> Result<T, Refusal> {
    match row.get(&format!("{name}_refusal")) {
        Some(sentence) => Err(Refusal::refused(string(sentence).clone())),
        None => Ok(value),
    }
}

fn lists(value: &Value) -> Vec<Text> {
    items(value).iter().map(string).cloned().collect()
}

/// `run` returns the result of [`context`] under the row's stand-ins, and each stand-in's call in
/// the order of the calls.
fn run(row: &Value) -> (Result<Committed, Refusal>, Value) {
    let fields = members(row);
    let (_, recorded) = record_support::edited(row, PathBuf::from(TOP));
    let quint = text_of(fields.get("quint").unwrap_or_else(|| head("quint")))
        .as_bytes()
        .to_vec();
    let calls = RefCell::new(Vec::new());
    let call = |entry: Vec<Value>| calls.borrow_mut().push(Value::Array(entry));
    let found = context(
        Path::new(TOP),
        || {
            call(vec![text("files")]);
            given(fields, "files", recorded.files)
        },
        || {
            call(vec![text("accepted")]);
            let log = fields.get("log").cloned().unwrap_or(Value::Null);
            given(fields, "accepted", (judged(fields), log))
        },
        || {
            call(vec![text("quint")]);
            given(fields, "quint", quint)
        },
        |acceptance, ctx| {
            call(vec![text("checked"), digest(acceptance), judged_value(ctx)]);
            assert_eq!(
                format!("{ctx:?}"),
                format!("{:?}", judged(fields)),
                "{}: the acceptance context passed to checked",
                named(row)
            );
            let checked = items(fields.get("checked").unwrap_or_else(|| head("checked")));
            given(fields, "checked", (lists(&checked[0]), lists(&checked[1])))
        },
        |document, ids: &ObligationIds| {
            let mut sorted: Vec<Text> = ids.iter().map(string).cloned().collect();
            sorted.sort();
            call(vec![text("open"), document.clone(), texts(&sorted)]);
            let open = fields.get("open").unwrap_or_else(|| head("open"));
            given(fields, "open", lists(open))
        },
    );
    (found, Value::Array(calls.into_inner()))
}

fn expected(row: &Value) -> (&'static str, &Value) {
    let expected = members(
        members(row)
            .get("expected")
            .expect("a row records its outcome"),
    );
    for kind in ["value", "refusal", "fault"] {
        if let Some(value) = expected.get(kind) {
            return (kind, value);
        }
    }
    panic!("an outcome is a value, a refusal or a fault: {expected:?}");
}

fn library(name: &str) -> &'static str {
    LIBRARY
        .iter()
        .find(|(row, _)| *row == name)
        .map(|(_, sentence)| *sentence)
        .unwrap_or_else(|| panic!("the library's sentence of row {name}"))
}

/// `holds` asserts that [`context`] gives the row's recorded calls and its recorded members,
/// refusal or fault, and returns the result.
fn holds(row: &Value) -> Result<Committed, Refusal> {
    let name = named(row);
    let (found, calls) = run(row);
    let recorded_calls = members(row).get("calls").expect("a row records its calls");
    assert_eq!(&calls, recorded_calls, "{name}: the calls");
    match (&found, expected(row)) {
        (Ok(committed), ("value", value)) => {
            assert_eq!(&members_value(committed), value, "{name}: the members");
            assert_eq!(
                committed.context.root,
                PathBuf::from(TOP),
                "{name}: the root"
            );
            assert!(committed.context.packages.is_none(), "{name}: the packages");
            assert_eq!(
                format!("{:?}", committed.acceptance_ctx),
                format!("{:?}", judged(members(row))),
                "{name}: the acceptance context"
            );
        }
        (Err(refusal), ("refusal", sentence)) => {
            assert_eq!(refusal.kind(), Kind::Refused, "{name}: {refusal}");
            let sentence = text_of(sentence);
            match sentence.split_once(NOT_JSON) {
                Some((subject, _)) => assert_eq!(
                    refusal.sentence().to_str(),
                    Some(format!("{subject}{NOT_JSON}{}", library(name)).as_str()),
                    "{name}"
                ),
                None => assert_eq!(refusal.sentence().to_str(), Some(sentence), "{name}"),
            }
        }
        (Err(refusal), ("fault", _)) => {
            assert_eq!(refusal.kind(), Kind::Fault, "{name}: {refusal}");
            assert_eq!(refusal.sentence().to_str(), Some(library(name)), "{name}");
            let says = members(members(row).get("expected").expect("an outcome")).get("says");
            if let Some(key) = says
                .map(text_of)
                .and_then(|says| says.strip_prefix('\'')?.strip_suffix('\''))
            {
                assert!(library(name).ends_with(&format!(" {key}")), "{name}");
            }
        }
        (found, (kind, value)) => {
            panic!("{name}: {found:?} where the script gives {kind} {value:?}")
        }
    }
    found
}

/// The library's sentence for each row whose recorded outcome holds the interpreter's text: a
/// fault's sentence, or the reason behind ` is not JSON: `.
const LIBRARY: &[(&str, &str)] = &[
    (
        "the pinned files give fis_profiles_sha256 as absent",
        "the file is absent",
    ),
    (
        "the pinned files give acceptance_sha256 as absent",
        "the file is absent",
    ),
    (
        "the pinned files give hardware_profiles_sha256 as absent",
        "the file is absent",
    ),
    (
        "the files hold no fis_profiles_sha256",
        "the pinned files hold no member fis_profiles_sha256",
    ),
    (
        "the files hold no acceptance_sha256",
        "the pinned files hold no member acceptance_sha256",
    ),
    (
        "the files hold no hardware_profiles_sha256",
        "the pinned files hold no member hardware_profiles_sha256",
    ),
    (
        "the files hold no gamedays_sha256",
        "the pinned files hold no member gamedays_sha256",
    ),
    (
        "the catalog holds no record of END",
        "the catalog holds no record preserve-p4-retention-proposed",
    ),
    (
        "no record of END and no gamedays_sha256",
        "the catalog holds no record preserve-p4-retention-proposed",
    ),
    (
        "an acceptance record that is no object",
        "the acceptance record is no object",
    ),
    (
        "no gamedays_sha256 and an acceptance record that is no object",
        "the pinned files hold no member gamedays_sha256",
    ),
    (
        "the record of END is a list",
        "the record preserve-p4-retention-proposed is of type list, which holds no tests",
    ),
    (
        "the record of END is a text",
        "the record preserve-p4-retention-proposed is of type str, which holds no tests",
    ),
    (
        "the record of END is null",
        "the record preserve-p4-retention-proposed is of type NoneType, which holds no tests",
    ),
    (
        "the record of END holds no tests",
        "the record preserve-p4-retention-proposed holds no tests",
    ),
    (
        "the tests of END are a number",
        "the tests of the record preserve-p4-retention-proposed are of type int, which gives no members",
    ),
    (
        "the tests of END are a boolean",
        "the tests of the record preserve-p4-retention-proposed are of type bool, which gives no members",
    ),
    (
        "the tests of END are null",
        "the tests of the record preserve-p4-retention-proposed are of type NoneType, which gives no members",
    ),
    (
        "the record of END holds no controls",
        "the record preserve-p4-retention-proposed holds no controls",
    ),
    (
        "the controls of END are a number",
        "the controls of the record preserve-p4-retention-proposed are of type int, which gives no members",
    ),
    (
        "the controls of END are a boolean",
        "the controls of the record preserve-p4-retention-proposed are of type bool, which gives no members",
    ),
    (
        "the controls of END are null",
        "the controls of the record preserve-p4-retention-proposed are of type NoneType, which gives no members",
    ),
    (
        "the controls of END are a text",
        "a control of the record preserve-p4-retention-proposed is of type str, which holds no test",
    ),
    (
        "the controls of END are an object",
        "a control of the record preserve-p4-retention-proposed is of type str, which holds no test",
    ),
    (
        "the controls of END are a list holding a list",
        "a control of the record preserve-p4-retention-proposed is of type list, which holds no test",
    ),
    (
        "the controls of END are a list holding a text",
        "a control of the record preserve-p4-retention-proposed is of type str, which holds no test",
    ),
    (
        "the controls of END are a list holding null",
        "a control of the record preserve-p4-retention-proposed is of type NoneType, which holds no test",
    ),
    (
        "a control of END holds no test",
        "a control of the record preserve-p4-retention-proposed holds no test",
    ),
    (
        "the Quint manifest is a list",
        "the Quint manifest is of type list, which holds no blocked",
    ),
    (
        "the Quint manifest is a text",
        "the Quint manifest is of type str, which holds no blocked",
    ),
    (
        "the Quint manifest is a number",
        "the Quint manifest is of type int, which holds no blocked",
    ),
    (
        "the Quint manifest is null",
        "the Quint manifest is of type NoneType, which holds no blocked",
    ),
    (
        "the Quint manifest is an object without blocked",
        "the Quint manifest holds no blocked",
    ),
    (
        "a Quint manifest without blocked and END without tests",
        "the Quint manifest holds no blocked",
    ),
    (
        "the bytes under fis_profiles_sha256 are no JSON",
        "expected a key at byte 1",
    ),
    (
        "the bytes under acceptance_sha256 are no JSON",
        "expected a key at byte 1",
    ),
    (
        "the bytes under hardware_profiles_sha256 are no JSON",
        "expected a key at byte 1",
    ),
    (
        "the game-day catalog is no JSON",
        "expected a key at byte 1",
    ),
    ("the Quint manifest is no JSON", "expected a key at byte 1"),
    (
        "the record of END holds neither tests nor controls",
        "the record preserve-p4-retention-proposed holds no tests",
    ),
    (
        "the tests of END are a number and it holds no controls",
        "the tests of the record preserve-p4-retention-proposed are of type int, which gives no members",
    ),
    (
        "the game-day catalog is no JSON and END holds no tests",
        "the record preserve-p4-retention-proposed holds no tests",
    ),
    (
        "the game-day catalog is no JSON and the Quint manifest holds no blocked",
        "the Quint manifest holds no blocked",
    ),
    (
        "the fault-injection profiles and the acceptance record are no JSON",
        "expected a key at byte 1",
    ),
    (
        "the acceptance record and the hardware manifest are no JSON",
        "expected a key at byte 1",
    ),
    (
        "no hardware_profiles_sha256 and an acceptance record that is no JSON",
        "expected a key at byte 1",
    ),
];

fn case(case: &str) -> Vec<&'static Value> {
    let rows: Vec<_> = rows()
        .iter()
        .filter(|row| members(row).get("case").map(text_of) == Some(case))
        .collect();
    assert!(!rows.is_empty(), "the rows of {case}");
    rows
}

fn calls(row: &Value) -> &[Value] {
    items(members(row).get("calls").expect("a row records its calls"))
}

fn called(row: &Value, name: &str) -> bool {
    calls(row).iter().any(|call| items(call)[0] == text(name))
}

fn call<'r>(row: &'r Value, name: &str) -> &'r [Value] {
    calls(row)
        .iter()
        .map(items)
        .find(|call| call[0] == text(name))
        .unwrap_or_else(|| panic!("row {} calls {name}", named(row)))
}

/// `beside_its_control` asserts the row and the control it names, and that their recorded outcomes
/// differ, so the one input the row changes decides the outcome.
fn beside_its_control(
    row: &Value,
    checked: &mut BTreeSet<&'static str>,
) -> (Result<Committed, Refusal>, &'static Value) {
    let name = named(row);
    let control = row_of(members(row).get("control").map(text_of), name);
    let found = holds(row);
    if checked.insert(named(control)) {
        let _ = holds(control);
    }
    assert_ne!(
        members(row).get("expected"),
        members(control).get("expected"),
        "{name}"
    );
    (found, control)
}

fn row_of(name: Option<&str>, of: &str) -> &'static Value {
    row(name.unwrap_or_else(|| panic!("row {of} names its control")))
}

fn file(files: &[(&'static str, Option<Vec<u8>>)], key: &str) -> Value {
    let (_, data) = files
        .iter()
        .find(|(name, _)| *name == key)
        .expect("the row's files hold the key");
    let data = std::str::from_utf8(data.as_deref().expect("the file is present"));
    json::parse_unique(data.expect("the file is UTF-8")).expect("the file is JSON")
}

fn refused_before_the_acceptance_context(case: &str) {
    let mut checked = BTreeSet::new();
    for row in self::case(case) {
        let name = named(row);
        let (found, control) = beside_its_control(row, &mut checked);
        assert!(found.is_err(), "{name}");
        assert!(
            !called(row, "accepted"),
            "{name}: the acceptance context is built"
        );
        assert!(
            called(control, "accepted"),
            "{name}: the control builds no acceptance context"
        );
    }
}

#[test]
fn the_context_carries_the_evidence_of_the_bytes_it_pins() {
    let row = row("the acceptance record of these bytes");
    let committed = holds(row).expect("the context of the edited acceptance record");
    let base = holds(self::row("the base context")).expect("the base context");
    let (_, recorded) = record_support::edited(row, PathBuf::from(TOP));
    let acceptance = file(&recorded.files, "acceptance_sha256");
    assert_eq!(committed.context.acceptance, acceptance);
    assert_ne!(committed.context.acceptance, base.context.acceptance);
    let checked = call(row, "checked");
    assert_eq!(checked[..2], [text("checked"), digest(&acceptance)]);
    assert_eq!(checked[2], judged_value(&committed.acceptance_ctx));
    let judged = object([("judged", Value::Bool(true))]);
    let ids = Value::Array(vec![text(super::END)]);
    assert_eq!(call(row, "open"), [text("open"), judged.clone(), ids]);
    assert_eq!(
        committed.hit_gate_open,
        lists(&texts_of(["item-a", "item-b"]))
    );
    assert_eq!(
        committed.acceptance_gates,
        lists(&texts_of(["gate-a", "gate-b"]))
    );
    let quint = json::parse_unique(text_of(head("quint"))).expect("the recorded Quint manifest");
    assert_eq!(
        Some(&committed.quint_blocked),
        members(&quint).get("blocked")
    );
    let cases = ["case-a", "case-b", "control-a", "control-b"];
    assert_eq!(Value::Array(committed.end_cases.clone()), texts_of(cases));
    assert_eq!(committed.document, judged);
    assert_eq!(committed.context.files, recorded.files);
    assert_eq!(committed.context.root, PathBuf::from(TOP));
}

fn texts_of<const N: usize>(items: [&str; N]) -> Value {
    Value::Array(items.into_iter().map(text).collect())
}

#[test]
fn a_blocked_control_of_the_end_obligation_contradicts_the_end_contract_lift() {
    let committed = holds(row("a blocked control of the END obligation"))
        .expect("the context of the blocking Quint manifest");
    let cases = ["case-a", "case-b", "control-a", "control-b"];
    assert_eq!(Value::Array(committed.end_cases), texts_of(cases));
    let why = text("a provider premise no case establishes");
    assert_eq!(committed.quint_blocked, object([("control-b", why)]));
}

#[test]
fn evidence_other_than_the_judged_bytes_is_refused() {
    let mut checked = BTreeSet::new();
    for row in case("evidence_other_than_the_judged_bytes_is_refused") {
        if members(row).get("control").is_none() {
            holds(row).unwrap_or_else(|refusal| panic!("{}: {refusal}", named(row)));
            continue;
        }
        let (found, control) = beside_its_control(row, &mut checked);
        assert!(found.is_err(), "{}", named(row));
        assert!(called(control, "accepted"), "{}", named(row));
    }
    for name in [
        "the acceptance record repeats a key",
        "the hardware manifest repeats a key",
    ] {
        assert!(!called(row(name), "accepted"), "{name}");
    }
}

#[test]
fn an_absent_always_pinned_file_is_refused_before_the_acceptance_context() {
    refused_before_the_acceptance_context(
        "an_absent_always_pinned_file_is_refused_before_the_acceptance_context",
    );
}

#[test]
fn a_fault_injection_table_without_a_profiles_map_is_refused_before_the_acceptance_context() {
    refused_before_the_acceptance_context(
        "a_fault_injection_table_without_a_profiles_map_is_refused_before_the_acceptance_context",
    );
}

/// The context returns the refusing stand-in's sentence, and that stand-in is the last one called.
#[test]
fn a_refusal_of_a_function_the_context_calls_passes_on() {
    let mut checked = BTreeSet::new();
    for row in case("a_refusal_of_a_function_the_context_calls_passes_on") {
        let name = named(row);
        let (found, _) = beside_its_control(row, &mut checked);
        let refusal = found.expect_err(name);
        let (stand_in, _) = name
            .split_once(' ')
            .expect("a row names its stand-in first");
        assert_eq!(
            refusal.sentence().to_str(),
            Some(format!("{stand_in} refuses").as_str())
        );
        let last = calls(row).last().expect("a row calls a stand-in");
        assert_eq!(items(last)[0], text(stand_in), "{name}");
    }
}

/// When `open` refuses and the game-day catalog repeats a key, the context returns `open`'s
/// refusal; the control, where `open` returns its items, refuses the repeated key.
#[test]
fn the_game_day_catalog_is_parsed_behind_the_hit_gate_s_check() {
    let row = row("open refuses and the game-day catalog repeats a key");
    let (found, control) = beside_its_control(row, &mut BTreeSet::new());
    let refusal = found.expect_err("open refuses");
    assert_eq!(refusal.sentence().to_str(), Some("open refuses"));
    assert!(called(control, "open"));
    holds(self::row("open refuses")).expect_err("open refuses alone");
}

/// Each row pairs two broken inputs ahead of the acceptance context; the outcome is the earlier
/// step's, and its control, which breaks the later input alone, gives the later step's.
#[test]
fn the_steps_ahead_of_the_acceptance_context_come_in_order() {
    let mut checked = BTreeSet::new();
    for row in case("the_steps_ahead_of_the_acceptance_context_come_in_order") {
        let (found, control) = beside_its_control(row, &mut checked);
        found.expect_err(named(row));
        assert_eq!(calls(row).len(), 1, "{}", named(row));
        assert_eq!(calls(control).len(), 1, "{}", named(row));
    }
}

#[test]
fn each_fault_comes_at_its_step() {
    let mut checked = BTreeSet::new();
    for row in case("each_fault_comes_at_its_step") {
        let name = named(row);
        let (found, _) = beside_its_control(row, &mut checked);
        assert_eq!(found.expect_err(name).kind(), Kind::Fault, "{name}");
    }
    let unopened = [
        "the files hold no gamedays_sha256",
        "the catalog holds no record of END",
        "an acceptance record that is no object",
    ];
    for name in unopened {
        let control = row_of(members(row(name)).get("control").map(text_of), name);
        assert!(
            called(row(name), "checked") && !called(row(name), "open"),
            "{name}"
        );
        assert!(called(control, "open"), "{name}");
    }
    for name in [
        "the record of END holds no tests",
        "the Quint manifest is an object without blocked",
    ] {
        assert!(called(row(name), "open"), "{name}");
    }
}

#[test]
fn the_end_cases_are_the_tests_then_each_control_s_test() {
    let mut ordered = 0;
    for row in case("the_end_cases_are_the_tests_then_each_control_s_test") {
        let committed = holds(row).unwrap_or_else(|refusal| panic!("{}: {refusal}", named(row)));
        let cases = match named(row) {
            "the tests of END are a text" => ["a", "b", "control-a", "control-b"],
            "the tests of END are an object" => ["case-b", "case-a", "control-a", "control-b"],
            _ => continue,
        };
        assert_eq!(Value::Array(committed.end_cases), texts_of(cases));
        ordered += 1;
    }
    assert_eq!(ordered, 2);
}

#[test]
fn each_optional_file_present_or_absent_gives_the_context() {
    for row in case("each_optional_file_present_or_absent_gives_the_context") {
        if let Err(refusal) = holds(row) {
            panic!("{}: {refusal}", named(row));
        }
    }
}

/// An absent game-day catalog gives `gamedays` as `None`, where the base context's present catalog
/// gives the parsed catalog.
#[test]
fn an_absent_game_day_catalog_gives_none() {
    let absent = holds(row("the game-day catalog absent")).expect("the context without a catalog");
    assert!(absent.context.gamedays.is_none());
    let base = holds(row("the base context")).expect("the base context");
    let (_, recorded) = record_support::edited(row("the base context"), PathBuf::from(TOP));
    assert_eq!(
        base.context.gamedays,
        Some(file(&recorded.files, "gamedays_sha256"))
    );
}

#[test]
fn a_file_changed_between_its_two_reads_is_refused() {
    let mut checked = BTreeSet::new();
    for row in case("a_file_changed_between_its_two_reads_is_refused") {
        let (found, _) = beside_its_control(row, &mut checked);
        let refusal = found.expect_err(named(row));
        assert!(
            refusal
                .sentence()
                .ends_with(&Text::from(" changed while the check read it"))
        );
    }
}

#[test]
fn bytes_that_are_no_json_are_refused() {
    let mut checked = BTreeSet::new();
    for row in case("bytes_that_are_no_json_are_refused") {
        let (found, _) = beside_its_control(row, &mut checked);
        found.expect_err(named(row));
    }
}

/// Every row gives its recorded outcome and belongs to a case, and [`LIBRARY`] names exactly the
/// rows whose recorded outcome is a fault or a refusal whose sentence contains ` is not JSON: `.
#[test]
fn every_row_gives_the_recorded_outcome() {
    for row in rows() {
        let _ = holds(row);
        assert!(members(row).get("case").is_some(), "{}", named(row));
    }
    let mut stated: Vec<&str> = rows()
        .iter()
        .filter(|row| match expected(row) {
            ("fault", _) => true,
            ("refusal", sentence) => text_of(sentence).contains(NOT_JSON),
            _ => false,
        })
        .map(named)
        .collect();
    let mut listed: Vec<&str> = LIBRARY.iter().map(|(name, _)| *name).collect();
    stated.sort_unstable();
    listed.sort_unstable();
    assert_eq!(stated, listed);
}

/// `admitted` takes the rows file, which records the context's name, SHA-256 and commit and the
/// interpreter's release, and rejects changed context bytes or another release.
#[test]
fn the_rows_file_names_the_recorded_context_and_its_commit() {
    assert!(admitted(ROWS, CONTEXT).is_ok());
    assert!(admitted(ROWS, &format!("{CONTEXT} ")).is_err());
    let release = format!("\"python\": \"{RELEASE}\"");
    assert!(ROWS.contains(&release));
    let other = ROWS.replacen(&release, "\"python\": \"3.9.24\"", 1);
    assert!(admitted(&other, CONTEXT).is_err());
    let commit = "\"commit\": \"fb5eb21674ef48188a8ad726825696081420d71c\"";
    assert!(ROWS.contains(commit));
    let moved = ROWS.replacen(
        commit,
        "\"commit\": \"0000000000000000000000000000000000000000\"",
        1,
    );
    assert!(admitted(&moved, CONTEXT).is_err());
}

fn base_files() -> Vec<(&'static str, Option<Vec<u8>>)> {
    record_support::edited(row("the base context"), PathBuf::from(TOP))
        .1
        .files
}

const STAND_INS: [&str; 5] = ["files", "accepted", "quint", "checked", "open"];

fn run_with(
    files: Vec<(&'static str, Option<Vec<u8>>)>,
    refusing: Option<(&str, Refusal)>,
) -> (Result<Committed, Refusal>, Vec<&'static str>) {
    let base = members(row("the base context"));
    let calls = RefCell::new(Vec::new());
    let quint = text_of(head("quint")).as_bytes().to_vec();
    let called = |name: &'static str| {
        calls.borrow_mut().push(name);
        match &refusing {
            Some((stand_in, refusal)) if *stand_in == name => Err(refusal.clone()),
            _ => Ok(()),
        }
    };
    let found = context(
        Path::new(TOP),
        || called("files").map(|()| files),
        || called("accepted").map(|()| (judged(base), Value::Null)),
        || called("quint").map(|()| quint),
        |_, _| called("checked").map(|()| (Vec::new(), Vec::new())),
        |_, _| called("open").map(|()| Vec::new()),
    );
    (found, calls.into_inner())
}

fn with_twice(key: &str) -> Vec<(&'static str, Option<Vec<u8>>)> {
    let mut files = base_files();
    let (name, _) = *files
        .iter()
        .find(|(name, _)| *name == key)
        .expect("the base files hold the key");
    files.push((name, Some(b"{}".to_vec())));
    files
}

#[test]
fn pinned_files_that_hold_a_read_key_twice_are_a_fault() {
    for files in [
        base_files(),
        with_twice("runbooks_sha256"),
        with_twice("alarms_sha256"),
    ] {
        let (found, calls) = run_with(files.clone(), None);
        let committed = found.unwrap_or_else(|refusal| panic!("{refusal}"));
        assert_eq!(committed.context.files, files);
        assert_eq!(calls, STAND_INS);
    }
    for (key, reached) in [
        ("fis_profiles_sha256", 1),
        ("acceptance_sha256", 1),
        ("hardware_profiles_sha256", 1),
        ("gamedays_sha256", 4),
    ] {
        let (found, calls) = run_with(with_twice(key), None);
        let fault = found.expect_err(key);
        assert_eq!(fault.kind(), Kind::Fault);
        let sentence = format!("the pinned files hold the member {key} twice");
        assert_eq!(fault.sentence().to_str(), Some(sentence.as_str()));
        assert_eq!(calls, STAND_INS[..reached]);
    }
}

#[test]
fn a_fault_of_a_function_the_context_calls_passes_on_as_a_fault() {
    let (found, calls) = run_with(base_files(), None);
    assert!(found.is_ok(), "{found:?}");
    assert_eq!(calls, STAND_INS);
    let sentence = Text::from("the stand-in faults");
    for (at, stand_in) in STAND_INS.into_iter().enumerate() {
        for given in [
            Refusal::fault(sentence.clone()),
            Refusal::refused(sentence.clone()),
        ] {
            let (found, calls) = run_with(base_files(), Some((stand_in, given.clone())));
            assert_eq!(found.expect_err(stand_in), given);
            assert_eq!(calls, STAND_INS[..=at]);
        }
    }
}

#[test]
fn each_case_holds_its_recorded_rows() {
    let counts = [
        ("the_context_carries_the_evidence_of_the_bytes_it_pins", 2),
        (
            "a_blocked_control_of_the_end_obligation_contradicts_the_end_contract_lift",
            1,
        ),
        ("evidence_other_than_the_judged_bytes_is_refused", 8),
        (
            "an_absent_always_pinned_file_is_refused_before_the_acceptance_context",
            4,
        ),
        (
            "a_fault_injection_table_without_a_profiles_map_is_refused_before_the_acceptance_context",
            7,
        ),
        ("a_refusal_of_a_function_the_context_calls_passes_on", 5),
        (
            "the_game_day_catalog_is_parsed_behind_the_hit_gate_s_check",
            1,
        ),
        ("the_steps_ahead_of_the_acceptance_context_come_in_order", 5),
        ("each_fault_comes_at_its_step", 35),
        ("the_end_cases_are_the_tests_then_each_control_s_test", 8),
        ("each_optional_file_present_or_absent_gives_the_context", 4),
        ("a_file_changed_between_its_two_reads_is_refused", 5),
        ("bytes_that_are_no_json_are_refused", 5),
    ];
    for (name, count) in counts {
        assert_eq!(case(name).len(), count, "{name}");
    }
    let total: usize = counts.iter().map(|(_, count)| count).sum();
    assert_eq!(total, rows().len());
}

fn with_file(key: &str, data: Option<&[u8]>) -> Vec<(&'static str, Option<Vec<u8>>)> {
    let mut files = base_files();
    let (_, held) = files
        .iter_mut()
        .find(|(name, _)| *name == key)
        .expect("the base files hold the key");
    *held = data.map(<[u8]>::to_vec);
    files
}

fn refused_as_no_json(data: &[u8]) {
    let (found, calls) = run_with(with_file("fis_profiles_sha256", Some(data)), None);
    let refusal = found.expect_err("the profiles are refused");
    assert_eq!(refusal.kind(), Kind::Refused);
    let sentence = refusal.sentence().to_str().expect("a sentence of UTF-8");
    assert!(
        sentence.starts_with("fault-injection profiles is not JSON: "),
        "{sentence}"
    );
    assert_eq!(calls, ["files"]);
}

fn read(data: &[u8]) {
    let (found, calls) = run_with(with_file("fis_profiles_sha256", Some(data)), None);
    assert!(found.is_ok(), "{found:?}");
    assert_eq!(calls, STAND_INS);
}

#[test]
fn bytes_other_than_utf_8_are_refused_as_no_json() {
    let document = r#"{"profiles": {}}"#;
    read(document.as_bytes());
    let wide: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain(document.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    refused_as_no_json(&wide);
    read(br#"{"profiles": {}, "note": "\ud800"}"#);
    refused_as_no_json(b"{\"profiles\": {}, \"note\": \"\xed\xa0\x80\"}");
}

#[test]
fn nesting_up_to_the_reader_s_limit_is_read() {
    let nested = |arrays: usize| {
        format!(
            r#"{{"profiles": {{}}, "deep": {}{}}}"#,
            "[".repeat(arrays),
            "]".repeat(arrays)
        )
    };
    read(nested(json::MAX_DEPTH - 1).as_bytes());
    refused_as_no_json(nested(json::MAX_DEPTH).as_bytes());
}

#[test]
fn a_present_game_day_catalog_of_null_gives_its_parsed_null() {
    let (found, _) = run_with(with_file("gamedays_sha256", Some(b"null")), None);
    let committed = found.unwrap_or_else(|refusal| panic!("{refusal}"));
    assert_eq!(committed.context.gamedays, Some(Value::Null));
    let (found, _) = run_with(with_file("gamedays_sha256", None), None);
    let committed = found.unwrap_or_else(|refusal| panic!("{refusal}"));
    assert_eq!(committed.context.gamedays, None);
}
