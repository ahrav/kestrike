//! These tests check `load_registry`, `policy_gaps` and `judge_registry` against the rows of
//! `registry_recorded.json`, whose head names the commit, the interpreter, the machine, the recorder's
//! command with its program and each file the recorder loaded with its blob. A row of `load_registry`
//! holds the registry's text, its bytes in hexadecimal, or the edits of the committed registry of
//! `fixtures`, with the baseline the call passes and the script's result: the count of rows loaded, a
//! refusal's code and reason, or the class of the exception raised. The script read the registry as
//! `registry.json` in a directory of its own, and each case replaces that name in a reason by the path it
//! reads. A row of `policy_gaps` holds its rows and the day, and a row of `judge_registry` names its
//! registry's row of `load_registry`, its cfgs, module, listing of `fixtures` and day. The `stated` member
//! names the difference between the library's result and the script's.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use sha1::Sha1;

use super::{Registry, judge_registry, load_registry, policy_gaps};
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;
use crate::selector::{Day, Error, TOOL_FAILURE};
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("registry_recorded.json"))
        .expect("the recorded document is JSON")
});

const WORDS: &str = "the words behind unreadable registry <path>: are the library s own";
const READ: &str =
    "load_registry passes on the refusal of read, whose words are those of the library";
const FAULT: &str = "the library returns a fault in its own words where the script raises";
const UNASSIGNED: &str = "the library writes a code point that Unicode 13.0 leaves unassigned as it is, where the script escapes it";
const BAND: &str = "the library reads a registry nested from the level past the script s to 1000 levels, where the script raises RecursionError";
const NUL: &str = "load_registry passes on the refusal of read for a path with a NUL byte, where the script refuses it as an unreadable registry with the interpreter s words";

fn at<'a>(value: &'a Value, key: &str) -> &'a Value {
    member(value, key).unwrap_or_else(|| panic!("{key} in {value:?}"))
}

fn member<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    let Value::Object(object) = value else {
        panic!("an object, not {value:?}");
    };
    object.get(key)
}

fn text_of(value: &Value) -> &Text {
    let Value::String(text) = value else {
        panic!("a text, not {value:?}");
    };
    text
}

fn str_of(value: &Value) -> &str {
    text_of(value).to_str().expect("a text of scalar values")
}

fn array(value: &Value) -> &[Value] {
    let Value::Array(items) = value else {
        panic!("an array, not {value:?}");
    };
    items
}

fn rows(function: &str) -> &'static [Value] {
    array(at(&RECORDED, function))
}

fn row(function: &str, name: &str) -> &'static Value {
    rows(function)
        .iter()
        .find(|row| str_of(at(row, "name")) == name)
        .unwrap_or_else(|| panic!("the recorded document holds the row {name} of {function}"))
}

fn stated(row: &Value) -> Option<&str> {
    member(row, "stated").map(str_of)
}

fn script(row: &Value) -> &Value {
    at(row, "script")
}

/// `reason` is the script's refusal reason of `row`, or `None` where the script returned or raised.
fn reason(row: &Value) -> Option<&Text> {
    member(script(row), "refused").map(|refused| text_of(at(refused, "reason")))
}

fn raised(row: &Value) -> Option<&str> {
    member(script(row), "raised").map(str_of)
}

fn committed() -> &'static [Value] {
    static ROWS: LazyLock<Value> = LazyLock::new(|| {
        let text = text_of(at(at(&RECORDED, "fixtures"), "committed registry"));
        json::parse(text.to_str().expect("scalar values")).expect("the committed registry is JSON")
    });
    array(at(&ROWS, "rows"))
}

fn index(value: &Value) -> usize {
    let Value::Integer(integer) = value else {
        panic!("an integer, not {value:?}");
    };
    integer.to_string().parse().expect("a small integer")
}

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hexadecimal digits"))
        .collect()
}

fn document(rows: Vec<Value>, members: &[Value]) -> Vec<u8> {
    let mut document = Object::new();
    for pair in members {
        let pair = array(pair);
        let key = text_of(&pair[0]).clone();
        let value = if key == "rows" {
            Value::Array(rows.clone())
        } else {
            pair[1].clone()
        };
        document.insert(key, value);
    }
    json::text(&Value::Object(document)).into_bytes()
}

/// `registry_bytes` gives the bytes the case writes for a row of `load_registry`: the row's text, its
/// hexadecimal bytes, or the committed rows with the row's edits written as JSON.
fn registry_bytes(row: &Value) -> Vec<u8> {
    let registry = at(row, "registry");
    if let Some(text) = member(registry, "text") {
        return text_of(text).as_bytes().to_vec();
    }
    if let Some(hex) = member(registry, "hex") {
        return bytes(str_of(hex));
    }
    let edited = at(registry, "edited");
    let mut rows = Vec::new();
    for segment in array(at(edited, "segments")) {
        match member(segment, "committed") {
            Some(range) => {
                let range = array(range);
                rows.extend_from_slice(&committed()[index(&range[0])..index(&range[1])]);
            }
            None => rows.push(at(segment, "row").clone()),
        }
    }
    document(rows, array(at(edited, "members")))
}

fn write_new(path: &Path, bytes: &[u8]) {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `Loaded` keeps the scratch directory of a load while a case reads its path again.
struct Loaded {
    _scratch: Scratch,
    path: PathBuf,
    result: Result<Registry, Error>,
}

/// `load` makes the path that a row of `load_registry` names and loads it: the registry's bytes as
/// `registry.json`, a directory, an absent name in the scratch directory, or the path as the row spells
/// it.
fn load(row: &Value) -> Loaded {
    let scratch = Scratch::new("selector-registry");
    let name = str_of(at(row, "path"));
    let path = match name {
        "registry.json" => {
            let path = scratch.0.join(name);
            write_new(&path, &registry_bytes(row));
            path
        }
        "registry directory" => {
            let path = scratch.0.join(name);
            DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .expect("the directory is made");
            path
        }
        "absent" => scratch.0.join(name),
        other => PathBuf::from(other),
    };
    let result = load_registry(&path, str_of(at(row, "baseline")));
    Loaded {
        _scratch: scratch,
        path,
        result,
    }
}

fn failure(error: &Error) -> Value {
    let mut out = Object::new();
    match error {
        Error::Refused(refusal) => {
            let mut refused = Object::new();
            let code =
                u64::try_from(refusal.code()).expect("a refusal's code is no negative number");
            refused.insert("code", Value::Integer(Integer::from(code)));
            refused.insert("reason", Value::String(refusal.reason().clone()));
            out.insert("refused", Value::Object(refused));
        }
        Error::Fault(sentence) => out.insert("fault", Value::String(sentence.clone())),
    }
    Value::Object(out)
}

fn loaded_form(result: &Result<Registry, Error>) -> Value {
    match result {
        Ok(registry) => {
            let mut out = Object::new();
            out.insert("rows", Value::Integer(Integer::from(registry.rows().len())));
            Value::Object(out)
        }
        Err(error) => failure(error),
    }
}

fn gaps_form(result: &Result<Vec<Text>, Error>) -> Value {
    match result {
        Ok(gaps) => {
            let mut out = Object::new();
            let gaps = gaps.iter().cloned().map(Value::String).collect();
            out.insert("gaps", Value::Array(gaps));
            Value::Object(out)
        }
        Err(error) => failure(error),
    }
}

/// `expected` is the script's result of a row of `load_registry` with the name the script read replaced by
/// `path` in a reason.
fn expected(row: &Value, path: &Path) -> Value {
    let mut expected = script(row).clone();
    if let Value::Object(out) = &mut expected
        && let Some(Value::Object(refused)) = out.get_mut("refused")
        && let Some(Value::String(reason)) = refused.get_mut("reason")
    {
        let recorded = Text::from(format!(" {}: ", str_of(at(row, "path"))));
        *reason = reason.replace(&recorded, &crate::text::text!(" ", path, ": "));
    }
    expected
}

fn reason_of(form: &Value) -> &Text {
    text_of(at(at(form, "refused"), "reason"))
}

fn code_of(form: &Value) -> i32 {
    i32::try_from(index(at(at(form, "refused"), "code"))).expect("a small code")
}

/// `agrees` asserts that the library's `found` result of `row` is the script's `expected` one, or differs
/// from it as the row's stated difference says.
fn agrees(row: &Value, found: &Value, expected: &Value) {
    let name = str_of(at(row, "name"));
    match stated(row) {
        None => assert_eq!(found, expected, "the row {name}"),
        Some(WORDS) => {
            assert_eq!(code_of(found), TOOL_FAILURE, "the row {name}");
            assert_eq!(code_of(expected), TOOL_FAILURE, "the row {name}");
            let words = reason_of(expected).partition(b':').0;
            let ours = reason_of(found).partition(b':').0;
            assert_eq!(ours, words, "the row {name}: {found:?}");
            assert!(
                ours.starts_with(&Text::from("unreadable registry ")),
                "the row {name}"
            );
        }
        Some(FAULT) => {
            assert!(
                member(found, "fault").is_some(),
                "the row {name}: {found:?}"
            );
            assert!(member(expected, "raised").is_some(), "the row {name}");
        }
        Some(UNASSIGNED) => {
            assert_eq!(code_of(found), code_of(expected), "the row {name}");
            let escaped =
                reason_of(expected).replace(&Text::from("\\u0378"), &Text::from("\u{378}"));
            assert_eq!(*reason_of(found), escaped, "the row {name}");
        }
        Some(BAND) => {
            assert!(member(found, "rows").is_some(), "the row {name}: {found:?}");
            assert_eq!(raised(row), Some("RecursionError"), "the row {name}");
        }
        Some(READ | NUL) => {
            assert_eq!(code_of(found), TOOL_FAILURE, "the row {name}");
            assert_eq!(code_of(expected), TOOL_FAILURE, "the row {name}");
            let input = Text::from("unreadable input ");
            let theirs = if stated(row) == Some(NUL) {
                Text::from("unreadable registry ")
            } else {
                input.clone()
            };
            let named = reason_of(found).partition(b':').0;
            let script_named = reason_of(expected)
                .partition(b':')
                .0
                .replace(&theirs, &input);
            assert_eq!(named, script_named, "the row {name}: {found:?}");
            assert!(named.starts_with(&input), "the row {name}: {found:?}");
        }
        Some(other) => panic!("the row {name} states a difference no case reads: {other}"),
    }
}

/// `holds_the_document_s_rows` asserts that `registry` holds the rows of the document at `path` in order,
/// each under the key of its `cfg`, `target` and `id`.
fn holds_the_document_s_rows(path: &Path, registry: &Registry) {
    let text = crate::selector::read(path).expect("the registry reads");
    let document =
        json::parse(text.to_str().expect("scalar values")).expect("the registry is JSON");
    let rows = crate::python::iterated(at(&document, "rows")).expect("the rows are walked");
    assert_eq!(registry.rows().len(), rows.len(), "{}", path.display());
    for (loaded, row) in registry.rows().iter().zip(rows.iter()) {
        let Value::Object(object) = row else {
            panic!("a loaded row is an object, not {row:?}");
        };
        assert_eq!(loaded.object(), object);
        let field = |name: &str| text_of(at(row, name)).clone();
        let key = (field("cfg"), field("target"), field("id"));
        assert_eq!(*loaded.key(), key);
        assert_eq!(registry.get(&key), Some(loaded));
        assert_eq!(loaded.class(), str_of(at(row, "class")));
    }
}

fn load_agrees(row: &Value) -> Loaded {
    let loaded = load(row);
    agrees(
        row,
        &loaded_form(&loaded.result),
        &expected(row, &loaded.path),
    );
    if let Ok(registry) = &loaded.result {
        holds_the_document_s_rows(&loaded.path, registry);
    }
    loaded
}

fn registry_of(name: &str) -> Registry {
    load(row("load_registry", name))
        .result
        .unwrap_or_else(|error| panic!("the registry {name} loads: {error}"))
}

fn day(row: &Value) -> Day {
    Day::parse(str_of(at(row, "today"))).expect("the row's day is a calendar day")
}

/// `quarantined` loads the rows of a row of `policy_gaps` under the committed registry's baseline.
fn quarantined(row: &Value, scratch: &Scratch) -> Registry {
    let path = scratch.0.join("registry.json");
    let committed = text_of(at(at(&RECORDED, "fixtures"), "committed registry"));
    let committed = json::parse(committed.to_str().expect("scalar values")).expect("JSON");
    let baseline = at(&committed, "baseline");
    let members = [
        Value::Array(vec![
            Value::String(Text::from("baseline")),
            baseline.clone(),
        ]),
        Value::Array(vec![Value::String(Text::from("rows")), Value::Null]),
    ];
    write_new(&path, &document(array(at(row, "rows")).to_vec(), &members));
    load_registry(&path, str_of(baseline)).expect("the rows load")
}

fn policy_agrees(row: &Value) {
    let scratch = Scratch::new("selector-registry");
    let registry = quarantined(row, &scratch);
    agrees(
        row,
        &gaps_form(&policy_gaps(registry.rows(), day(row))),
        script(row),
    );
}

fn listing(name: &str) -> Vec<(String, Vec<String>)> {
    let listings = array(at(at(&RECORDED, "fixtures"), "listings"));
    let listing = listings
        .iter()
        .find(|listing| str_of(at(listing, "name")) == name)
        .unwrap_or_else(|| panic!("the listing {name}"));
    array(at(listing, "targets"))
        .iter()
        .map(|pair| {
            let pair = array(pair);
            let names = array(&pair[1]).iter().map(|name| str_of(name).to_owned());
            (str_of(&pair[0]).to_owned(), names.collect())
        })
        .collect()
}

fn judge_agrees(row: &Value) {
    let registry = registry_of(str_of(at(row, "registry")));
    let cfgs: Vec<&str> = array(at(row, "cfgs")).iter().map(str_of).collect();
    let module = match at(row, "module") {
        Value::Null => None,
        module => Some(str_of(module)),
    };
    let ignored = listing(str_of(at(row, "ignored")));
    let found = judge_registry(&registry, &cfgs, module, &ignored, day(row));
    agrees(row, &gaps_form(&found), script(row));
}

/// `load_rule` names the rule of `load_registry` that decides a row's script result.
fn load_rule(row: &Value) -> &'static str {
    if let Some(class) = raised(row) {
        return if class == "RecursionError" {
            "nesting"
        } else {
            "rows"
        };
    }
    let Some(reason) = reason(row) else {
        return "loaded";
    };
    let starts = |words: &str| reason.starts_with(&Text::from(words));
    let ends = |words: &str| reason.ends_with(&Text::from(words));
    if str_of(at(row, "path")) != "registry.json" || starts("unreadable input ") {
        "read"
    } else if starts("unreadable registry ") {
        "unreadable"
    } else if starts("malformed registry ") {
        "malformed"
    } else if starts("the registry records baseline ") {
        "baseline"
    } else if ends(" needs cfg, target, id and cause text") {
        "fields"
    } else if starts("registry row ") && reason.contains(&Text::from(" has class ")) {
        "class"
    } else if ends(" is flaky-quarantine but its cause states no flakiness") {
        "flakiness"
    } else if starts("registry lists ") {
        "twice"
    } else {
        panic!("the reason {reason:?} stands under no rule")
    }
}

/// `policy_rule` names a row of `policy_gaps` by the sentence of its gaps: the one kind they share, `none`,
/// `order` for gaps of several kinds, or `fault`.
fn policy_rule(row: &Value) -> &'static str {
    if raised(row).is_some() {
        return "fault";
    }
    let kinds: Vec<&str> = array(at(script(row), "gaps"))
        .iter()
        .map(|gap| {
            let gap = text_of(gap);
            [
                (" lacks text for ", "lacks"),
                (" needs ISO date and expiry fields", "form"),
                (", before its date ", "before"),
                (" is dated ", "dated"),
                (" expired on ", "expired"),
                (" days after ", "beyond"),
            ]
            .into_iter()
            .find(|(words, _)| gap.contains(&Text::from(*words)))
            .map(|(_, kind)| kind)
            .unwrap_or_else(|| panic!("the gap {gap:?} stands under no rule"))
        })
        .collect();
    match kinds.as_slice() {
        [] => "none",
        [first, rest @ ..] if rest.iter().all(|kind| kind == first) => first,
        _ => "order",
    }
}

fn judge_rule(row: &Value) -> &'static str {
    if raised(row).is_some() {
        "fault"
    } else if reason(row).is_some() {
        "missing"
    } else {
        "found"
    }
}

/// `holds` compares each row of `function` that `rule_of` puts under `rule` and returns their count.
fn holds(function: &str, rule_of: fn(&Value) -> &'static str, rule: &str) -> usize {
    let mut count = 0;
    for row in rows(function).iter().filter(|row| rule_of(row) == rule) {
        match function {
            "load_registry" => drop(load_agrees(row)),
            "policy_gaps" => policy_agrees(row),
            _ => judge_agrees(row),
        }
        count += 1;
    }
    count
}

#[test]
fn a_registry_holds_the_file_s_rows_in_order_each_under_its_key() {
    assert_eq!(holds("load_registry", load_rule, "loaded"), 29);
}

#[test]
fn a_text_that_is_no_json_or_lacks_rows_or_baseline_is_an_unreadable_registry() {
    assert_eq!(holds("load_registry", load_rule, "unreadable"), 12);
    for (name, words) in [
        ("no rows", "the document holds no rows"),
        ("neither rows nor baseline", "the document holds no rows"),
        ("no baseline", "the document holds no baseline"),
        ("a list as the document", "the document is no object"),
    ] {
        let loaded = load(row("load_registry", name));
        let reason = crate::text::text!("unreadable registry ", loaded.path, ": ", words);
        assert_eq!(
            *reason_of(&loaded_form(&loaded.result)),
            reason,
            "the row {name}"
        );
    }
}

#[test]
fn a_baseline_of_another_form_is_a_malformed_registry() {
    assert_eq!(holds("load_registry", load_rule, "malformed"), 11);
}

#[test]
fn a_baseline_other_than_the_inventory_s_is_an_inventory_mismatch() {
    assert_eq!(holds("load_registry", load_rule, "baseline"), 5);
}

#[test]
fn rows_that_are_a_number_a_boolean_or_null_are_a_fault() {
    assert_eq!(holds("load_registry", load_rule, "rows"), 4);
    let loaded = load(row("load_registry", "rows that are null"));
    let sentence = crate::text::text!("the registry ", loaded.path, " holds rows of type NoneType");
    assert!(matches!(loaded.result, Err(Error::Fault(found)) if found == sentence));
}

/// The script reads a registry nested as deep as the head's `script levels` and raises one level deeper;
/// the library reads one nested 1000 levels and faults at 1001.
#[test]
fn a_registry_nested_past_the_reader_s_depth_is_a_fault() {
    assert_eq!(holds("load_registry", load_rule, "nesting"), 4);
    let levels = index(at(at(&RECORDED, "recorded"), "script levels"));
    assert_eq!(levels, 989);
    let deepest = load_agrees(row(
        "load_registry",
        "a registry nested as deep as the script reads",
    ));
    assert!(deepest.result.is_ok());
    let past = load(row("load_registry", "a registry nested 1001 levels"));
    let sentence = crate::text::text!("the registry ", past.path, " nests past 1000 levels");
    assert!(matches!(past.result, Err(Error::Fault(found)) if found == sentence));
}

#[test]
fn a_row_without_cfg_target_id_or_cause_text_is_a_tool_failure() {
    assert_eq!(holds("load_registry", load_rule, "fields"), 23);
}

#[test]
fn a_class_outside_the_classes_is_an_inventory_mismatch() {
    assert_eq!(holds("load_registry", load_rule, "class"), 13);
    let each = registry_of("each class");
    let classes: Vec<&str> = each.rows().iter().map(|row| row.class()).collect();
    assert_eq!(classes, super::CLASSES);
}

#[test]
fn a_flaky_quarantine_row_s_cause_states_flakiness() {
    assert_eq!(holds("load_registry", load_rule, "flakiness"), 7);
}

#[test]
fn a_key_listed_twice_is_an_inventory_mismatch() {
    assert_eq!(holds("load_registry", load_rule, "twice"), 4);
    let three = registry_of("one id under two targets and two cfgs");
    assert_eq!(three.rows().len(), 3);
}

/// The refusal of `read` reaches the caller unchanged; the script gives its own words for the absent
/// path, the directory and the bytes that are no UTF-8, and refuses the NUL byte as an unreadable registry.
#[test]
fn the_refusal_of_read_passes_unchanged() {
    assert_eq!(holds("load_registry", load_rule, "read"), 4);
    for name in [
        "an absent path",
        "a directory",
        "a path with a NUL byte",
        "bytes that are no UTF-8",
    ] {
        let loaded = load(row("load_registry", name));
        let Err(error) = loaded.result else {
            panic!("the row {name} is refused");
        };
        assert_eq!(
            error,
            crate::selector::read(&loaded.path).expect_err("read refuses"),
            "{name}"
        );
    }
}

#[test]
fn a_quarantine_row_lacking_text_for_a_field_is_a_gap() {
    assert_eq!(holds("policy_gaps", policy_rule, "lacks"), 8);
}

#[test]
fn a_date_or_expiry_that_is_no_calendar_day_is_a_gap() {
    assert_eq!(holds("policy_gaps", policy_rule, "form"), 19);
}

#[test]
fn a_date_after_today_is_a_gap() {
    assert_eq!(holds("policy_gaps", policy_rule, "dated"), 2);
}

#[test]
fn an_expiry_before_the_date_is_a_gap() {
    assert_eq!(holds("policy_gaps", policy_rule, "before"), 1);
}

#[test]
fn an_expiry_before_today_is_a_gap() {
    assert_eq!(holds("policy_gaps", policy_rule, "expired"), 1);
}

#[test]
fn an_expiry_more_than_90_days_after_the_date_is_a_gap() {
    assert_eq!(holds("policy_gaps", policy_rule, "beyond"), 3);
}

#[test]
fn a_complete_row_has_no_gap() {
    assert_eq!(holds("policy_gaps", policy_rule, "none"), 12);
}

#[test]
fn gaps_stand_in_the_rows_order() {
    assert_eq!(holds("policy_gaps", policy_rule, "order"), 1);
}

#[test]
fn a_date_whose_limit_passes_the_last_day_is_a_fault() {
    assert_eq!(holds("policy_gaps", policy_rule, "fault"), 2);
    let sentence = "q is dated 9999-10-03, whose limit of 90 days passes 9999-12-31";
    let row = row("policy_gaps", "a date whose ninetieth day lies past 9999");
    let scratch = Scratch::new("selector-registry");
    let registry = quarantined(row, &scratch);
    assert_eq!(
        policy_gaps(registry.rows(), day(row)),
        Err(Error::Fault(Text::from(sentence)))
    );
}

#[test]
fn an_ignored_test_without_a_row_is_an_inventory_mismatch() {
    assert_eq!(holds("judge_registry", judge_rule, "missing"), 16);
}

#[test]
fn the_first_cfg_whose_key_the_registry_holds_gives_a_test_s_row() {
    assert_eq!(holds("judge_registry", judge_rule, "found"), 27);
}

#[test]
fn a_judgment_with_no_cfgs_or_a_row_past_the_last_day_is_a_fault() {
    assert_eq!(holds("judge_registry", judge_rule, "fault"), 2);
    let registry = registry_of("the rows of the composed judgments");
    let ignored = [("kestrike".to_owned(), vec!["a".to_owned()])];
    let today = Day::parse("2026-10-09").expect("a calendar day");
    assert_eq!(
        judge_registry(&registry, &[], None, &ignored, today),
        Err(Error::Fault(Text::from(
            "no cfg is given to find the row of kestrike: a"
        )))
    );
    assert_eq!(
        judge_registry(&registry, &[], None, &[], today),
        Ok(Vec::new())
    );
}

#[test]
fn each_stated_row_names_one_of_the_stated_differences() {
    let mut count = 0;
    for function in ["load_registry", "policy_gaps", "judge_registry"] {
        for row in rows(function) {
            if let Some(stated) = stated(row) {
                assert!(
                    [WORDS, READ, FAULT, UNASSIGNED, BAND, NUL].contains(&stated),
                    "{stated}"
                );
                count += 1;
            }
        }
    }
    assert_eq!(count, 31);
}

#[test]
fn a_day_counts_from_the_first_day_of_year_one_and_writes_its_text() {
    for (text, ordinal) in [
        ("0001-01-01", 1),
        ("1970-01-01", 719_163),
        ("2024-02-29", 738_945),
        ("9999-12-31", 3_652_059),
    ] {
        let day = Day::parse(text).expect("a calendar day");
        assert_eq!((day.ordinal(), day.to_string().as_str()), (ordinal, text));
    }
    assert_eq!(Day::parse("9999-12-31"), Some(Day::LAST));
    for text in [
        "0000-01-01",
        "2025-02-29",
        "2100-02-29",
        "2026-04-31",
        "2026-1-01",
        "2026-10-01 ",
    ] {
        assert_eq!(Day::parse(text), None, "{text}");
    }
}

/// When `scripts/select-tests.py` exists, the case compares its Git blob id with the `blob` that the
/// head's `loaded` names for that path, so every row stands for the script that the tree holds.
#[test]
fn the_tree_s_script_is_the_blob_the_rows_were_recorded_from() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/select-tests.py");
    let script = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return,
        Err(error) => panic!("{}: {error}", path.display()),
    };
    let named = array(at(at(&RECORDED, "recorded"), "loaded"))
        .iter()
        .find(|file| str_of(at(file, "path")) == "scripts/select-tests.py")
        .expect("the head names the script's blob");
    assert_eq!(str_of(at(named, "blob")), blob_id::<Sha1>(&script));
}
