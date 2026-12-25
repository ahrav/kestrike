//! These tests check `check_inventory`, `declare`, `load_inventory` and `cited_tests` against the rows of
//! `inventory_recorded.json`, whose head names the commit, the interpreter, the machine, the recorder's
//! command with its program and each file the recorder loaded with its blob. A row holds its inputs, the
//! self-test case it comes from or `composed`, and the script's result: the problem or null, the
//! declared inventory, a refusal's code and reason, the cited tests, or the class of the exception
//! raised. An input is a fixture with edits or a value, and for a load also a text, bytes in
//! hexadecimal, an absent name, a directory or the path `a\0b`. A declared inventory is the row's
//! inventory with edits, with the digest and the length of its JSON line. The script read the three
//! files as `inventory.json`, `registry.json` and `catalog.json` in a directory of its own, and each
//! case replaces those names in a reason by the paths it reads. The `stated` member names the
//! difference between the library's result and the script's, and `library` holds the library's result
//! where the difference fixes it. A catalog fixture holds of each record the members the script read,
//! and `completed` gives each one the other members of the catalog's shape rule.
//!
//! The recording predates the situation names of the `fleet-scenarios` row, so a case reads an
//! inventory fixture, with its edits, as [`named`] writes it, and a declaration is the script's with
//! that row in the same form.

use std::fs::DirBuilder;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use sha1::Sha1;

use super::{check_inventory, cited_tests, declare, load_inventory};
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::python;
use crate::red_green::tree::blob_id;
use crate::selector::fleet_scenarios::tests::head_form;
use crate::selector::{Error, Registry, TOOL_FAILURE, load_registry};
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("inventory_recorded.json"))
        .expect("the recorded document is JSON")
});

const WORDS: &str = "the words behind unreadable inventory <path>: and unreadable catalog <path>: are the library s own";
const REGISTRY_WORDS: &str = "the words behind unreadable registry <path>: are the library s own";
const READ: &str =
    "load_inventory passes on the refusal of read, whose words are those of the library";
const NUL: &str = "load_inventory passes on the refusal of read for a path with a NUL byte, where the script refuses it as an unreadable inventory with the interpreter s words";
const FAULT: &str = "the library returns a fault in its own words where the script raises";
const UNASSIGNED: &str = "the library writes a code point that Unicode 13.0 leaves unassigned as it is, where the script escapes it";
const BOUND: &str = "the library refuses as a fault a text nested past its bound of 256 levels, where the script reads it to the interpreter s recursion limit";
const GRAMMAR: &str = "the library takes as no regular expression a text outside the grammar of its matcher, which the script compiles";
const SURROGATE: &str = "the library takes as no regular expression a text that holds a lone surrogate, which the script compiles";
const COUNT: &str = "the library reports the row s problem for a count that the script s compile raises on outside the errors it takes as no expression";
const SHAPE: &str = "the library returns a fault for a member of another type than the schema gives it, where the script goes on";
const RECORD: &str = "the library refuses the catalog at a record that breaks the catalog s shape rule, where the script reads the tests the record holds";
const KEYED: &str = "the library refuses the catalog at the first key of a records map and at the first code point of a records string, where the script reads no record from either";
const NONMAP: &str =
    "cited_tests returns no test for a record that is no map, where the script raises";
const NAMES: &str = "the library asks the situation names of each scenario, where the script asks one count of situations";

const FILES: [&str; 3] = ["inventory", "registry", "catalog"];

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

fn index(value: &Value) -> usize {
    let Value::Integer(integer) = value else {
        panic!("an integer, not {value:?}");
    };
    integer.to_string().parse().expect("a small integer")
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

fn fixture(name: &str) -> &'static Value {
    at(at(&RECORDED, "fixtures"), name)
}

fn loaded_blob(path: &str) -> &'static str {
    let named = array(at(at(&RECORDED, "recorded"), "loaded"))
        .iter()
        .find(|file| str_of(at(file, "path")) == path)
        .unwrap_or_else(|| panic!("the head names the blob of {path}"));
    str_of(at(named, "blob"))
}

/// `committed_inventory` checks the fixture's Git blob ID against the ID the head's `loaded` names for
/// `scripts/test-inventory.json`.
fn committed_inventory() -> &'static Text {
    static TEXT: LazyLock<&Text> = LazyLock::new(|| {
        let text = text_of(fixture("committed inventory"));
        let blob = loaded_blob("scripts/test-inventory.json");
        assert_eq!(blob, blob_id::<Sha1>(text.as_bytes()));
        text
    });
    &TEXT
}

/// `committed_registry` is the committed registry's text, the fixture `committed registry` of
/// `registry_recorded.json`. The function checks the fixture text's Git blob ID against the IDs that
/// `RECORDED`'s `loaded` entry and its fixture of the same name give for `scripts/test-registry.json`.
fn committed_registry() -> &'static Text {
    static DOCUMENT: LazyLock<Value> = LazyLock::new(|| {
        json::parse_unique(include_str!("registry_recorded.json"))
            .expect("the registry's recorded document is JSON")
    });
    static TEXT: LazyLock<&Text> = LazyLock::new(|| {
        let named = fixture("committed registry");
        assert_eq!(str_of(at(named, "document")), "registry_recorded.json");
        let text = text_of(at(at(&DOCUMENT, "fixtures"), str_of(at(named, "fixture"))));
        let blob = blob_id::<Sha1>(text.as_bytes());
        assert_eq!(str_of(at(named, "blob")), blob);
        assert_eq!(loaded_blob("scripts/test-registry.json"), blob);
        text
    });
    &TEXT
}

fn parsed(text: &Text) -> Value {
    json::parse(text.to_str().expect("scalar values")).expect("a fixture is JSON")
}

/// `named` is `inventory` with each `fleet-scenarios` row of its qualified lanes as the head's rules read
/// it: the recording predates the situation names, and [`head_form`] writes them. An inventory, a
/// qualified entry, a lane or a rows member of another type stays as it is.
fn named(inventory: Value) -> Value {
    let mut top = match inventory {
        Value::Object(top) => top,
        other => return other,
    };
    let Some(Value::Object(lanes)) = top.get("qualified") else {
        return Value::Object(top);
    };
    let scenarios = Value::String(Text::from("fleet-scenarios"));
    let mut named = Object::new();
    for (name, lane) in lanes.iter() {
        let lane = match lane {
            Value::Object(lane) => match lane.get("rows") {
                Some(Value::Array(rows)) => {
                    let rows = rows.iter().map(|row| match row {
                        Value::Object(held) if held.get("id") == Some(&scenarios) => {
                            head_form(row, &[]).0
                        }
                        _ => row.clone(),
                    });
                    let mut lane = lane.clone();
                    lane.insert("rows", Value::Array(rows.collect()));
                    Value::Object(lane)
                }
                _ => Value::Object(lane.clone()),
            },
            other => other.clone(),
        };
        named.insert(name.clone(), lane);
    }
    top.insert("qualified", Value::Object(named));
    Value::Object(top)
}

/// `base` resolves `"committed"` for `inventory`, `registry`, and `catalog`. For `"small"`, it looks
/// up `small {kind}`. Other names panic.
fn base(kind: &str, name: &str) -> &'static Value {
    static INVENTORY: LazyLock<Value> = LazyLock::new(|| parsed(committed_inventory()));
    static REGISTRY: LazyLock<Value> = LazyLock::new(|| parsed(committed_registry()));
    match (kind, name) {
        ("inventory", "committed") => &INVENTORY,
        ("registry", "committed") => &REGISTRY,
        ("catalog", "committed") => fixture("committed catalog"),
        (_, "small") => fixture(&format!("small {kind}")),
        _ => panic!("no fixture {name} of {kind}"),
    }
}

fn without(object: &Object, key: &Text) -> Object {
    let mut kept = Object::new();
    for (name, value) in object.iter().filter(|(name, _)| name != key) {
        kept.insert(name.clone(), value.clone());
    }
    kept
}

/// `edit_in` runs `last` on the value that `path` leads to from `holder`. It copies each map's member
/// along `path` and reinserts the edited copy under the original `Text` key, preserving every code
/// point.
fn edit_in(holder: &mut Value, path: &[Value], last: &dyn Fn(&mut Value)) {
    let Some((key, rest)) = path.split_first() else {
        return last(holder);
    };
    match holder {
        Value::Object(object) => {
            let key = text_of(key);
            let found = object.get_text(key);
            let mut member = found
                .unwrap_or_else(|| panic!("the member {key:?}"))
                .clone();
            edit_in(&mut member, rest, last);
            object.insert(key.clone(), member);
        }
        Value::Array(items) => edit_in(&mut items[index(key)], rest, last),
        other => panic!("a path leads through maps and lists, not {other:?}"),
    }
}

/// `applied` is `base` with `edits` applied in order: `set` puts a value under a map's key, in the
/// key's place or last, or in an item's place; `remove` takes a key out of a map; and `splice` puts
/// items in the place of a range of a list.
fn applied(base: &Value, edits: &Value) -> Value {
    let mut out = base.clone();
    for edit in array(edits) {
        let edit = array(edit);
        let (kind, path) = (str_of(&edit[0]), array(&edit[1]));
        let (key, front) = path.split_last().expect("an edit names a path");
        edit_in(&mut out, front, &|holder| match (kind, holder) {
            ("set", Value::Object(object)) => object.insert(text_of(key).clone(), edit[2].clone()),
            ("set", Value::Array(items)) => items[index(key)] = edit[2].clone(),
            ("remove", Value::Object(object)) => {
                assert!(object.get_text(text_of(key)).is_some(), "{edit:?}");
                *object = without(object, text_of(key));
            }
            ("splice", holder) => edit_in(holder, std::slice::from_ref(key), &|list| {
                let Value::Array(items) = list else {
                    panic!("a splice edits a list, not {list:?}");
                };
                let range = index(&edit[2])..index(&edit[3]);
                items.splice(range, array(&edit[4]).iter().cloned());
            }),
            (_, holder) => panic!("the edit {edit:?} of {holder:?}"),
        });
    }
    out
}

/// The script read of a catalog record its `id`, its `job`, its `tests` and the `test` of each of
/// its `controls`, and a fixture holds those members alone. `completed` gives each map record of
/// `catalog` the members the catalog's shape rule also requires: a `property`, a `transition`, an
/// `invariant` and a `reference`, an empty `controls` list where the record holds no `controls`,
/// which the script read as no control, and a `violation` in each map control that lacks one.
fn completed(mut catalog: Value) -> Value {
    let Value::Object(top) = &mut catalog else {
        return catalog;
    };
    let Some(Value::Array(records)) = top.get_mut("records") else {
        return catalog;
    };
    for record in records {
        let Value::Object(record) = record else {
            continue;
        };
        for unread in ["property", "transition", "invariant", "reference"] {
            if record.get(unread).is_none() {
                record.insert(unread, Value::String(Text::from(unread)));
            }
        }
        match record.get_mut("controls") {
            None => record.insert("controls", Value::Array(Vec::new())),
            Some(Value::Array(controls)) => {
                for control in controls {
                    if let Value::Object(control) = control
                        && control.get("violation").is_none()
                    {
                        control.insert("violation", Value::String(Text::from("violation")));
                    }
                }
            }
            Some(_) => {}
        }
    }
    catalog
}

/// `recorded_input` is a row's input of `kind` in the recording's form: its value, or its fixture
/// with its edits.
fn recorded_input(kind: &str, given: &Value) -> Value {
    match member(given, "value") {
        Some(value) => value.clone(),
        None => {
            let edited = applied(base(kind, str_of(at(given, "base"))), at(given, "edits"));
            if kind == "catalog" {
                completed(edited)
            } else {
                edited
            }
        }
    }
}

/// `input` is a row's input of `kind` as a case reads it: an inventory with its `fleet-scenarios`
/// rows as the head's rules read them ([`named`]), and every other input as recorded.
fn input(kind: &str, given: &Value) -> Value {
    let recorded = recorded_input(kind, given);
    if kind == "inventory" {
        named(recorded)
    } else {
        recorded
    }
}

/// `small` is the small fixture of `kind` as a case reads it.
fn small(kind: &str) -> Value {
    input(
        kind,
        &parsed(&Text::from(r#"{"base": "small", "edits": []}"#)),
    )
}

/// `small_catalog` is the small catalog with `edits` applied to its completed records.
fn small_catalog(edits: &str) -> Value {
    applied(&small("catalog"), &parsed(&Text::from(edits)))
}

fn write_new(path: &Path, bytes: &[u8]) {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hexadecimal digits"))
        .collect()
}

fn content(kind: &str, given: &Value) -> Vec<u8> {
    if let Some(text) = member(given, "text") {
        return text_of(text).as_bytes().to_vec();
    }
    if let Some(hex) = member(given, "hex") {
        return bytes(str_of(hex));
    }
    let whole = member(given, "edits").is_some_and(|edits| array(edits).is_empty());
    match (kind, member(given, "base").map(str_of)) {
        ("registry", Some("committed")) if whole => committed_registry().as_bytes().to_vec(),
        _ => json::line(&input(kind, given)).into_bytes(),
    }
}

fn place(kind: &str, given: &Value, scratch: &Scratch) -> PathBuf {
    let path = scratch.0.join(format!("{kind}.json"));
    if member(given, "nul").is_some() {
        return PathBuf::from("a\0b");
    }
    if member(given, "directory").is_some() {
        let made = DirBuilder::new().mode(0o700).create(&path);
        made.expect("the directory is made");
    } else if member(given, "absent").is_none() {
        write_new(&path, &content(kind, given));
    }
    path
}

fn registry_of(given: &Value, scratch: &Scratch) -> Registry {
    let path = place("registry", given, scratch);
    let document = input("registry", given);
    load_registry(&path, str_of(at(&document, "baseline")))
        .unwrap_or_else(|error| panic!("the registry of a declaration loads: {error}"))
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

fn one(key: &str, value: Value) -> Value {
    let mut out = Object::new();
    out.insert(key, value);
    Value::Object(out)
}

fn reason_of(form: &Value) -> &Text {
    text_of(at(at(form, "refused"), "reason"))
}

fn code_of(form: &Value) -> i32 {
    i32::try_from(index(at(at(form, "refused"), "code"))).expect("a small code")
}

fn raised(row: &Value) -> Option<&str> {
    member(script(row), "raised").map(str_of)
}

fn reason(row: &Value) -> Option<&Text> {
    member(script(row), "refused").map(|refused| text_of(at(refused, "reason")))
}

/// `worded` is `form` with `change` applied to its problem, its refusal's reason or its fault.
fn worded(form: &Value, change: &dyn Fn(&Text) -> Text) -> Value {
    let mut out = form.clone();
    let Value::Object(object) = &mut out else {
        panic!("a result is an object, not {form:?}");
    };
    for key in ["problem", "fault"] {
        if let Some(Value::String(words)) = object.get_mut(key) {
            *words = change(words);
        }
    }
    if let Some(Value::Object(refused)) = object.get_mut("refused")
        && let Some(Value::String(words)) = refused.get_mut("reason")
    {
        *words = change(words);
    }
    out
}

/// `relocated` replaces `{kind}.json` with the corresponding path from `paths` in the `problem`,
/// `fault`, and `refused.reason` strings.
fn relocated(form: &Value, paths: &[PathBuf]) -> Value {
    worded(form, &|words| {
        let mut words = words.clone();
        for (kind, path) in FILES.iter().zip(paths) {
            let name = Text::from(format!("{kind}.json"));
            words = words.replace(&name, &crate::text::text!(path));
        }
        words
    })
}

/// `declared_agrees` asserts that `found` is the script's declaration with its `fleet-scenarios` rows
/// as the head's rules read them ([`named`]), and that the JSON line of the script's declaration has
/// the recorded length and digest. The script's declaration is `recorded`, the inventory in the
/// recording's form, with the edits of `declared`, over the edits of the fixture `declared` names
/// where it names one.
fn declared_agrees(name: &str, declared: &Value, recorded: &Value, found: &Value) {
    let over = match member(declared, "over") {
        Some(over) => applied(recorded, fixture(str_of(over))),
        None => recorded.clone(),
    };
    let script = applied(&over, at(declared, "edits"));
    let recorded = json::line(&script);
    let (ours, theirs) = (json::line(found), json::line(&named(script)));
    let differs = ours.bytes().zip(theirs.bytes()).position(|(a, b)| a != b);
    let differs = differs.or((ours.len() != theirs.len()).then(|| ours.len().min(theirs.len())));
    if let Some(differs) = differs {
        let shown = |line: &str| {
            let around = differs.saturating_sub(80)..line.len().min(differs + 80);
            String::from_utf8_lossy(&line.as_bytes()[around]).into_owned()
        };
        let (ours, theirs) = (shown(&ours), shown(&theirs));
        panic!("the row {name} at byte {differs}: {ours:?} for {theirs:?}");
    }
    assert_eq!(
        recorded.len(),
        index(at(declared, "bytes")),
        "the row {name}"
    );
    let digest = python::hexdigest(recorded.as_bytes());
    assert_eq!(digest, str_of(at(declared, "sha256")), "the row {name}");
}

fn same(name: &str, found: &Value, expected: &Value, inventory: Option<&Value>) {
    match (member(found, "declared"), member(expected, "declared")) {
        (Some(found), Some(declared)) => {
            let inventory =
                inventory.unwrap_or_else(|| panic!("the row {name} holds an inventory"));
            declared_agrees(name, declared, inventory, found);
        }
        _ => assert_eq!(found, expected, "the row {name}"),
    }
}

/// `agrees` asserts that the library's `found` result of `row` is the script's, or differs from it as
/// the row's stated difference says. `inventory` is the inventory a declaration was made from, and
/// `paths` are the three paths a load read.
fn agrees(row: &Value, found: &Value, inventory: Option<&Value>, paths: &[PathBuf]) {
    let name = str_of(at(row, "name"));
    let expected = relocated(script(row), paths);
    match stated(row) {
        None => same(name, found, &expected, inventory),
        Some(UNASSIGNED) => {
            let (escaped, written) = (Text::from("\\u0378"), Text::from("\u{378}"));
            let unescaped = worded(&expected, &|words| words.replace(&escaped, &written));
            assert_ne!(unescaped, expected, "the row {name}");
            same(name, found, &unescaped, inventory);
        }
        Some(stated @ (WORDS | REGISTRY_WORDS | READ | NUL)) => {
            let leads: &[&str] = match stated {
                WORDS => &["unreadable inventory ", "unreadable catalog "],
                REGISTRY_WORDS => &["unreadable registry "],
                READ => &["unreadable input "],
                _ => &["unreadable inventory "],
            };
            let theirs = reason_of(&expected);
            let read = leads
                .iter()
                .flat_map(|lead| paths.iter().map(move |path| (*lead, path)))
                .find(|(lead, path)| theirs.starts_with(&crate::text::text!(lead, path, ": ")));
            let (lead, path) = read.unwrap_or_else(|| panic!("the row {name}: {theirs:?}"));
            let lead = if stated == NUL {
                "unreadable input "
            } else {
                lead
            };
            let (ours, lead) = (reason_of(found), crate::text::text!(lead, path, ": "));
            assert_eq!(code_of(found), TOOL_FAILURE, "the row {name}");
            assert_eq!(code_of(&expected), TOOL_FAILURE, "the row {name}");
            assert!(
                ours.starts_with(&lead) && ours.len() > lead.len(),
                "the row {name}: {ours:?}"
            );
        }
        Some(FAULT) => {
            assert!(
                member(found, "fault").is_some(),
                "the row {name}: {found:?}"
            );
            assert!(raised(row).is_some(), "the row {name}");
        }
        Some(
            stated
            @ (BOUND | GRAMMAR | SURROGATE | COUNT | SHAPE | NONMAP | RECORD | KEYED | NAMES),
        ) => {
            let library = member(row, "library").map(|library| relocated(library, paths));
            let library =
                library.unwrap_or_else(|| panic!("the row {name} holds the library's result"));
            assert_eq!(*found, library, "the row {name}");
            assert_ne!(library, expected, "the row {name}");
            let raises = matches!(stated, COUNT | NONMAP);
            assert_eq!(raised(row).is_some(), raises, "the row {name}");
        }
        Some(other) => panic!("the row {name} states a difference no case reads: {other}"),
    }
}

fn form<T>(result: Result<T, Error>, ok: impl FnOnce(T) -> Value) -> Value {
    match result {
        Ok(value) => ok(value),
        Err(error) => failure(&error),
    }
}

fn check_agrees(row: &Value) {
    let inventory = input("inventory", at(row, "inventory"));
    let found = form(check_inventory(&inventory), |problem| {
        one("problem", problem.map_or(Value::Null, Value::String))
    });
    agrees(row, &found, None, &[]);
}

fn declare_agrees(row: &Value) {
    let scratch = Scratch::new("selector-inventory");
    let recorded = recorded_input("inventory", at(row, "inventory"));
    let inventory = named(recorded.clone());
    let registry = registry_of(at(row, "registry"), &scratch);
    let catalog = input("catalog", at(row, "catalog"));
    let declared = declare(&inventory, &registry, &catalog);
    let found = form(declared, |declared| one("declared", declared));
    agrees(row, &found, Some(&recorded), &[]);
}

struct Loaded {
    _scratch: Scratch,
    paths: Vec<PathBuf>,
    result: Result<Value, Error>,
}

fn load(row: &Value) -> Loaded {
    let scratch = Scratch::new("selector-inventory");
    let paths: Vec<PathBuf> = FILES
        .iter()
        .map(|kind| place(kind, at(row, kind), &scratch))
        .collect();
    let result = load_inventory(&paths[0], &paths[1], &paths[2]);
    Loaded {
        _scratch: scratch,
        paths,
        result,
    }
}

fn load_agrees(row: &Value) -> Loaded {
    let loaded = load(row);
    let given = at(row, "inventory");
    let recorded = loaded.result.as_ref().ok().map(|_| {
        if member(given, "base").is_some() {
            return recorded_input("inventory", given);
        }
        let text = crate::selector::read(&loaded.paths[0]).expect("the inventory reads");
        parsed(&text)
    });
    let found = form(loaded.result.clone(), |declared| one("declared", declared));
    agrees(row, &found, recorded.as_ref(), &loaded.paths);
    loaded
}

fn cited_agrees(row: &Value) {
    let cited = cited_tests(at(row, "record"));
    let found = one(
        "cited",
        Value::Array(cited.into_iter().map(Value::String).collect()),
    );
    agrees(row, &found, None, &[]);
}

const CHECK_RULES: [(&str, &str); 36] = [
    ("it lacks the baseline", "members"),
    ("the baseline must be", "baseline"),
    ("cfgs must be maps", "maps"),
    ("loom module ", "loom"),
    ("the miri cfg needs", "miri"),
    ("the miri_sweep entry needs", "sweep"),
    (" entry needs a crate, a target and a nonempty", "scoped"),
    (" needs a targets list", "targets"),
    (" is declared by crates ", "owners"),
    (" needs a required map", "required"),
    (" needs nonempty unique required modules", "witnesses"),
    (" needs required tests or a catalog job", "anchors"),
    (" as the unit_tests that share", "unit tests"),
    (" both hold the catalog's ", "jobs"),
    (" declare ignores; ", "ignores"),
    (" entry names target ", "scoped target"),
    ("the qualified entry needs", "lanes"),
    (" needs a tier of pr or nightly", "tier"),
    (" needs an id", "id"),
    ("fuzz row ", "fuzz row"),
    (" needs a kind of ", "kind"),
    (" needs regular expressions", "expressions"),
    (" needs a bound", "bound"),
    (" needs a witness or members", "witness"),
    (" needs unique members", "members list"),
    (" needs a member expression", "member"),
    (" needs positive seeds", "seeds"),
    (" needs a judged table", "table"),
    (" in more than one row", "twice"),
    ("fuzz lane ", "fuzz lane"),
    (" needs a crate, one of its targets", "place"),
    (" of isa rows needs", "isa"),
    ("qualified row ids ", "ids"),
    ("the asan entry needs a nonempty", "asan targets"),
    ("outside the ordinary crates", "asan outside"),
    ("requires no witnesses", "asan unrequired"),
];

const DECLARE_RULES: [(&str, &str); 9] = [
    (", which the inventory does not declare", "undeclared"),
    (" ignores tests it does not declare", "loom"),
    (" selects tests the interpreter ignores: ", "interpreter"),
    (" requires controls it ignores in ", "controls"),
    (" repeats catalog ", "repeats"),
    (" declares unbuilt for ", "bare"),
    (
        "the asan registry rows repeat ordinary ignores of ",
        "sanitized",
    ),
    (
        " entry selects tests its target does not ignore: ",
        "scoped",
    ),
    (
        " selects tests on the wrong side of its target's ignores: ",
        "side",
    ),
];

const LOAD_RULES: [(&str, &str); 7] = [
    ("unreadable inventory ", "unreadable inventory"),
    ("malformed inventory ", "malformed"),
    ("unreadable registry ", "registry"),
    ("malformed registry ", "registry"),
    ("the registry records baseline ", "registry"),
    ("registry row t::slow has class ", "registry"),
    ("unreadable catalog ", "unreadable catalog"),
];

fn under(words: &Text, rules: &[(&str, &'static str)]) -> &'static str {
    let mut found = rules
        .iter()
        .filter(|(fragment, _)| words.contains(&Text::from(*fragment)));
    match (found.next(), found.next()) {
        (Some((_, rule)), None) => rule,
        _ => panic!("the words {words:?} stand under one rule"),
    }
}

fn check_rule(row: &Value) -> &'static str {
    match (raised(row), member(script(row), "problem")) {
        (Some("TypeError"), _) => "key",
        (Some(_), _) => "count",
        (None, Some(Value::Null)) => "passes",
        (None, Some(problem)) => under(text_of(problem), &CHECK_RULES),
        (None, None) => panic!("a check returns a problem or raises: {row:?}"),
    }
}

fn declare_rule(row: &Value) -> &'static str {
    match (raised(row), reason(row)) {
        (Some(_), _) => "fault",
        (None, Some(reason)) => under(reason, &DECLARE_RULES),
        (None, None) => "declared",
    }
}

fn load_rule(row: &Value) -> &'static str {
    let Some(reason) = reason(row) else {
        return if raised(row).is_some() {
            "fault"
        } else {
            "declared"
        };
    };
    let starts = |words: &str| reason.starts_with(&Text::from(words));
    if starts("unreadable input ") {
        return "read";
    }
    let rule = LOAD_RULES.iter().find(|(lead, _)| starts(lead));
    rule.map_or("declare", |(_, rule)| rule)
}

fn cited_rule(row: &Value) -> &'static str {
    if raised(row).is_some() {
        "no map"
    } else {
        "cited"
    }
}

fn holds(function: &str, rule_of: fn(&Value) -> &'static str, rule: &str) -> usize {
    let mut count = 0;
    for row in rows(function).iter().filter(|row| rule_of(row) == rule) {
        match function {
            "check_inventory" => check_agrees(row),
            "declare" => declare_agrees(row),
            "load_inventory" => drop(load_agrees(row)),
            _ => cited_agrees(row),
        }
        count += 1;
    }
    count
}

fn checks(rule: &str) -> usize {
    holds("check_inventory", check_rule, rule)
}

fn declares(rule: &str) -> usize {
    holds("declare", declare_rule, rule)
}

fn loads(rule: &str) -> usize {
    holds("load_inventory", load_rule, rule)
}

fn fault_of<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    match result {
        Err(Error::Fault(sentence)) => sentence.to_string(),
        other => panic!("a fault, not {other:?}"),
    }
}

#[test]
fn each_recorded_row_stands_under_one_rule() {
    let counted = |function: &str, rule_of: fn(&Value) -> &'static str| {
        rows(function).iter().map(rule_of).count()
    };
    assert_eq!(counted("check_inventory", check_rule), 409);
    assert_eq!(counted("declare", declare_rule), 98);
    assert_eq!(counted("load_inventory", load_rule), 52);
    assert_eq!(counted("cited_tests", cited_rule), 11);
}

#[test]
fn a_document_needs_its_four_members_a_revision_and_two_maps() {
    assert_eq!(checks("members"), 10);
    assert_eq!(checks("baseline"), 8);
    assert_eq!(checks("maps"), 3);
}

#[test]
fn a_loom_module_needs_a_target_and_a_list_of_unique_tests() {
    assert_eq!(checks("loom"), 11);
}

#[test]
fn the_interpreter_s_selections_need_their_tests_and_a_positive_seed_count() {
    assert_eq!(checks("miri"), 6);
    assert_eq!(checks("sweep"), 10);
}

#[test]
fn the_guest_entry_names_tests_of_a_target_of_its_crate() {
    assert_eq!(checks("scoped"), 8);
    assert_eq!(checks("scoped target"), 4);
}

#[test]
fn each_target_is_declared_by_one_crate() {
    assert_eq!(checks("targets"), 7);
    assert_eq!(checks("owners"), 2);
}

#[test]
fn required_witnesses_name_modules_and_tests_of_a_declared_target() {
    assert_eq!(checks("required"), 3);
    assert_eq!(checks("witnesses"), 26);
    assert_eq!(checks("anchors"), 3);
}

#[test]
fn unit_tests_are_two_or_more_of_the_crate_s_targets() {
    assert_eq!(checks("unit tests"), 9);
}

#[test]
fn one_target_holds_the_tests_of_a_catalog_job() {
    assert_eq!(checks("jobs"), 3);
}

#[test]
fn the_inventory_declares_no_ignore() {
    assert_eq!(checks("ignores"), 8);
}

#[test]
fn the_qualified_entry_is_a_map_of_lanes_each_with_a_tier_and_rows() {
    assert_eq!(checks("lanes"), 5);
    assert_eq!(checks("tier"), 8);
}

#[test]
fn a_row_needs_a_string_id() {
    assert_eq!(checks("id"), 15);
}

#[test]
fn a_fuzz_lane_holds_one_row_of_positive_counts_for_each_fuzz_target() {
    assert_eq!(checks("fuzz row"), 15);
    assert_eq!(checks("fuzz lane"), 3);
}

#[test]
fn a_test_row_needs_a_kind_unique_tests_and_expressions_the_matcher_takes() {
    assert_eq!(checks("kind"), 9);
    assert_eq!(checks("expressions"), 12);
    assert_eq!(checks("bound"), 3);
}

#[test]
fn a_test_row_needs_a_witness_or_unique_members_with_an_expression_of_one_group() {
    assert_eq!(checks("witness"), 3);
    assert_eq!(checks("members list"), 17);
    assert_eq!(checks("member"), 10);
    assert_eq!(checks("seeds"), 7);
}

#[test]
fn the_fleet_scenarios_row_s_tables_hold_exactly_the_scenarios_its_members_name() {
    assert_eq!(checks("table"), 73);
}

/// The checkout's inventory keeps the rule, and the same inventory with a count, a number, an empty
/// name or a name outside `[a-z0-9-]` in the place of a scenario's situation names, or with none,
/// breaks it.
#[test]
fn a_fleet_scenarios_row_without_its_situation_names_fails_the_schema_rule() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/test-inventory.json");
    let text = std::fs::read_to_string(&path).expect("the checkout's inventory reads");
    let inventory = json::parse(&text).expect("the checkout's inventory is JSON");
    assert_eq!(check_inventory(&inventory), Ok(None));
    let scenarios = Value::String(Text::from("fleet-scenarios"));
    let rows = array(at(at(at(&inventory, "qualified"), "long-run"), "rows"));
    let place = rows
        .iter()
        .position(|row| member(row, "id") == Some(&scenarios));
    let place = Integer::from(place.expect("the lane holds the row") as u64);
    let named = |names: &[&str]| {
        Value::Array(
            names
                .iter()
                .map(|name| Value::String(Text::from(*name)))
                .collect(),
        )
    };
    let count = |count: u64| Value::Integer(Integer::from(count));
    let holders: [&[Value]; 2] = [
        &[Value::String(Text::from("judged")), count(1)],
        &[
            Value::String(Text::from("hostile")),
            Value::String(Text::from("foreign")),
        ],
    ];
    let needs = "row fleet-scenarios needs a judged table of unique scenarios and the hostile outcomes, verdicts and situation names of other scenarios, the two holding exactly the scenarios its members name";
    for holder in holders {
        let mut path: Vec<Value> = ["qualified", "long-run", "rows"]
            .map(|key| Value::String(Text::from(key)))
            .to_vec();
        path.push(Value::Integer(place.clone()));
        path.extend(holder.iter().cloned());
        let changes: [Option<Value>; 6] = [
            None,
            Some(count(2)),
            Some(Value::Array(vec![count(2)])),
            Some(named(&[""])),
            Some(named(&["Census"])),
            Some(named(&["census at cap"])),
        ];
        for change in changes {
            let mut edited = inventory.clone();
            edit_in(&mut edited, &path, &|holder| {
                let Value::Object(holder) = holder else {
                    panic!("a group or an entry, not {holder:?}");
                };
                *holder = match &change {
                    Some(situations) => {
                        let mut held = holder.clone();
                        held.insert("situations", situations.clone());
                        held
                    }
                    None => without(holder, &Text::from("situations")),
                };
            });
            assert_eq!(
                check_inventory(&edited),
                Ok(Some(Text::from(needs))),
                "{holder:?} with {change:?}"
            );
        }
    }
}

#[test]
fn a_lane_names_each_test_once_and_a_test_lane_a_target_of_its_crate() {
    assert_eq!(checks("twice"), 7);
    assert_eq!(checks("place"), 12);
}

#[test]
fn a_lane_of_isa_rows_holds_no_other_kind_and_names_an_architecture_and_features() {
    assert_eq!(checks("isa"), 15);
}

#[test]
fn a_row_id_stands_once_in_the_qualified_map() {
    assert_eq!(checks("ids"), 5);
}

#[test]
fn the_asan_entry_lists_declared_targets_and_requires_witnesses_of_each() {
    assert_eq!(checks("asan targets"), 8);
    assert_eq!(checks("asan outside"), 4);
    assert_eq!(checks("asan unrequired"), 4);
}

#[test]
fn a_test_lane_whose_crate_is_a_list_or_a_map_is_a_fault() {
    assert_eq!(checks("key"), 2);
    for (name, kind) in [
        ("a test lane whose crate is a list", "list"),
        ("a test lane whose crate is a map", "dict"),
    ] {
        let inventory = input("inventory", at(row("check_inventory", name), "inventory"));
        let sentence =
            format!("qualified lane search names a crate of type {kind}, which is no key of a map");
        assert_eq!(fault_of(check_inventory(&inventory)), sentence, "{name}");
    }
}

#[test]
fn a_count_the_matcher_refuses_is_the_row_s_problem() {
    assert_eq!(checks("count"), 3);
}

#[test]
fn an_inventory_that_keeps_each_rule_has_no_problem() {
    assert_eq!(checks("passes"), 48);
}

#[test]
fn a_declaration_holds_the_registry_s_ignores_and_the_catalog_s_tests() {
    assert_eq!(declares("declared"), 23);
}

#[test]
fn a_registry_row_names_a_target_the_inventory_declares() {
    assert_eq!(declares("undeclared"), 14);
}

#[test]
fn a_loom_module_and_the_interpreter_ignore_tests_outside_the_selections() {
    assert_eq!(declares("loom"), 3);
    assert_eq!(declares("interpreter"), 6);
}

#[test]
fn a_required_control_is_neither_ignored_nor_cited_by_the_catalog_job() {
    assert_eq!(declares("controls"), 9);
    assert_eq!(declares("repeats"), 5);
}

#[test]
fn unbuilt_modules_leave_each_record_of_the_job_a_runnable_test() {
    assert_eq!(declares("bare"), 13);
}

#[test]
fn the_sanitized_rows_the_guest_entry_and_the_lanes_stand_on_their_side_of_the_ignores() {
    assert_eq!(declares("sanitized"), 4);
    assert_eq!(declares("scoped"), 6);
    assert_eq!(declares("side"), 6);
}

#[test]
fn a_catalog_or_an_inventory_of_another_shape_is_a_fault_of_a_declaration() {
    assert_eq!(declares("fault"), 9);
    let scratch = Scratch::new("selector-inventory");
    for (name, sentence) in [
        (
            "a catalog that is a list",
            "the catalog is list where a declaration reads a map",
        ),
        (
            "a catalog that is a map whose records are null",
            "the catalog's records is NoneType where a declaration reads a list",
        ),
        (
            "an inventory without the asan entry",
            "the asan entry is absent where a declaration reads a map",
        ),
        (
            "an inventory whose loom module is a list",
            "loom module model is list where a declaration reads a map",
        ),
    ] {
        let row = row("declare", name);
        let inventory = input("inventory", at(row, "inventory"));
        let registry = registry_of(at(row, "registry"), &Scratch::under(&scratch.0, "registry"));
        let catalog = input("catalog", at(row, "catalog"));
        let found = declare(&inventory, &registry, &catalog);
        assert_eq!(fault_of(found), sentence, "{name}");
    }
}

/// A declaration whose required target names a job holds each record of the catalog to the catalog's
/// shape rule before it reads the record's job or tests, and refuses the catalog with the rule's
/// sentence at the first record that fails it. A record with no test and no control passes under a
/// job that is a fuzz lane of the inventory.
#[test]
fn a_catalog_record_of_the_wrong_shape_refuses_the_declaration_with_the_shape_rule_s_sentence() {
    let scratch = Scratch::new("selector-inventory");
    let whole = parsed(&Text::from(r#"{"base": "small", "edits": []}"#));
    let registry = registry_of(&whole, &scratch);
    let inventory = small("inventory");
    let refusal = |catalog: &Value| match declare(&inventory, &registry, catalog) {
        Err(Error::Refused(refusal)) => (refusal.code(), refusal.reason().to_string()),
        other => panic!("a refusal, not {other:?}"),
    };
    let fields = "needs the fields ['id', 'property', 'transition', 'invariant', 'job', 'tests', 'controls', 'reference']";
    let bare = r#"{"id": "bare", "property": "p", "transition": "t", "invariant": "v", "job": "JOB", "tests": [], "controls": [], "reference": "r"}"#;
    let appended = |record: &str| format!(r#"[["splice", ["records"], 3, 3, [{record}]]]"#);
    for (edits, words) in [
        (
            r#"[["remove", ["records", 2, "id"]]]"#.to_owned(),
            format!("malformed catalog record 2: {fields}"),
        ),
        (
            r#"[["remove", ["records", 0, "reference"]]]"#.to_owned(),
            format!("malformed catalog record 0 with id 'first': {fields}"),
        ),
        (
            r#"[["set", ["records", 1, "tests"], "k::more"]]"#.to_owned(),
            "malformed catalog record 1 with id 'second': tests must be a list of names".to_owned(),
        ),
        (
            r#"[["set", ["records", 1, "tests"], ["k::cited", 7, "k::more"]]]"#.to_owned(),
            "malformed catalog record 1 with id 'second': tests must be a list of names".to_owned(),
        ),
        (
            r#"[["set", ["records", 0, "controls"], [{"test": "k::held"}]]]"#.to_owned(),
            "malformed catalog record 0 with id 'first': controls must be a list of {test, violation}".to_owned(),
        ),
        (
            r#"[["set", ["records", 2, "job"], ["loom"]]]"#.to_owned(),
            "malformed catalog record 2 with id 'another-job': id, property, transition, invariant and job need text".to_owned(),
        ),
        (
            appended(r#""no record""#),
            format!("malformed catalog record 3: {fields}"),
        ),
        (
            appended(&bare.replace("JOB", "search")),
            "malformed catalog record 3 with id 'bare': needs a test or a control".to_owned(),
        ),
    ] {
        let found = refusal(&small_catalog(&edits));
        assert_eq!(found, (TOOL_FAILURE, words), "{edits}");
    }
    let fuzzed = small_catalog(&appended(&bare.replace("JOB", "fuzz")));
    let sound = declare(&inventory, &registry, &small("catalog")).expect("the fixtures declare");
    assert_eq!(declare(&inventory, &registry, &fuzzed), Ok(sound));
    // A job that the sanitized entry's target alone names reaches the same rule.
    let sanitized = applied(
        &inventory,
        &parsed(&Text::from(
            r#"[["remove", ["ordinary", "core", "required", "core", "catalog"]],
                ["set", ["asan", "required", "core", "catalog"], "workspace"]]"#,
        )),
    );
    assert!(declare(&sanitized, &registry, &small("catalog")).is_ok());
    let lacking = small_catalog(r#"[["remove", ["records", 0, "reference"]]]"#);
    match declare(&sanitized, &registry, &lacking) {
        Err(Error::Refused(refusal)) => assert_eq!(
            (refusal.code(), refusal.reason().to_string()),
            (
                TOOL_FAILURE,
                format!("malformed catalog record 0 with id 'first': {fields}")
            )
        ),
        other => panic!("a refusal, not {other:?}"),
    }
    // A load passes the declaration's refusal on.
    let files = Scratch::under(&scratch.0, "load");
    let paths: Vec<PathBuf> = FILES
        .iter()
        .map(|kind| files.0.join(format!("{kind}.json")))
        .collect();
    let lacking = small_catalog(r#"[["remove", ["records", 2, "id"]]]"#);
    for (path, value) in paths.iter().zip([&inventory, &small("registry"), &lacking]) {
        write_new(path, json::line(value).as_bytes());
    }
    let loaded = load_inventory(&paths[0], &paths[1], &paths[2]);
    let refused = (
        TOOL_FAILURE,
        format!("malformed catalog record 2: {fields}"),
    );
    match loaded {
        Err(Error::Refused(refusal)) => {
            assert_eq!((refusal.code(), refusal.reason().to_string()), refused);
        }
        other => panic!("a refusal, not {other:?}"),
    }
}

/// `declare` treats the keys of a `records` map and the code points of a `records` string as
/// records, so the first one fails the required-fields rule. A map or a string of zero items
/// declares as an empty list does, and a declaration whose targets name no catalog job succeeds
/// on a catalog it leaves unread.
#[test]
fn a_records_map_or_string_refuses_the_declaration_at_its_first_key_or_code_point() {
    let scratch = Scratch::new("selector-inventory");
    let whole = parsed(&Text::from(r#"{"base": "small", "edits": []}"#));
    let registry = registry_of(&whole, &scratch);
    let inventory = small("inventory");
    let records = |records: &str| small_catalog(&format!(r#"[["set", ["records"], {records}]]"#));
    let words = "malformed catalog record 0: needs the fields ['id', 'property', 'transition', 'invariant', 'job', 'tests', 'controls', 'reference']";
    for keyed in [r#"{"first": {"id": "first"}, "second": 2}"#, r#""é𝄞""#] {
        match declare(&inventory, &registry, &records(keyed)) {
            Err(Error::Refused(refusal)) => {
                let found = (refusal.code(), refusal.reason().to_string());
                assert_eq!(found, (TOOL_FAILURE, words.to_owned()), "{keyed}");
            }
            other => panic!("{keyed}: a refusal, not {other:?}"),
        }
    }
    let listed = declare(&inventory, &registry, &records("[]")).expect("an empty list declares");
    for empty in ["{}", r#""""#] {
        let declared = declare(&inventory, &registry, &records(empty));
        assert_eq!(declared.as_ref(), Ok(&listed), "{empty}");
    }
    let jobless = applied(
        &inventory,
        &parsed(&Text::from(
            r#"[["remove", ["ordinary", "core", "required", "core", "catalog"]]]"#,
        )),
    );
    let keyed = records(r#"{"first": 1}"#);
    assert!(declare(&jobless, &registry, &keyed).is_ok());
}

#[test]
fn a_load_returns_the_declaration_of_its_three_files() {
    assert_eq!(loads("declared"), 12);
}

#[test]
fn a_text_that_is_no_json_is_an_unreadable_inventory_or_catalog() {
    assert_eq!(loads("unreadable inventory"), 7);
    assert_eq!(loads("unreadable catalog"), 3);
}

#[test]
fn an_inventory_that_breaks_its_schema_is_a_malformed_inventory() {
    assert_eq!(loads("malformed"), 10);
}

#[test]
fn the_registry_s_refusal_and_the_declaration_s_pass_through_a_load() {
    assert_eq!(loads("registry"), 5);
    assert_eq!(loads("declare"), 3);
}

/// The refusal of `read` reaches the caller unchanged for the file that `read` refuses first, in the
/// order inventory, registry, catalog.
#[test]
fn the_refusal_of_read_passes_through_a_load_unchanged() {
    assert_eq!(loads("read"), 7);
    for (name, file) in [
        ("an absent inventory", 0),
        ("a directory as the inventory", 0),
        ("an inventory of bytes that are no UTF-8", 0),
        ("an inventory path with a NUL byte", 0),
        ("an absent registry", 1),
        ("an absent catalog", 2),
        ("a directory as the catalog", 2),
        ("an absent catalog beside an absent registry", 1),
    ] {
        let loaded = load(row("load_inventory", name));
        let refused = crate::selector::read(&loaded.paths[file]).expect_err("read refuses");
        assert_eq!(loaded.result, Err(refused), "{name}");
    }
}

/// A text of 256 levels loads and one of 257 is a fault that names the document and its path; a
/// text that the parser leaves past `json::MAX_DEPTH` levels is the same fault.
#[test]
fn a_text_nested_past_the_bound_is_a_fault_of_a_load() {
    assert_eq!(loads("fault"), 5);
    assert_eq!(super::MAX_REGISTRY_DEPTH, 256);
    for (name, file, kind) in [
        ("an inventory nested 257 levels", 0, "inventory"),
        ("an inventory nested 1001 levels", 0, "inventory"),
        (
            "an inventory that is no JSON nested 1001 levels",
            0,
            "inventory",
        ),
        ("a catalog nested 257 levels", 2, "catalog"),
    ] {
        let loaded = load(row("load_inventory", name));
        let path = loaded.paths[file].display();
        let sentence = format!("the {kind} {path} nests past 256 levels");
        assert_eq!(fault_of(loaded.result), sentence, "{name}");
    }
    assert!(
        load(row("load_inventory", "a catalog nested 256 levels"))
            .result
            .is_ok()
    );
    // The recorded inventory text holds one count of situations for a group, so its load reads the 256
    // levels and ends at the schema rule.
    let read = load(row("load_inventory", "an inventory nested 256 levels"));
    let refused = form(read.result, |declared| one("declared", declared));
    let needs = "the two holding exactly the scenarios its members name";
    assert!(reason_of(&refused).ends_with(&Text::from(needs)));
}

#[test]
fn a_record_cites_its_tests_and_then_its_controls_tests() {
    assert_eq!(holds("cited_tests", cited_rule, "cited"), 7);
    assert_eq!(holds("cited_tests", cited_rule, "no map"), 4);
}

#[test]
fn each_stated_row_names_one_of_the_stated_differences() {
    let known = [
        WORDS,
        REGISTRY_WORDS,
        READ,
        NUL,
        FAULT,
        UNASSIGNED,
        BOUND,
        GRAMMAR,
        SURROGATE,
        COUNT,
        SHAPE,
        NONMAP,
        RECORD,
        KEYED,
        NAMES,
    ];
    let mut count = 0;
    for function in [
        "check_inventory",
        "declare",
        "load_inventory",
        "cited_tests",
    ] {
        for stated in rows(function).iter().filter_map(stated) {
            assert!(known.contains(&stated), "{stated}");
            count += 1;
        }
    }
    assert_eq!(count, 70 + 79);
}

/// The checkout's own inventory, registry and catalog load, so each lane's tool has a declared
/// inventory to judge by. The declaration holds an `ignored` member in each Loom module, the `miri`
/// cfg, each crate and the `asan` entry.
#[test]
fn the_checkout_s_inventory_registry_and_catalog_declare() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let declared = load_inventory(
        &top.join("scripts/test-inventory.json"),
        &top.join("scripts/test-registry.json"),
        &top.join("verification/obligations.json"),
    );
    let declared =
        declared.unwrap_or_else(|error| panic!("the checkout's inventory loads: {error}"));
    let Value::Object(loom) = at(&declared, "loom") else {
        panic!("the loom cfg is a map");
    };
    let Value::Object(ordinary) = at(&declared, "ordinary") else {
        panic!("the ordinary cfg is a map");
    };
    assert!(!loom.is_empty() && !ordinary.is_empty());
    for (name, holder) in loom.iter().chain(ordinary.iter()) {
        assert!(member(holder, "ignored").is_some(), "{name:?}");
    }
    assert!(matches!(
        at(at(&declared, "miri"), "ignored"),
        Value::Array(_)
    ));
    assert!(matches!(
        at(at(&declared, "asan"), "ignored"),
        Value::Object(_)
    ));
}

/// The thread's per-request limit is the larger of four times the text's length and twice the file's
/// reported block size, so the two buffers of `read` fit within it. The text holds a list of so many
/// zeros that the parser's array of `Value`s needs one request past that limit, so the fault names
/// the parser's refused allocation. The control loads the same files with no limit. For a reported
/// block size from 2147483648 to 4294967295, `read` returns its block-size fault before the parse, and
/// the case asserts that the load returns that fault.
#[test]
fn a_parse_that_the_allocator_refuses_is_a_fault_of_a_load() {
    use std::os::unix::fs::MetadataExt;
    let small = |kind: &str| json::line(&small(kind));
    let zeros = vec!["0"; 400_000].join(",");
    let inventory = small("inventory");
    let texts = [
        format!(
            "{}, \"notes\": [{zeros}]}}",
            &inventory[..inventory.len() - 1]
        ),
        format!("{{\"records\": [], \"notes\": [{zeros}]}}"),
    ];
    for (kind, text) in ["inventory", "catalog"].into_iter().zip(texts) {
        let scratch = Scratch::new("selector-inventory");
        let paths: Vec<PathBuf> = FILES
            .iter()
            .map(|name| scratch.0.join(format!("{name}.json")))
            .collect();
        for (name, path) in FILES.iter().zip(&paths) {
            let bytes = if *name == kind {
                text.clone()
            } else {
                small(name)
            };
            write_new(path, bytes.as_bytes());
        }
        let large = &paths[if kind == "inventory" { 0 } else { 2 }];
        let block = std::fs::metadata(large)
            .expect("the file's status")
            .blksize();
        if (1 << 31..1 << 32).contains(&block) {
            let refused = crate::selector::read(large).expect_err("read refuses the block size");
            assert_eq!(
                load_inventory(&paths[0], &paths[1], &paths[2]),
                Err(refused)
            );
            continue;
        }
        let block = usize::try_from(block).expect("a block size within usize");
        let limit = (4 * text.len()).max(2 * block);
        assert!(
            400_000 * size_of::<Value>() > limit,
            "a block of {block} bytes"
        );
        let load = || load_inventory(&paths[0], &paths[1], &paths[2]);
        let sentence = fault_of(crate::heap::limited(limit, load));
        let words = format!(
            "the {kind} {} is refused by the allocator: ",
            large.display()
        );
        assert!(sentence.starts_with(&words), "{sentence}");
        assert!(load().is_ok(), "{kind}");
    }
}
