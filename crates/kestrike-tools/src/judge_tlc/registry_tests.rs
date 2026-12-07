//! Each case replays the rows of `registry_recorded.json` for one self-test case or one function. A row
//! holds its function's arguments: a tree of files below a scratch top, or changes to the committed
//! registry, to the runner's case list or to the four `.cfg` files that the document's head holds. It
//! holds what the script returned or the class it raised with its sentence, and `stated` marks a row on
//! which the library's outcome differs from the script's.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use sha1::Sha1;

use super::{
    Kind, NESTING_BOUND, READ_BOUND, REGISTRY, check_entries, digests, entry, model_files,
    read_bounded, registry, section,
};
use crate::genmc::refusal::{Code, Error};
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;
use crate::text::Text;
use crate::tla_check::recorded_support::case_of;
use crate::tla_check::{Case, configuration};

const NAME: &str = "registry_recorded.json";
const DOCUMENT: &str = include_str!("registry_recorded.json");

struct Recorded {
    head: Object,
    registry: Object,
    rows: Vec<Object>,
}

static RECORDED: LazyLock<Recorded> = LazyLock::new(|| {
    let Ok(Value::Object(document)) = json::parse_unique(DOCUMENT) else {
        panic!("{NAME} is no JSON object");
    };
    let head = object(get(&document, "recorded")).clone();
    let Ok(Value::Object(registry)) = json::parse_unique(string(get(&head, "registry"))) else {
        panic!("the head's registry is no JSON object");
    };
    let rows = array(get(&document, "rows"))
        .iter()
        .map(|row| object(row).clone())
        .collect();
    Recorded {
        head,
        registry,
        rows,
    }
});

fn get<'v>(object: &'v Object, key: &str) -> &'v Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("{} lacks {key}", json::line(&Value::Object(object.clone()))))
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{} is no object", json::line(other)),
    }
}

fn array(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("{} is no array", json::line(other)),
    }
}

fn string(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("{} is no text", json::line(other)),
    }
}

fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn build(top: &Path, tree: &[Value]) {
    for item in tree.iter().map(object) {
        let path = top.join(string(get(item, "path")));
        if item.iter().all(|(key, _)| *key == "path" || *key == "mode") {
            continue;
        }
        let folder = path.parent().expect("an entry has a parent");
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)
            .expect("the parent is made");
        if item.get("directory").is_some() {
            DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .expect("the directory is made");
        } else if let Some(target) = item.get("link") {
            symlink(string(target), &path).expect("the link is made");
        } else {
            let bytes = contents(item);
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .expect("the file is made");
            file.write_all(&bytes).expect("the file is written");
        }
    }
    for item in tree.iter().map(object).rev() {
        if let Some(Value::Integer(mode)) = item.get("mode") {
            let mode: u32 = mode.to_string().parse().expect("a mode fits 32 bits");
            fs::set_permissions(
                top.join(string(get(item, "path"))),
                Permissions::from_mode(mode),
            )
            .expect("the mode is set");
        }
    }
}

fn contents(item: &Object) -> Vec<u8> {
    if let Some(written) = item.get("text") {
        return string(written).as_bytes().to_vec();
    }
    if let Some(bytes) = item.get("bytes") {
        return array(bytes).iter().map(integer::<u8>).collect();
    }
    if let Some(depth) = item.get("nested") {
        let depth: usize = integer(depth);
        return ["[".repeat(depth), "]".repeat(depth)].concat().into_bytes();
    }
    repeated(string(get(item, "repeat"))).into_bytes()
}

fn integer<T: std::str::FromStr>(value: &Value) -> T {
    match value {
        Value::Integer(whole) => whole
            .to_string()
            .parse()
            .unwrap_or_else(|_| panic!("{whole} is out of range")),
        other => panic!("{} is no integer", json::line(other)),
    }
}

/// `repeated` is the head's registry text with the line of case `name` written twice, the first copy
/// ending in a comma.
fn repeated(name: &str) -> String {
    let registry = string(get(&RECORDED.head, "registry"));
    let opening = format!("    \"{name}\": ");
    let line = registry
        .lines()
        .find(|line| line.starts_with(&opening))
        .expect("the registry holds the case's line");
    registry.replacen(line, &format!("{},\n{line}", line.trim_end_matches(',')), 1)
}

fn modes_cleared(top: &Path, tree: &[Value]) {
    for item in tree.iter().map(object) {
        if item.get("mode").is_some() {
            fs::set_permissions(
                top.join(string(get(item, "path"))),
                Permissions::from_mode(0o700),
            )
            .expect("the mode is cleared");
        }
    }
}

/// `changed` is the head's registry with each change applied in order: a member set, a member removed,
/// or a list reversed, cleared, extended by an item or cut by its first equal item.
fn changed(changes: &[Value]) -> Object {
    let mut declared = RECORDED.registry.clone();
    for change in changes.iter().map(object) {
        let path: Vec<&str> = array(get(change, "at")).iter().map(string).collect();
        let (last, above) = path.split_last().expect("a change names a member");
        let mut holder = &mut declared;
        for key in above {
            holder = match holder.get_mut(key) {
                Some(Value::Object(inner)) => inner,
                _ => panic!("{key} holds no object"),
            };
        }
        if let Some(value) = change.get("set") {
            holder.insert(*last, value.clone());
            continue;
        }
        if change.get("remove").is_some() {
            holder.remove(last).expect("the member stands");
            continue;
        }
        let Some(Value::Array(list)) = holder.get_mut(last) else {
            panic!("{last} holds no list");
        };
        if change.get("reverse").is_some() {
            list.reverse();
        } else if let Some(item) = change.get("without") {
            let at = list
                .iter()
                .position(|held| held == item)
                .expect("the item stands");
            list.remove(at);
        } else if let Some(item) = change.get("append") {
            list.push(item.clone());
        } else {
            assert!(
                change.get("clear").is_some(),
                "{}",
                json::line(&Value::Object(change.clone()))
            );
            list.clear();
        }
    }
    declared
}

/// `case_list` is the head's case list with each change applied: a case's fields replaced, or the
/// head's case of a name appended again.
fn case_list(changes: &[Value]) -> Vec<Case> {
    let head: Vec<Object> = array(get(&RECORDED.head, "cases"))
        .iter()
        .map(|case| object(case).clone())
        .collect();
    let named = |name: &str| {
        head.iter()
            .find(|case| string(get(case, "name")) == name)
            .cloned()
    };
    let mut cases = head.clone();
    for change in changes.iter().map(object) {
        if let Some(name) = change.get("append") {
            cases.push(named(string(name)).expect("the appended case stands"));
            continue;
        }
        let name = string(get(change, "case"));
        for case in cases
            .iter_mut()
            .filter(|case| string(get(case, "name")) == name)
        {
            for (key, value) in object(get(change, "fields")).iter() {
                case.insert(key.clone(), value.clone());
            }
        }
    }
    cases.iter().map(case_of).collect()
}

/// `source` writes the head's four `.cfg` texts into `folder` with each change applied: a file's text
/// replaced or added, a file removed, or a directory made in its place.
fn source(folder: &Path, changes: &[Value]) {
    let mut files: Vec<(String, String)> = object(get(&RECORDED.head, "configurations"))
        .iter()
        .map(|(name, text)| (name.to_string(), string(text).to_owned()))
        .collect();
    for change in changes.iter().map(object) {
        let name = string(get(change, "file"));
        files.retain(|(held, _)| held != name);
        if let Some(text) = change.get("text") {
            files.push((name.to_owned(), string(text).to_owned()));
        }
    }
    for (name, text) in files {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(folder.join(name))
            .expect("the configuration is made");
        file.write_all(text.as_bytes())
            .expect("the configuration is written");
    }
    for change in changes.iter().map(object) {
        if change.get("directory").is_some() {
            DirBuilder::new()
                .mode(0o700)
                .create(folder.join(string(get(change, "file"))))
                .expect("the directory is made");
        }
    }
}

fn function(row: &Object) -> &str {
    string(get(row, "function"))
}

fn test(row: &Object) -> &str {
    string(get(row, "test"))
}

fn tree(row: &Object) -> &[Value] {
    object(get(row, "arguments")).get("tree").map_or(&[], array)
}

fn list<'v>(arguments: &'v Object, key: &str) -> &'v [Value] {
    arguments.get(key).map_or(&[], array)
}

/// `call` builds the row's tree below `top`, then dispatches on the row's `function`. It checks the
/// `read_json` digest against a fresh read and each `model_digests` digest against `model.bytes`; for
/// `section`, it checks that the result points to the named member of `declared`.
fn call(row: &Object, top: &Path) -> Result<Value, Error> {
    let arguments = object(get(row, "arguments"));
    build(top, tree(row));
    match function(row) {
        "read_json" => {
            let below = Path::new(string(get(arguments, "path")));
            read_bounded(top, below, READ_BOUND).map(|(value, digest)| {
                let bytes = fs::read(top.join(below)).expect("the read file reads again");
                assert_eq!(digest, crate::python::hexdigest(&bytes));
                value
            })
        }
        "registry" => registry(top).map(|(declared, _)| Value::Object(declared)),
        "model_files" => model_files(top).map(|paths| {
            Value::Array(
                paths
                    .iter()
                    .map(|path| {
                        let below = path.strip_prefix(top).expect("a model lies below the top");
                        Value::String(Text::from_os(below.as_os_str()))
                    })
                    .collect(),
            )
        }),
        "model_digests" => digests(top, READ_BOUND).map(|models| {
            let mut found = Object::new();
            for model in models {
                assert_eq!(model.digest, crate::python::hexdigest(&model.bytes));
                found.insert(model.name, text(&model.digest));
            }
            Value::Object(found)
        }),
        "section" => {
            let declared = changed(list(arguments, "changes"));
            let name = string(get(arguments, "name"));
            let kind = match string(get(arguments, "kind")) {
                "object" => Kind::Object,
                _ => Kind::List,
            };
            section(&declared, name, kind).map(|found| {
                assert!(std::ptr::eq(found, get(&declared, name)), "{name}");
                let mut member = Object::new();
                member.insert("member", text(name));
                Value::Object(member)
            })
        }
        "check_entries" => {
            let declared = changed(list(arguments, "changes"));
            source(top, list(arguments, "source"));
            check_entries(
                object(get(&declared, "cases")),
                &case_list(list(arguments, "cases")),
                top,
            )
            .map(|()| Value::Null)
        }
        "entry" => {
            source(top, list(arguments, "source"));
            let name = string(get(arguments, "case"));
            let case = case_list(list(arguments, "cases"))
                .into_iter()
                .find(|case| case.name == name)
                .expect("the row's case stands");
            let distinct = arguments.get("distinct").map(|count| match count {
                Value::Integer(count) => count.clone(),
                other => panic!("{} is no count", json::line(other)),
            });
            entry(&case, top, distinct).map(Value::Object)
        }
        other => panic!("no function is named {other}"),
    }
}

/// `outcome` stores a successful value under `returned` and an error class under `raised`. For
/// `Error::Refusal` it also stores the exit code, the completion and the reason under `code`,
/// `completion` and `sentence`; it maps `Error::Runtime` to `Runtime`, and gives `Error::Os` the class
/// alone.
fn outcome(result: Result<Value, Error>) -> Object {
    let mut found = Object::new();
    let (class, sentence) = match result {
        Ok(value) => {
            found.insert("returned", value);
            return found;
        }
        Err(Error::Refusal(refusal)) => {
            found.insert("raised", text("Refusal"));
            found.insert(
                "code",
                Value::Integer(Integer::from(u64::from(refusal.code().exit()))),
            );
            found.insert("completion", text(refusal.completion()));
            found.insert("sentence", text(refusal.reason()));
            return found;
        }
        Err(Error::Os(_)) => ("OSError", None),
        Err(Error::Key(words)) => ("KeyError", Some(words)),
        Err(Error::Value(words)) => ("ValueError", Some(words)),
        Err(Error::Type(words)) => ("TypeError", Some(words)),
        Err(Error::Runtime(words)) => ("Runtime", Some(words)),
        Err(Error::Index(words)) => ("IndexError", Some(words)),
    };
    found.insert("raised", text(class));
    if let Some(sentence) = sentence {
        found.insert("sentence", text(&sentence));
    }
    found
}

/// `recorded` copies the row's `returned`, `raised`, `code`, `completion` and `sentence` members when
/// present, with each `<top>` of the sentence written as `top`.
fn recorded(row: &Object, top: &Path) -> Object {
    let top = Text::from_os(top.as_os_str()).to_string();
    let mut result = Object::new();
    for (key, value) in row.iter() {
        match key.to_str() {
            Some("returned" | "raised" | "code" | "completion") => {
                result.insert(key.clone(), value.clone())
            }
            Some("sentence") => {
                result.insert(key.clone(), text(&string(value).replace("<top>", &top)))
            }
            _ => {}
        }
    }
    result
}

fn sentence(result: &Object) -> &str {
    string(get(result, "sentence"))
}

/// `holds` requires `found` to equal `recorded(row, top)` for an unmarked row. `words` requires the
/// recorded class, and for a class other than `OSError` the recorded sentence's prefix through its first
/// `: ` and a nonempty rest. `class` requires `Runtime` where the script raised `StopIteration` or
/// `error`. For `link`, the sentence is `a committed model is unreadable: <path> is a symbolic link` for
/// `model_digests` and `unreadable <top>/<REGISTRY>: <path> is a symbolic link` otherwise, `<path>` from
/// the first tree item with a `link` member. A `bound` row of nested arrays requires the refusal at
/// [`NESTING_BOUND`]; another `bound` row requires the recorded value, read at [`READ_BOUND`].
fn holds(row: &Object, top: &Path, found: &Object) {
    let expected = recorded(row, top);
    let label = format!(
        "{} of {}, {}",
        function(row),
        test(row),
        string(get(row, "input"))
    );
    let stated = row.get("stated").map(string);
    match stated {
        None => assert_eq!(found, &expected, "{label}"),
        Some("bound") if object(&tree(row)[0]).get("nested").is_none() => {
            assert_eq!(found, &expected, "{label}");
        }
        Some("bound") => {
            assert!(expected.get("returned").is_some(), "{label}");
            assert_eq!(sentence(found), nesting_refusal(top), "{label}");
        }
        Some("words") => {
            assert_eq!(get(found, "raised"), get(&expected, "raised"), "{label}");
            if string(get(&expected, "raised")) != "OSError" {
                let lead =
                    &sentence(&expected)[..=sentence(&expected).find(": ").expect("a lead") + 1];
                assert!(
                    sentence(found).starts_with(lead),
                    "{label}: {}",
                    sentence(found)
                );
                assert!(sentence(found).len() > lead.len(), "{label}");
            }
        }
        Some("class") => {
            let raised = string(get(&expected, "raised"));
            assert!(
                matches!(raised, "StopIteration" | "error"),
                "{label}: {raised}"
            );
            assert_eq!(string(get(found, "raised")), "Runtime", "{label}");
        }
        Some("link") => {
            let link = tree(row)
                .iter()
                .map(object)
                .find(|item| item.get("link").is_some())
                .map(|item| string(get(item, "path")))
                .expect("a link row holds a link");
            let lead = if function(row) == "model_digests" {
                "a committed model is unreadable: ".to_owned()
            } else {
                format!("unreadable {}: ", top.join(REGISTRY).display())
            };
            assert_eq!(string(get(found, "raised")), "Refusal", "{label}");
            assert_eq!(
                sentence(found),
                format!("{lead}{link} is a symbolic link"),
                "{label}"
            );
        }
        Some(other) => panic!("{label}: no difference is named {other}"),
    }
}

fn nesting_refusal(top: &Path) -> String {
    format!(
        "unreadable {}: {}, {NESTING_BOUND} levels",
        top.join(REGISTRY).display(),
        json::DEPTH_REASON
    )
}

/// `replayed` calls each selected row's function in a scratch directory of its own, checks the result
/// with [`holds`], and returns the count of rows.
fn replayed(select: impl Fn(&Object) -> bool) -> usize {
    let mut count = 0;
    for row in RECORDED.rows.iter().filter(|row| select(row)) {
        let scratch = Scratch::new("judge-tlc");
        let found = outcome(call(row, &scratch.0));
        modes_cleared(&scratch.0, tree(row));
        holds(row, &scratch.0, &found);
        count += 1;
    }
    count
}

fn of_test(name: &'static str) -> impl Fn(&Object) -> bool {
    move |row| test(row) == name
}

fn composed(functions: &'static [&'static str]) -> impl Fn(&Object) -> bool {
    move |row| test(row) == "composed" && functions.contains(&function(row))
}

/// The self-test cases whose inputs the rows hold, each with its count of rows.
const TESTS: [(&str, usize); 9] = [
    ("test_a_registry_that_names_a_case_twice_is_unreadable", 1),
    (
        "test_results_json_the_decoder_cannot_hold_is_a_tool_failure_under_judge_and_pins",
        1,
    ),
    ("test_a_registry_that_is_no_object_is_a_tool_failure", 1),
    (
        "test_an_unreadable_receipt_input_is_a_tool_failure_with_a_report",
        2,
    ),
    ("test_each_registry_control_is_refused_by_its_rule", 220),
    ("test_each_source_control_is_refused_by_its_rule", 24),
    (
        "test_pins_leaves_out_only_the_comparisons_with_the_cases_map",
        5,
    ),
    ("test_each_case_list_control_is_refused_by_its_rule", 33),
    (
        "test_pins_prints_the_committed_entry_of_each_case_of_the_run",
        162,
    ),
];

const FUNCTIONS: [&str; 7] = [
    "read_json",
    "registry",
    "model_files",
    "model_digests",
    "section",
    "entry",
    "check_entries",
];

fn replays(name: &'static str) {
    let (_, count) = TESTS
        .iter()
        .find(|(test, _)| *test == name)
        .expect("a listed test");
    assert_eq!(replayed(of_test(name)), *count, "{name}");
}

fn refused_inputs(name: &str) -> BTreeSet<&'static str> {
    RECORDED
        .rows
        .iter()
        .filter(|row| test(row) == name && row.get("raised").map(string) == Some("Refusal"))
        .map(|row| string(get(row, "input")))
        .collect()
}

#[test]
fn a_registry_that_names_a_case_twice_is_unreadable() {
    replays("test_a_registry_that_names_a_case_twice_is_unreadable");
}

#[test]
fn results_json_the_decoder_cannot_hold_is_a_tool_failure_under_judge_and_pins() {
    replays("test_results_json_the_decoder_cannot_hold_is_a_tool_failure_under_judge_and_pins");
}

#[test]
fn a_registry_that_is_no_object_is_a_tool_failure() {
    replays("test_a_registry_that_is_no_object_is_a_tool_failure");
}

#[test]
fn an_unreadable_receipt_input_is_a_tool_failure_with_a_report() {
    replays("test_an_unreadable_receipt_input_is_a_tool_failure_with_a_report");
}

/// Of the 37 registry controls, the 26 that remove a section, give one another type or plant an entry
/// the six sentences of `check_entries` name trigger refusals in `section` or `check_entries`.
#[test]
fn each_registry_control_is_refused_by_its_rule() {
    replays("test_each_registry_control_is_refused_by_its_rule");
    assert_eq!(
        refused_inputs("test_each_registry_control_is_refused_by_its_rule").len(),
        26
    );
}

#[test]
fn each_source_control_is_refused_by_its_rule() {
    replays("test_each_source_control_is_refused_by_its_rule");
}

/// The four `pins` entry controls and the `.cfg` that drops an invariant trigger refusals in
/// `check_entries`.
#[test]
fn pins_leaves_out_only_the_comparisons_with_the_cases_map() {
    replays("test_pins_leaves_out_only_the_comparisons_with_the_cases_map");
    let pins = refused_inputs("test_pins_leaves_out_only_the_comparisons_with_the_cases_map");
    let source = refused_inputs("test_each_source_control_is_refused_by_its_rule");
    assert_eq!(
        (pins.len(), source.into_iter().collect::<Vec<_>>()),
        (4, vec!["a .cfg that drops an invariant"])
    );
}

#[test]
fn each_case_list_control_is_refused_by_its_rule() {
    replays("test_each_case_list_control_is_refused_by_its_rule");
}

#[test]
fn pins_prints_the_committed_entry_of_each_case_of_the_run() {
    replays("test_pins_prints_the_committed_entry_of_each_case_of_the_run");
    let cases = object(get(&RECORDED.registry, "cases"));
    let named = of_test("test_pins_prints_the_committed_entry_of_each_case_of_the_run");
    for row in RECORDED.rows.iter().filter(|row| named(row)) {
        let name = string(get(object(get(row, "arguments")), "case"));
        assert_eq!(get(row, "returned"), get(cases, name), "{name}");
    }
}

#[test]
fn read_json_holds_its_composed_rows() {
    assert_eq!(replayed(composed(&["read_json"])), 26);
}

#[test]
fn registry_holds_its_composed_rows() {
    assert_eq!(replayed(composed(&["registry"])), 10);
}

#[test]
fn the_models_list_and_digests_hold_their_composed_rows() {
    assert_eq!(replayed(composed(&["model_files", "model_digests"])), 24);
}

#[test]
fn section_and_check_entries_hold_their_composed_rows() {
    assert_eq!(replayed(composed(&["section", "check_entries"])), 17);
}

#[test]
fn entry_holds_its_composed_rows() {
    assert_eq!(replayed(composed(&["entry"])), 5);
}

/// Every row names one of the seven functions and a self-test case of [`TESTS`] or `composed`, so the
/// cases above replay each row.
#[test]
fn every_row_is_replayed_by_a_case() {
    for row in &RECORDED.rows {
        assert!(FUNCTIONS.contains(&function(row)), "{}", function(row));
        assert!(
            test(row) == "composed" || TESTS.iter().any(|(name, _)| *name == test(row)),
            "{}",
            test(row)
        );
    }
    let listed: usize = TESTS.iter().map(|(_, count)| count).sum();
    assert_eq!(listed + 26 + 10 + 24 + 17 + 5, RECORDED.rows.len());
}

fn row_named(function_name: &str, input: &str) -> &'static Object {
    RECORDED
        .rows
        .iter()
        .find(|row| function(row) == function_name && string(get(row, "input")) == input)
        .unwrap_or_else(|| panic!("no row of {function_name} is {input}"))
}

/// A read takes a file of exactly its bound and refuses one byte more, before it parses the text. Both
/// refusals end with `larger than <bound> bytes`.
#[test]
fn a_read_refuses_a_file_one_byte_past_its_bound() {
    let row = row_named("read_json", "a file one byte past the bound");
    let scratch = Scratch::new("judge-tlc");
    build(&scratch.0, tree(row));
    let size = fs::metadata(scratch.0.join(REGISTRY))
        .expect("the file stands")
        .len();
    let read = |bound| {
        outcome(read_bounded(&scratch.0, Path::new(REGISTRY), bound).map(|(value, _)| value))
    };
    assert_eq!(read(size), recorded(row, &scratch.0));
    let refused = read(size - 1);
    assert_eq!(
        sentence(&refused),
        format!(
            "unreadable {}: larger than {} bytes",
            scratch.0.join(REGISTRY).display(),
            size - 1
        )
    );
    let models = Scratch::new("judge-tlc");
    build(
        &models.0,
        &[json::parse(r#"{"path": "tla/check.py", "text": "c\n"}"#).expect("an entry")],
    );
    assert_eq!(digests(&models.0, 2).map(|found| found.len()).ok(), Some(1));
    match digests(&models.0, 1) {
        Err(Error::Refusal(refusal)) => {
            assert_eq!(refusal.code(), Code::ToolFailure);
            assert_eq!(
                refusal.reason(),
                "a committed model is unreadable: larger than 1 bytes"
            );
        }
        other => panic!("{other:?}"),
    }
}

/// The script reads 256 and 257 levels of nested arrays and refuses 994; `read_json` reads 256 levels
/// and refuses 257 and 994.
#[test]
fn a_read_refuses_json_nested_past_the_module_s_bound() {
    let cases = [
        ("nesting at the module's bound", 256, true),
        ("nesting one level past the module's bound", 257, true),
        ("nesting at the interpreter's limit", 994, false),
    ];
    for (input, depth, script_reads) in cases {
        let row = row_named("read_json", input);
        let nested: usize = integer(get(object(&tree(row)[0]), "nested"));
        assert_eq!(
            (nested, row.get("returned").is_some()),
            (depth, script_reads),
            "{input}"
        );
        let scratch = Scratch::new("judge-tlc");
        build(&scratch.0, tree(row));
        let found = outcome(
            read_bounded(&scratch.0, Path::new(REGISTRY), READ_BOUND).map(|(value, _)| value),
        );
        if depth <= NESTING_BOUND {
            assert_eq!(found, recorded(row, &scratch.0), "{input}");
        } else {
            assert_eq!(sentence(&found), nesting_refusal(&scratch.0), "{input}");
        }
    }
}

/// A writerless FIFO at the registry's path yields end of file at once, so `read_json` refuses the
/// empty input as invalid JSON.
#[test]
fn a_fifo_with_no_writer_at_the_registry_is_unreadable() {
    let scratch = Scratch::new("judge-tlc");
    let folder = scratch.0.join("verification/tlc");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)
        .expect("the folder is made");
    let made = std::process::Command::new("/usr/bin/mkfifo")
        .args(["-m", "600"])
        .arg(folder.join("expected.json"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("mkfifo starts");
    assert!(made.success());
    let found =
        outcome(read_bounded(&scratch.0, Path::new(REGISTRY), READ_BOUND).map(|(value, _)| value));
    assert_eq!(string(get(&found, "raised")), "Refusal");
    let lead = format!("unreadable {}: ", scratch.0.join(REGISTRY).display());
    assert!(sentence(&found).starts_with(&lead), "{}", sentence(&found));
}

/// `entry` reads a case's base through `tla_check::configuration`, by its path under the source
/// directory: a symbolic link to the committed base gives the same entry.
#[test]
fn a_base_is_read_through_a_link_by_its_path() {
    let cases = case_list(&[]);
    let put = cases
        .iter()
        .find(|case| case.name == "put")
        .expect("put stands");
    let plain = Scratch::new("judge-tlc");
    source(&plain.0, &[]);
    let linked = Scratch::new("judge-tlc");
    source(&linked.0, &[]);
    fs::rename(linked.0.join("Lifecycle.cfg"), linked.0.join("real.cfg")).expect("the base moves");
    symlink("real.cfg", linked.0.join("Lifecycle.cfg")).expect("the link is made");
    let committed = entry(put, &plain.0, None).expect("the committed base reads");
    assert_eq!(
        entry(put, &linked.0, None).expect("the linked base reads"),
        committed
    );
    assert_eq!(
        configuration(put, &linked.0).expect("the configuration reads"),
        configuration(put, &plain.0).expect("the configuration reads")
    );
}

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn every_recorded_document_names_the_blob_of_the_script() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/judge_tlc");
    let mut names: Vec<OsString> = fs::read_dir(&directory)
        .expect("the module's directory lists")
        .map(|entry| entry.expect("the module's directory lists").file_name())
        .filter(|name| name.as_bytes().ends_with(b"_recorded.json"))
        .collect();
    names.sort();
    assert!(names.contains(&OsString::from(NAME)), "{names:?}");
    for script in ["scripts/judge-tlc.py", "tla/check.py"] {
        let bytes = match fs::read(checkout().join(script)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => panic!("{script}: {error}"),
        };
        let blob = blob_id::<Sha1>(&bytes);
        for name in &names {
            let content =
                fs::read_to_string(directory.join(name)).expect("a recorded document reads");
            let Ok(Value::Object(document)) = json::parse(&content) else {
                panic!("{name:?} is no JSON object");
            };
            let (first, head) = document.iter().next().expect("a document has members");
            assert_eq!(*first, "recorded", "{name:?}");
            assert_eq!(
                string(get(object(get(object(head), "blobs")), script)),
                blob,
                "{name:?} {script}"
            );
        }
    }
}
