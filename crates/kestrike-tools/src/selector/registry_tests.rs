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
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use sha1::Sha1;

use super::{
    Key, MAX_QUARANTINE_DAYS, QUARANTINE_FIELDS, Registry, judge_registry, load_registry,
    policy_gaps,
};
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;
use crate::selector::{Day, Error, READ_BYTES, TOOL_FAILURE};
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
const BOUND: &str = "the library refuses as a fault a registry nested past its bound of 256 levels, where the script reads it to the interpreter s recursion limit";
const BROKEN: &str = "the library refuses as an unreadable registry a broken text nested at most 1000 levels, where the script raises past the interpreter s recursion limit";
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

/// `committed_document` is the committed registry of `fixtures`, whose bytes the case holds to the blob that
/// the head's `loaded` names for `scripts/test-registry.json`.
fn committed_document() -> &'static Value {
    static DOCUMENT: LazyLock<Value> = LazyLock::new(|| {
        let text = text_of(at(at(&RECORDED, "fixtures"), "committed registry"));
        let named = array(at(at(&RECORDED, "recorded"), "loaded"))
            .iter()
            .find(|file| str_of(at(file, "path")) == "scripts/test-registry.json")
            .expect("the head names the registry's blob");
        assert_eq!(str_of(at(named, "blob")), blob_id::<Sha1>(text.as_bytes()));
        json::parse(text.to_str().expect("scalar values")).expect("the committed registry is JSON")
    });
    &DOCUMENT
}

fn committed() -> &'static [Value] {
    array(at(committed_document(), "rows"))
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

/// `load` makes the path that a row of `load_registry` names and loads it: `registry.json` with the
/// registry's bytes, a directory or an absent name in the scratch directory, or the path `a\0b`; another
/// name panics.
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
        "a\0b" => PathBuf::from(name),
        other => panic!(
            "a row reads a path of its scratch directory or the NUL-byte path, not {other:?}"
        ),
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
/// from it as the row's stated difference says; `path` is the path a row of `load_registry` read.
fn agrees(row: &Value, found: &Value, expected: &Value, path: Option<&Path>) {
    let name = str_of(at(row, "name"));
    match stated(row) {
        None => assert_eq!(found, expected, "the row {name}"),
        Some(stated @ (WORDS | READ | NUL)) => {
            let (ours, theirs) = match stated {
                WORDS => ("unreadable registry ", "unreadable registry "),
                READ => ("unreadable input ", "unreadable input "),
                _ => ("unreadable input ", "unreadable registry "),
            };
            let path = path.unwrap_or_else(|| panic!("the row {name} reads a path"));
            assert_eq!(code_of(found), TOOL_FAILURE, "the row {name}");
            assert_eq!(code_of(expected), TOOL_FAILURE, "the row {name}");
            words_follow(reason_of(found), ours, path, name);
            words_follow(reason_of(expected), theirs, path, name);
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
        Some(BROKEN) => {
            let path = path.unwrap_or_else(|| panic!("the row {name} reads a path"));
            assert_eq!(code_of(found), TOOL_FAILURE, "the row {name}");
            words_follow(reason_of(found), "unreadable registry ", path, name);
            assert_eq!(raised(row), Some("RecursionError"), "the row {name}");
        }
        Some(BOUND) => {
            assert!(
                member(found, "fault").is_some(),
                "the row {name}: {found:?}"
            );
            assert_eq!(raised(row), None, "the row {name}");
        }
        Some(other) => panic!("the row {name} states a difference no case reads: {other}"),
    }
}

fn words_follow(reason: &Text, lead: &str, path: &Path, name: &str) {
    let prefix = crate::text::text!(lead, path, ": ");
    assert!(
        reason.starts_with(&prefix) && reason.len() > prefix.len(),
        "the row {name}: {reason:?} after {prefix:?}"
    );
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
        let key = Key {
            cfg: field("cfg"),
            target: field("target"),
            id: field("id"),
        };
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
        Some(&loaded.path),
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
    let baseline = at(committed_document(), "baseline");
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
        None,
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
        module => Some(text_of(module)),
    };
    let ignored = listing(str_of(at(row, "ignored")));
    let found = judge_registry(&registry, &cfgs, module, &ignored, day(row));
    agrees(row, &gaps_form(&found), script(row), None);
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
    assert_eq!(holds("load_registry", load_rule, "loaded"), 39);
}

#[test]
fn a_text_that_is_no_json_or_lacks_rows_or_baseline_is_an_unreadable_registry() {
    assert_eq!(holds("load_registry", load_rule, "unreadable"), 15);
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
    assert_eq!(holds("load_registry", load_rule, "malformed"), 13);
}

#[test]
fn a_baseline_other_than_the_inventory_s_is_an_inventory_mismatch() {
    assert_eq!(holds("load_registry", load_rule, "baseline"), 6);
}

#[test]
fn rows_that_are_a_number_a_boolean_or_null_are_a_fault() {
    assert_eq!(holds("load_registry", load_rule, "rows"), 4);
    let loaded = load(row("load_registry", "rows that are null"));
    let sentence = crate::text::text!("the registry ", loaded.path, " holds rows of type NoneType");
    assert!(matches!(loaded.result, Err(Error::Fault(found)) if found == sentence));
}

/// The recorder's call of the script, seven frames below its program, reads a registry nested as deep as
/// the head's `script levels` and raises one level deeper; the library reads one nested 256 levels and
/// faults at 257 and past `json::MAX_DEPTH` with one sentence.
#[test]
fn a_registry_nested_past_the_reader_s_depth_is_a_fault() {
    assert_eq!(holds("load_registry", load_rule, "nesting"), 6);
    let levels = index(at(at(&RECORDED, "recorded"), "script levels"));
    assert_eq!(levels, 989);
    assert_eq!(super::MAX_REGISTRY_DEPTH, 256);
    for name in [
        "a registry nested 256 levels",
        "a replaced rows member nested 256 levels",
    ] {
        assert!(
            load_agrees(row("load_registry", name)).result.is_ok(),
            "{name}"
        );
    }
    for name in [
        "a registry nested 257 levels",
        "a registry nested 1001 levels",
        "a replaced rows member nested 257 levels",
        "a replaced rows member nested 300 levels",
        "a replaced rows member nested one level past the script s",
        "a registry nested 257 levels at another baseline",
        "a list nested 257 levels as the document",
        "a row nesting objects 257 levels",
        "a member beside the rows nested 257 levels",
        "a string ending in an escaped backslash ahead of a member nested 257 levels",
    ] {
        let past = load(row("load_registry", name));
        let sentence = crate::text::text!("the registry ", past.path, " nests past 256 levels");
        assert!(
            matches!(past.result, Err(Error::Fault(found)) if found == sentence),
            "{name}"
        );
    }
}

#[test]
fn a_row_without_cfg_target_id_or_cause_text_is_a_tool_failure() {
    assert_eq!(holds("load_registry", load_rule, "fields"), 29);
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
    assert_eq!(holds("load_registry", load_rule, "flakiness"), 8);
}

#[test]
fn a_key_listed_twice_is_an_inventory_mismatch() {
    assert_eq!(holds("load_registry", load_rule, "twice"), 4);
}

/// The thread's per-request limit is the larger of `4 * text.len()` and twice the file's reported block
/// size capped at `READ_BYTES`, so the file buffer and the block buffer of `read` fit within it. The case
/// writes the registry again with more rows until the parser's array of `rows` `Value`s needs one request
/// past that limit; `Error::Fault` therefore identifies the parser's allocation failure. The case fails
/// with the file system's block size where that registry would hold more than `READ_BYTES` bytes. The
/// control calls `load_registry` with no limit. For a reported block size from 2147483648 to 4294967295,
/// `read` returns its block-size fault before the parse, and the case asserts that `load_registry` returns
/// that fault.
#[test]
fn a_parse_that_the_allocator_refuses_is_a_fault() {
    let scratch = Scratch::new("selector-registry");
    let baseline = str_of(at(committed_document(), "baseline"));
    let head = format!("{{\"baseline\": \"{baseline}\", \"rows\": [");
    let mut rows = 100_000;
    let (path, limit) = loop {
        let path = scratch.0.join(format!("registry-{rows}.json"));
        let zeros = vec!["0"; rows].join(",");
        let text = format!("{head}{zeros}]}}");
        write_new(&path, text.as_bytes());
        let reported = fs::metadata(&path)
            .expect("the registry's status")
            .blksize();
        if (1 << 31..1 << 32).contains(&reported) {
            let fault = load_registry(&path, baseline).expect_err("read refuses the block size");
            let words = format!(": a block size of {reported} bytes is no length of a buffer");
            assert!(
                matches!(&fault, Error::Fault(sentence) if sentence.ends_with(&Text::from(words))),
                "{fault:?}"
            );
            let read = crate::selector::read(&path).expect_err("read refuses the block size");
            assert_eq!(fault, read);
            return;
        }
        let block = usize::try_from(reported.min(READ_BYTES)).expect("a block within usize");
        let limit = (4 * text.len()).max(2 * block);
        if rows * size_of::<Value>() > limit {
            break (path, limit);
        }
        rows = 2 * limit / size_of::<Value>() + 1;
        let bytes = head.len() + 2 * rows + 1;
        assert!(
            u64::try_from(bytes).is_ok_and(|bytes| bytes <= READ_BYTES),
            "on a file system whose block size is {reported} bytes, the registry of {rows} rows that \
             passes the limit of {limit} bytes holds {bytes} bytes, more than read takes"
        );
    };
    let refused = crate::heap::limited(limit, || load_registry(&path, baseline));
    let Err(Error::Fault(sentence)) = refused else {
        panic!("the parse is refused: {refused:?}");
    };
    let words = crate::text::text!("the registry ", path, " is refused by the allocator: ");
    assert!(sentence.starts_with(&words), "{sentence:?}");
    assert!(matches!(
        load_registry(&path, baseline),
        Err(Error::Refused(_))
    ));
}

#[test]
fn the_scan_of_the_nesting_asks_no_memory() {
    let wide = format!("[{}]", vec!["[]"; 100_000].join(","));
    let deep = format!("{}{}", "[".repeat(5_000), "]".repeat(5_000));
    let strings = r#"["[[\"", {"a": ["]"]}]"#.to_owned();
    let escaped = format!("[\"a\\\\\", {}{}]", "[".repeat(256), "]".repeat(256));
    for (text, levels) in [(&wide, 2), (&deep, 5_000), (&strings, 3), (&escaped, 257)] {
        let (found, asked) = crate::heap::asked(|| super::depth(text));
        assert_eq!(
            (found, asked),
            (levels, 0),
            "{}",
            &text[..text.len().min(40)]
        );
    }
}

/// The script's parse gives `NaN` and `1e400` as the floats NaN and infinity, and a row keeps both.
#[test]
fn a_row_keeps_its_floats_that_are_no_finite_number() {
    let scratch = Scratch::new("selector-registry");
    let path = scratch.0.join("registry.json");
    let baseline = str_of(at(committed_document(), "baseline"));
    let row = r#"{"cfg": "ordinary", "target": "kestrike", "id": "a", "class": "brittle-bound", "cause": NaN, "x": 1e400}"#;
    let text = format!("{{\"baseline\": \"{baseline}\", \"rows\": [{row}]}}");
    write_new(&path, text.as_bytes());
    let registry = load_registry(&path, baseline).expect("the row loads");
    let object = registry.rows()[0].object();
    assert!(matches!(object.get("cause"), Some(Value::Float(cause)) if cause.is_nan()));
    assert_eq!(object.get("x"), Some(&Value::Float(f64::INFINITY)));
}

#[test]
fn a_key_orders_by_cfg_then_target_then_id() {
    let key = |cfg: &str, target: &str, id: &str| Key {
        cfg: Text::from(cfg),
        target: Text::from(target),
        id: Text::from(id),
    };
    let mut keys = vec![
        key("b", "a", "a"),
        key("a", "b", "a"),
        key("a", "a", "b"),
        key("a", "a", "a"),
    ];
    keys.sort();
    let sorted = [
        ("a", "a", "a"),
        ("a", "a", "b"),
        ("a", "b", "a"),
        ("b", "a", "a"),
    ]
    .map(|(cfg, target, id)| key(cfg, target, id));
    assert_eq!(keys, sorted);
}

/// For `rows` that is a string or an object, the memory that `load_registry` requests beyond the cost of
/// reading and parsing the file stays within 4096 bytes for a string of 1,000,000 characters and for
/// objects of 100,000 members. The refusal's text quotes the first member whole, as the script's does, so
/// its size follows that member, here one or two characters.
#[test]
fn rows_that_are_a_string_or_an_object_are_judged_by_their_first_member() {
    let scratch = Scratch::new("selector-registry");
    let baseline = str_of(at(committed_document(), "baseline"));
    let keys: Vec<String> = (0..100_000).map(|at| format!("\"k{at}\": 0")).collect();
    let lists: Vec<String> = (0..100_000).map(|at| format!("\"k{at}\": []")).collect();
    for (name, rows, first) in [
        ("string", format!("\"{}\"", "x".repeat(1_000_000)), "'x'"),
        ("object", format!("{{{}}}", keys.join(", ")), "'k0'"),
        (
            "object of lists",
            format!("{{{}}}", lists.join(", ")),
            "'k0'",
        ),
    ] {
        let path = scratch.0.join(name);
        let text = format!("{{\"baseline\": \"{baseline}\", \"rows\": {rows}}}");
        write_new(&path, text.as_bytes());
        let (parsed, parse) = crate::heap::asked(|| {
            let read = crate::selector::read(&path).expect("the file reads");
            json::try_parse(read.to_str().expect("scalar values")).map(|parsed| parsed.is_ok())
        });
        assert_eq!(parsed, Ok(true));
        let (loaded, load) = crate::heap::asked(|| load_registry(&path, baseline));
        let reason = format!("registry row {first} needs cfg, target, id and cause text");
        assert_eq!(
            loaded.map_err(|error| error.to_string()),
            Err(reason),
            "{name}"
        );
        assert!(load <= parse + 4096, "{name}: {load} bytes against {parse}");
    }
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
    assert_eq!(holds("policy_gaps", policy_rule, "form"), 23);
}

#[test]
fn a_date_after_today_is_a_gap() {
    assert_eq!(holds("policy_gaps", policy_rule, "dated"), 2);
}

#[test]
fn an_expiry_before_the_date_is_a_gap() {
    assert_eq!(holds("policy_gaps", policy_rule, "before"), 2);
}

#[test]
fn an_expiry_before_today_is_a_gap() {
    assert_eq!(holds("policy_gaps", policy_rule, "expired"), 3);
}

#[test]
fn an_expiry_more_than_90_days_after_the_date_is_a_gap() {
    assert_eq!(holds("policy_gaps", policy_rule, "beyond"), 3);
}

#[test]
fn the_ci_guide_states_the_members_and_the_longest_expiry_that_a_quarantine_row_is_held_to() {
    let guide = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/agents/ci.md");
    let guide = crate::selector::check::read(&guide).unwrap_or_else(|error| panic!("{error:?}"));
    let guide = guide.split_whitespace().collect::<Vec<_>>().join(" ");
    let (last, others) = QUARANTINE_FIELDS.split_last().unwrap();
    let others: Vec<String> = others.iter().map(|field| format!("`{field}`")).collect();
    let days = MAX_QUARANTINE_DAYS;
    for sentence in [
        format!(
            "the five members {} and `{last}`, each a nonempty string",
            others.join(", ")
        ),
        format!("an expiry at most {days} days from the row's date"),
        format!("the expiry at most {days} days after the date"),
    ] {
        assert!(guide.contains(&sentence), "{sentence}");
    }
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
    assert_eq!(holds("judge_registry", judge_rule, "missing"), 19);
}

#[test]
fn the_first_cfg_whose_key_the_registry_holds_gives_a_test_s_row() {
    assert_eq!(holds("judge_registry", judge_rule, "found"), 31);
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
                    [WORDS, READ, FAULT, UNASSIGNED, BOUND, BROKEN, NUL].contains(&stated),
                    "{stated}"
                );
                count += 1;
            }
        }
    }
    assert_eq!(count, 46);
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
        "2026:10-01",
        "2026-10:01",
        "2026-+1-01",
        "2026-10-0a",
        "2026-W40-4",
    ] {
        assert_eq!(Day::parse(text), None, "{text}");
    }
}

/// Python's `date.toordinal` gives the first day of 2023 the ordinal 738,521. The loop skips the texts that
/// `Day::parse` refuses, so a missing month-end day shows at the next parsed day or in the final count.
#[test]
fn each_day_of_two_years_counts_one_past_the_day_before_it() {
    let mut ordinal = 738_520;
    for year in [2023, 2024] {
        for month in 1..=12 {
            for day in 1..=31 {
                let text = format!("{year:04}-{month:02}-{day:02}");
                let Some(parsed) = Day::parse(&text) else {
                    continue;
                };
                ordinal += 1;
                assert_eq!(parsed.ordinal(), ordinal, "{text}");
            }
        }
    }
    assert_eq!(ordinal, 738_521 + 365 + 366 - 1);
}

/// The head's `loaded` names the blob of `scripts/select-tests.py` that the rows were recorded from, as
/// 40 lowercase hexadecimal digits.
#[test]
fn the_tree_s_script_is_the_blob_the_rows_were_recorded_from() {
    let named = array(at(at(&RECORDED, "recorded"), "loaded"))
        .iter()
        .find(|file| str_of(at(file, "path")) == "scripts/select-tests.py")
        .expect("the head names the script's blob");
    let blob = str_of(at(named, "blob"));
    assert!(
        blob.len() == 40
            && blob
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
        "{blob}"
    );
}

const HEAD: &str = "{\"commit\": \"5def68e02ca9a9e678243c548fdb0bbeb6a442f4\", \
    \"interpreter\": \"CPython 3.9.25\", \"architecture\": \"aarch64\", \
    \"command\": [\"python3\", \"-I\", \"-B\", \"-c\", \"<program>\", \
    \"5def68e02ca9a9e678243c548fdb0bbeb6a442f4\"], \
    \"loaded\": [{\"path\": \"scripts/rust-lane.sh\", \
    \"blob\": \"6317962a640b27c4fd9409834ab7e61f0e76aa01\"}, \
    {\"path\": \"scripts/select-tests.py\", \
    \"blob\": \"84629a5c5fe63e1706d18a49f043febe83d628e3\"}, \
    {\"path\": \"scripts/test-inventory.json\", \
    \"blob\": \"1f2cbda455125d9f6ae4ee1ec1dea054e6effdb6\"}, \
    {\"path\": \"scripts/test-registry.json\", \
    \"blob\": \"ebb4c627ebae623cd59336bcc70fc7532ed17f5a\"}, \
    {\"path\": \"scripts/test-select-tests.py\", \
    \"blob\": \"5855a76fe747c42830b20a60b114a1c4a6b9f746\"}, \
    {\"path\": \"scripts/verify-receipts.py\", \
    \"blob\": \"8fff930e2d2b78ac0d9b951514e846dfb4b4e927\"}, \
    {\"path\": \"verification/obligations.json\", \
    \"blob\": \"ed65450863e9f17837dd5171281cbec33f544023\"}], \
    \"program\": \"516d74573d5bfb37e7ec1b5227cee67f32fa70bf27eaa06e9be6597f651375f2\", \
    \"script levels\": 989, \
    \"cases\": \"the recorder runs by name the self-test s cases that the rows name, \
    so it records at a commit whose self-test holds those cases, as the commit above does\", \
    \"escaped\": \"the document writes the last underscore of the measure tick s variable name as the JSON escape u005f, \
    which parses to the same value, \
    so the bytes of this tracked file hold that name nowhere and the self-test s scan of tracked files finds it in its seam, \
    its rig and its probe s rows alone\"}";

#[test]
fn the_head_pins_the_commit_the_interpreter_the_machine_each_blob_and_the_program() {
    use sha2::{Digest, Sha256};
    let Value::Object(head) = at(&RECORDED, "recorded") else {
        panic!("the head is a map");
    };
    let program = Sha256::digest(str_of(at(at(&RECORDED, "recorded"), "program")).as_bytes());
    let mut pinned = head.clone();
    pinned.insert(
        "program",
        Value::String(Text::from(crate::python::hex(&program))),
    );
    assert_eq!(json::line(&Value::Object(pinned)), HEAD);
}
