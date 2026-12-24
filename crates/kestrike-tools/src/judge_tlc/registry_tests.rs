//! Each case replays the rows of `registry_recorded.json` for one self-test case or one function. A row
//! holds its function's arguments: a tree of files below a scratch top, or changes to the committed
//! registry, to the runner's case list or to the four `.cfg` files that the document's head holds. It
//! holds what the script returned or the class it raised with its sentence. `stated` marks a row on
//! which the library's outcome differs from the script's, and `library` on that row holds the library's
//! outcome. A row's `top` names the entry below the scratch directory that its function takes as the
//! top.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{Seek, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use sha1::Sha1;
use sha2::{Digest, Sha256};

use super::{
    Kind, NESTING_BOUND, READ_BOUND, REGISTRY, bounded, check_entries, digests, entry, held_models,
    model_digests, model_files, opened_top, read_bounded, read_json, registry, runner, section,
};
use crate::genmc::refusal::Error;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;
use crate::text::Text;
use crate::tla_check::recorded_support::case_of;
use crate::tla_check::{self, Case, configuration};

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

/// `below` is `top` joined to the recorded relative path `path`, which holds names alone, so every entry
/// a row writes lies below `top`.
fn below(top: &Path, path: &str) -> PathBuf {
    let relative = Path::new(path);
    assert!(
        !path.is_empty()
            && relative
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
        "{path:?} is no path below the top"
    );
    top.join(relative)
}

/// `build` checks every entry of `tree` before it writes any, then creates the entries that name a
/// directory, a link or contents, and then applies the modes in reverse tree order. It panics where a
/// path holds a component other than a name, where a path other than a link's own equals or descends
/// from the path of a link of `tree`, and where a link carries a mode, so each write and each mode acts
/// on a path joined to `top` that passes through no link of `tree`.
fn build(top: &Path, tree: &[Value]) {
    let links: Vec<&str> = tree
        .iter()
        .map(object)
        .filter(|item| item.get("link").is_some())
        .map(|item| string(get(item, "path")))
        .collect();
    for item in tree.iter().map(object) {
        let name = string(get(item, "path"));
        below(top, name);
        let linked = item.get("link").is_some();
        assert!(
            !(linked && item.get("mode").is_some()),
            "the link {name:?} carries a mode"
        );
        assert!(
            !links.iter().any(|link| {
                Path::new(name).starts_with(Path::new(link)) && !(linked && name == *link)
            }),
            "{name:?} lies at or below a link of the tree"
        );
    }
    for item in tree.iter().map(object) {
        let name = string(get(item, "path"));
        let path = below(top, name);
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
                below(top, string(get(item, "path"))),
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
        assert!(
            depth <= NESTED_BUDGET,
            "{depth} nested levels pass the fixture's budget"
        );
        let mut nested = Vec::with_capacity(2 * depth);
        nested.resize(depth, b'[');
        nested.resize(2 * depth, b']');
        return nested;
    }
    repeated(string(get(item, "repeat"))).into_bytes()
}

/// The deepest `nested` entry a row may ask for, ten times the deepest recorded row.
const NESTED_BUDGET: usize = 1_000_000;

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
                below(top, string(get(item, "path"))),
                Permissions::from_mode(0o700),
            )
            .expect("the mode is cleared");
        }
    }
}

/// `MODES_BIND` is true when `File::open` fails on a newly created file of mode 0. Rows that set a mode
/// require it for their recorded results to apply.
static MODES_BIND: LazyLock<bool> = LazyLock::new(|| {
    let scratch = Scratch::new("judge-tlc");
    let path = scratch.0.join("closed");
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o000)
        .open(&path)
        .expect("the file of mode 0 is made");
    File::open(&path).is_err()
});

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
    let cases: Vec<Case> = cases.iter().map(case_of).collect();
    cases.iter().for_each(plain_base);
    cases
}

/// `plain_base` requires `case.base` to name a single path component relative to the row's source
/// folder.
fn plain_base(case: &Case) {
    assert_eq!(
        Path::new(&case.base).components().count(),
        1,
        "{:?}",
        case.base
    );
    below(Path::new(""), &case.base);
}

/// `source` writes the head's four `.cfg` texts into `folder` with each change applied: a file's text
/// replaced or added, a file removed, or a directory made in its place.
fn source(folder: &Path, changes: &[Value]) {
    let mut files: Vec<(String, String)> = object(get(&RECORDED.head, "configurations"))
        .iter()
        .map(|(name, text)| (name.to_string(), string(text).to_owned()))
        .collect();
    for change in changes.iter().map(object) {
        configuration_path(folder, string(get(change, "file")));
    }
    for (name, _) in object(get(&RECORDED.head, "configurations")).iter() {
        configuration_path(folder, &name.to_string());
    }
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
            .open(configuration_path(folder, &name))
            .expect("the configuration is made");
        file.write_all(text.as_bytes())
            .expect("the configuration is written");
    }
    for change in changes.iter().map(object) {
        if change.get("directory").is_some() {
            DirBuilder::new()
                .mode(0o700)
                .create(configuration_path(folder, string(get(change, "file"))))
                .expect("the directory is made");
        }
    }
}

fn configuration_path(folder: &Path, name: &str) -> PathBuf {
    assert_eq!(Path::new(name).components().count(), 1, "{name:?}");
    below(folder, name)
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

/// `topped` is the top the row's function takes: `scratch`, or the entry below it that the row's `top`
/// argument names.
fn topped(row: &Object, scratch: &Path) -> PathBuf {
    match object(get(row, "arguments")).get("top") {
        Some(name) => below(scratch, string(name)),
        None => scratch.to_path_buf(),
    }
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `call` builds the row's tree below `scratch`, then dispatches on the row's `function`. It checks the
/// digest `read_json` and `registry` return against the SHA-256 of the file read again, and each
/// `model_digests` digest against `model.bytes`; for `section`, it checks that the result points to the
/// named member of `declared`.
fn call(row: &Object, scratch: &Path, top: &Path) -> Result<Value, Error> {
    let arguments = object(get(row, "arguments"));
    assert!(
        arguments.get("top").is_none()
            || matches!(
                function(row),
                "read_json" | "registry" | "model_files" | "model_digests"
            ),
        "a row that writes its source files names no top"
    );
    assert!(
        tree(row).is_empty() || !matches!(function(row), "check_entries" | "entry"),
        "a row that writes its source files holds no tree"
    );
    build(scratch, tree(row));
    let read_again =
        |below: &Path| sha256(&fs::read(top.join(below)).expect("the file reads again"));
    match function(row) {
        "read_json" => {
            let below = Path::new(string(get(arguments, "path")));
            read_json(top, below).map(|(value, digest)| {
                assert_eq!(digest, read_again(below));
                value
            })
        }
        "registry" => registry(top).map(|(declared, digest)| {
            assert_eq!(digest, read_again(Path::new(REGISTRY)));
            Value::Object(declared)
        }),
        "model_files" => model_files(top).map(|paths| {
            let source_paths =
                crate::judges::files("tla_check").expect("the runner has a source set");
            let (models, sources) = paths.split_at(
                paths
                    .len()
                    .checked_sub(source_paths.len())
                    .expect("runner source suffix"),
            );
            let expected: Vec<_> = source_paths
                .iter()
                .map(|source| top.join("crates/kestrike-tools").join(source))
                .collect();
            assert_eq!(sources, expected);
            Value::Array(
                models
                    .iter()
                    .map(|path| {
                        let below = path.strip_prefix(top).expect("a model lies below the top");
                        Value::String(Text::from_os(below.as_os_str()))
                    })
                    .collect(),
            )
        }),
        "model_digests" => model_digests(top).map(|models| {
            let mut found = Object::new();
            for model in &models {
                assert_eq!(model.digest, sha256(&model.bytes));
                found.insert(model.name.clone(), text(&model.digest));
            }
            assert_eq!(found.len(), models.len(), "a model is listed twice");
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
            let edits = list(arguments, "cases");
            let case = if edits.is_empty() {
                array(get(&RECORDED.head, "cases"))
                    .iter()
                    .map(object)
                    .find(|case| string(get(case, "name")) == name)
                    .map(case_of)
            } else {
                case_list(edits).into_iter().find(|case| case.name == name)
            }
            .expect("the row's case stands");
            plain_base(&case);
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
/// `completion` and `sentence`; it maps `Error::Runtime` and `Error::Loop` to `Runtime` and `Error::Os` to `OSError`, each
/// with its text as the sentence.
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
        Err(Error::Os(error)) => ("OSError", error.to_string()),
        Err(Error::Key(words)) => ("KeyError", words),
        Err(Error::Value(words)) => ("ValueError", words),
        Err(Error::Type(words)) => ("TypeError", words),
        Err(Error::Runtime(words)) => ("Runtime", words),
        Err(Error::Loop(words)) => ("Runtime", words),
        Err(Error::Index(words)) => ("IndexError", words),
    };
    found.insert("raised", text(class));
    found.insert("sentence", text(&sentence));
    found
}

/// `recorded` copies the `returned`, `raised`, `code`, `completion` and `sentence` members of `result`
/// that are present; [`placed`] expands `<top>` in `sentence`.
fn recorded(result: &Object, top: &Path) -> Object {
    let mut copied = Object::new();
    for (key, value) in result.iter() {
        match key.to_str() {
            Some("returned" | "raised" | "code" | "completion") => {
                copied.insert(key.clone(), value.clone())
            }
            Some("sentence") => copied.insert(key.clone(), text(&placed(string(value), top))),
            _ => {}
        }
    }
    copied
}

/// `placed` writes each `'<top><rest>'` of `sentence` as `repr` writes the text of `top` followed by
/// `<rest>`, the form of a quoted file name, and then each other `<top>` as the text of `top`.
fn placed(sentence: &str, top: &Path) -> String {
    let shown = Text::from_os(top.as_os_str());
    let mut written = String::new();
    let mut rest = sentence;
    let bare = |piece: &str| piece.replace("<top>", &shown.to_string());
    while let Some(at) = rest.find("'<top>") {
        written.push_str(&bare(&rest[..at]));
        let after = &rest[at + "'<top>".len()..];
        let end = after.find('\'').expect("a quoted name closes");
        assert!(
            !after[..end].contains('\\'),
            "a quoted name's escapes stand in {sentence:?}"
        );
        let mut name = shown.clone();
        name.push_str(&after[..end]);
        written.push_str(&name.repr());
        rest = &after[end + 1..];
    }
    written.push_str(&bare(rest));
    written
}

fn sentence(result: &Object) -> &str {
    string(get(result, "sentence"))
}

fn raised(result: &Object) -> Option<&str> {
    result.get("raised").map(string)
}

fn lead(sentence: &str) -> &str {
    sentence
        .find(": ")
        .map_or(sentence, |at| &sentence[..at + 2])
}

/// `holds` requires `found` to equal `recorded(row, top)` on an unmarked row. On a marked row `found`
/// equals the row's `library` result, which differs from the script's, and a refusal of both keeps the
/// script's code and completion. The mark names the difference: `words` keeps the class and the lead
/// through the first `: `; `link` is a refusal that ends in ` is a symbolic link`; the script returns a
/// value on a `bound` row and on a `pattern` row, which the library refuses as `Runtime`; `class` is a
/// `StopIteration` or a pattern engine's `error` of the script that the library gives as `Runtime`; and
/// `repr` is a refusal of both.
fn holds(row: &Object, top: &Path, found: &Object) {
    let label = format!(
        "{} of {}, {}",
        function(row),
        test(row),
        string(get(row, "input"))
    );
    let script = recorded(row, top);
    let Some(mark) = row.get("stated").map(string) else {
        assert_eq!(found, &script, "{label}");
        return;
    };
    let library = recorded(object(get(row, "library")), top);
    assert_eq!(found, &library, "{label}");
    assert_ne!(script, library, "{label}");
    if raised(&script) == Some("Refusal") && raised(&library) == Some("Refusal") {
        assert_eq!(
            (script.get("code"), script.get("completion")),
            (library.get("code"), library.get("completion")),
            "{label}"
        );
    }
    let held = match mark {
        "words" => {
            raised(&script) == raised(&library)
                && lead(sentence(&script)) == lead(sentence(&library))
        }
        "link" => {
            raised(&library) == Some("Refusal")
                && sentence(&library).ends_with(" is a symbolic link")
        }
        "retired-runner" => matches!(function(row), "model_files" | "model_digests"),
        "bound" => script.get("returned").is_some(),
        "class" => {
            matches!(raised(&script), Some("StopIteration" | "error"))
                && raised(&library) == Some("Runtime")
        }
        "pattern" => script.get("returned").is_some() && raised(&library) == Some("Runtime"),
        "repr" => raised(&script) == Some("Refusal") && raised(&library) == Some("Refusal"),
        other => panic!("{label}: no difference is named {other}"),
    };
    assert!(held, "{label}: {mark}");
}

fn nesting_refusal(top: &Path) -> String {
    format!(
        "unreadable {}: {}, {NESTING_BOUND} levels",
        Text::from_os(top.join(REGISTRY).as_os_str()),
        json::DEPTH_REASON
    )
}

/// `replayed` calls each selected row's function in a scratch directory of its own, checks the result
/// with [`holds`] where [`MODES_BIND`] holds or the row's tree sets no mode, and returns the count of
/// rows called.
fn replayed(select: impl Fn(&Object) -> bool) -> usize {
    let mut count = 0;
    for row in RECORDED.rows.iter().filter(|row| select(row)) {
        let scratch = Scratch::new("judge-tlc");
        let top = topped(row, &scratch.0);
        let found = outcome(call(row, &scratch.0, &top));
        modes_cleared(&scratch.0, tree(row));
        let moded = tree(row).iter().map(object).any(|item| {
            item.get("mode").is_some()
                && !(function(row) == "model_files" && item.get("text").is_some())
        });
        if *MODES_BIND || !moded {
            holds(row, &top, &found);
        } else {
            eprintln!(
                "{} of {}: this process opens a file of mode 0, so the row's modes deny nothing",
                function(row),
                string(get(row, "input"))
            );
        }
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
    ("test_each_registry_control_is_refused_by_its_rule", 48),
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
    let mut tested = BTreeSet::new();
    for row in RECORDED.rows.iter().filter(|row| named(row)) {
        let name = string(get(object(get(row, "arguments")), "case"));
        assert!(tested.insert(name), "{name} is tested twice");
        assert_eq!(get(row, "returned"), get(cases, name), "{name}");
    }
    let listed: BTreeSet<&str> = array(get(&RECORDED.head, "cases"))
        .iter()
        .map(|case| string(get(object(case), "name")))
        .collect();
    assert_eq!(tested, listed);
}

#[test]
fn read_json_holds_its_composed_rows() {
    assert_eq!(replayed(composed(&["read_json"])), 31);
}

#[test]
fn registry_holds_its_composed_rows() {
    assert_eq!(replayed(composed(&["registry"])), 10);
}

#[test]
fn the_models_list_and_digests_hold_their_composed_rows() {
    assert_eq!(replayed(composed(&["model_files", "model_digests"])), 26);
}

#[test]
fn section_and_check_entries_hold_their_composed_rows() {
    assert_eq!(replayed(composed(&["section", "check_entries"])), 24);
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
    assert_eq!(listed + 31 + 10 + 26 + 24 + 5, RECORDED.rows.len());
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
    assert_eq!(
        read(size - 1),
        refusal(format!(
            "unreadable {}: larger than {} bytes",
            Text::from_os(scratch.0.join(REGISTRY).as_os_str()),
            size - 1
        ))
    );
    let models = Scratch::new("judge-tlc");
    build(
        &models.0,
        &[json::parse(r#"{"path": "tla/Model.tla", "text": "c\n"}"#).expect("an entry")],
    );
    assert_eq!(digests(&models.0, 2).map(|found| found.len()).ok(), Some(1));
    assert_eq!(
        outcome(digests(&models.0, 1).map(|_| Value::Null)),
        refusal("a committed model is unreadable: larger than 1 bytes".to_owned())
    );
}

#[test]
fn a_read_stops_one_byte_past_its_bound() {
    let scratch = Scratch::new("judge-tlc");
    let mut item = Object::new();
    item.insert("path", text("long"));
    item.insert("text", text("0123456789"));
    build(&scratch.0, &[Value::Object(item)]);
    let mut long = File::open(scratch.0.join("long")).expect("the file opens");
    assert_eq!(bounded(&long, 4, 0).expect("the file reads"), None);
    assert_eq!(long.stream_position().expect("the offset reads"), 5);
    let empty = File::open("/dev/null").expect("the empty source opens");
    assert_eq!(
        bounded(&empty, 4, 0).expect("the source reads"),
        Some(Vec::new())
    );
}

/// A status of `u64::MAX - 1` bytes asks a reservation of `usize::MAX` bytes, which fails, and `bounded`
/// returns the file's ten bytes.
#[test]
fn a_read_goes_on_where_the_reservation_fails() {
    let scratch = Scratch::new("judge-tlc");
    let mut item = Object::new();
    item.insert("path", text("long"));
    item.insert("text", text("0123456789"));
    build(&scratch.0, &[Value::Object(item)]);
    let long = File::open(scratch.0.join("long")).expect("the file opens");
    assert!(Vec::<u8>::new().try_reserve_exact(usize::MAX).is_err());
    assert_eq!(
        bounded(&long, u64::MAX - 1, u64::MAX - 1).expect("the file reads"),
        Some(b"0123456789".to_vec())
    );
}

/// The script reads 256 and 257 levels of nested arrays and refuses 994; `read_json` reads 256 levels
/// and refuses 257 and 994. `read_json` accepts objects nested 256 levels deep and refuses those nested
/// 257 levels deep.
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
        let found = outcome(read_json(&scratch.0, Path::new(REGISTRY)).map(|(value, _)| value));
        if depth <= NESTING_BOUND {
            assert_eq!(found, recorded(row, &scratch.0), "{input}");
        } else {
            assert_eq!(found, refusal(nesting_refusal(&scratch.0)), "{input}");
        }
    }
    for depth in [NESTING_BOUND, NESTING_BOUND + 1] {
        let scratch = Scratch::new("judge-tlc");
        let nested = format!("{}0{}", r#"{"a": "#.repeat(depth), "}".repeat(depth));
        let mut item = Object::new();
        item.insert("path", text(REGISTRY));
        item.insert("text", text(&nested));
        build(&scratch.0, &[Value::Object(item)]);
        let found = read_json(&scratch.0, Path::new(REGISTRY)).map(|(value, _)| value);
        if depth == NESTING_BOUND {
            assert_eq!(found.ok(), json::parse(&nested).ok(), "{depth}");
        } else {
            assert_eq!(
                outcome(found),
                refusal(nesting_refusal(&scratch.0)),
                "{depth}"
            );
        }
    }
}

/// `timed` returns the result of `read`, run on its own thread, where the call took under ten seconds.
/// The wait for the thread ends at sixty seconds, so a read that never returns fails the case.
fn timed<T: Send + 'static>(read: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let start = std::time::Instant::now();
        let found = read();
        sender.send((found, start.elapsed()))
    });
    let (found, took) = receiver
        .recv_timeout(std::time::Duration::from_secs(60))
        .expect("the read returns within sixty seconds");
    assert!(
        took < std::time::Duration::from_secs(10),
        "the read took {took:?}"
    );
    found
}

fn fifo(path: &Path) {
    let made = std::process::Command::new("/usr/bin/mkfifo")
        .args(["-m", "600"])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("mkfifo starts");
    assert!(made.success(), "{}", path.display());
}

#[test]
fn a_fifo_with_no_writer_is_refused_as_no_regular_file() {
    let scratch = Scratch::new("judge-tlc");
    build(
        &scratch.0,
        &[
            json::parse(r#"{"path": "verification/tlc", "directory": true}"#).expect("an entry"),
            json::parse(r#"{"path": "tla/check.py", "text": "c\n"}"#).expect("an entry"),
        ],
    );
    fifo(&scratch.0.join(REGISTRY));
    fifo(&scratch.0.join("tla/A.tla"));
    let top = scratch.0.clone();
    let registry_read =
        timed(move || outcome(read_json(&top, Path::new(REGISTRY)).map(|_| Value::Null)));
    let top = scratch.0.clone();
    let models_read = timed(move || outcome(model_digests(&top).map(|_| Value::Null)));
    assert_eq!(
        (registry_read, models_read),
        (
            refusal(format!(
                "unreadable {}: {REGISTRY} is no regular file",
                Text::from_os(scratch.0.join(REGISTRY).as_os_str())
            )),
            refusal("a committed model is unreadable: tla/A.tla is no regular file".to_owned()),
        )
    );
}

fn refusal(sentence: String) -> Object {
    let mut found = Object::new();
    found.insert("raised", text("Refusal"));
    found.insert("code", Value::Integer(Integer::from(2u64)));
    found.insert("completion", text("tool failure"));
    found.insert("sentence", text(&sentence));
    found
}

/// The link at `tla` names a target of 300 bytes, so a lookup that follows it fails with `ENAMETOOLONG`
/// regardless of process privileges, distinguishing a target lookup error from a refusal of `tla`
/// itself.
#[test]
fn a_link_at_tla_is_refused_before_its_target_is_read() {
    let scratch = Scratch::new("judge-tlc");
    let mut link = Object::new();
    link.insert("path", text("top/tla"));
    link.insert("link", text(&"x".repeat(300)));
    build(
        &scratch.0,
        &[
            json::parse(r#"{"path": "real/Model.tla", "text": "c\n"}"#).expect("an entry"),
            Value::Object(link),
        ],
    );
    let followed = fs::metadata(scratch.0.join("top/tla"))
        .expect_err("the case needs a scratch file system whose name limit is under 300 bytes");
    assert_eq!(
        followed.raw_os_error(),
        Some(libc::ENAMETOOLONG),
        "the case needs a scratch file system whose name limit is under 300 bytes"
    );
    assert_eq!(
        outcome(model_digests(&scratch.0.join("top")).map(|_| Value::Null)),
        refusal("a committed model is unreadable: tla is a symbolic link".to_owned())
    );
    fs::remove_file(scratch.0.join("top/tla")).expect("the link leaves");
    fs::rename(scratch.0.join("real"), scratch.0.join("top/tla")).expect("the folder moves");
    let named = model_digests(&scratch.0.join("top")).expect("the folder reads");
    assert_eq!(
        named
            .iter()
            .map(|model| model.name.to_string())
            .collect::<Vec<_>>(),
        ["Model.tla"]
    );
}

#[test]
fn the_models_come_from_the_folder_the_descriptor_holds() {
    let scratch = Scratch::new("judge-tlc");
    build(
        &scratch.0,
        &[
            json::parse(r#"{"path": "tla/check.py", "text": "first\n"}"#).expect("an entry"),
            json::parse(r#"{"path": "tla/A.tla", "text": "a\n"}"#).expect("an entry"),
            json::parse(r#"{"path": "other/check.py", "text": "second\n"}"#).expect("an entry"),
            json::parse(r#"{"path": "other/B.tla", "text": "b\n"}"#).expect("an entry"),
        ],
    );
    let held = File::open(scratch.0.join("tla")).expect("the folder opens");
    fs::rename(scratch.0.join("tla"), scratch.0.join("aside")).expect("the folder moves");
    fs::rename(scratch.0.join("other"), scratch.0.join("tla")).expect("the folder moves");
    let models = held_models(&scratch.0, &held, READ_BOUND).expect("the held folder reads");
    assert_eq!(
        models
            .iter()
            .map(|model| (model.name.to_string(), model.bytes.clone()))
            .collect::<Vec<_>>(),
        [("A.tla".to_owned(), b"a\n".to_vec())]
    );
}

#[test]
fn the_runner_s_errors_keep_their_classes() {
    let words = || Text::from("words");
    let cases = [
        (tla_check::Error::Refused(words()), "ValueError"),
        (tla_check::Error::Type(words()), "TypeError"),
        (tla_check::Error::Pattern(words()), "Runtime"),
    ];
    for (error, class) in cases {
        let mut expected = Object::new();
        expected.insert("raised", text(class));
        expected.insert("sentence", text("words"));
        assert_eq!(outcome(Err(runner(error))), expected, "{class}");
    }
    let missing = tla_check::Error::Os {
        path: PathBuf::from("/a/Lifecycle.cfg"),
        error: std::io::Error::from_raw_os_error(libc::ENOENT),
    };
    match runner(missing) {
        Error::Os(error) => {
            assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
            assert_eq!(
                error.to_string(),
                "[Errno 2] No such file or directory: '/a/Lifecycle.cfg'"
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_failed_read_names_no_path_and_an_empty_top_is_the_working_directory() {
    // The case holds on a host where address 0 lies in no mapping of the process.
    assert_eq!(
        outcome(read_json(Path::new("/proc/self"), Path::new("mem")).map(|(value, _)| value)),
        refusal("unreadable /proc/self/mem: [Errno 5] Input/output error".to_owned()),
        "the case needs a host whose read of /proc/self/mem at offset 0 fails with EIO"
    );
    let here = opened_top(Path::new("")).expect("the working directory opens");
    let dot = opened_top(Path::new(".")).expect("the working directory opens");
    let (here, dot) = (
        File::from(here).metadata().expect("its status reads"),
        File::from(dot).metadata().expect("its status reads"),
    );
    assert_eq!((here.dev(), here.ino()), (dot.dev(), dot.ino()));
}

#[test]
fn read_json_reads_the_path_it_is_given() {
    let scratch = Scratch::new("judge-tlc");
    build(
        &scratch.0,
        &[
            json::parse(r#"{"path": "verification/tlc/expected.json", "text": "{}"}"#)
                .expect("an entry"),
            json::parse(r#"{"path": "evidence/results.json", "text": "[1, 2]"}"#)
                .expect("an entry"),
        ],
    );
    let (value, digest) =
        read_json(&scratch.0, Path::new("evidence/results.json")).expect("the file reads");
    assert_eq!(
        (value, digest),
        (json::parse("[1, 2]").expect("a value"), sha256(b"[1, 2]"))
    );
    assert_eq!(
        outcome(read_json(&scratch.0, Path::new("evidence/absent.json")).map(|(value, _)| value)),
        refusal(placed(
            "unreadable <top>/evidence/absent.json: [Errno 2] No such file or directory: '<top>/evidence/absent.json'",
            &scratch.0
        ))
    );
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
    let script = "scripts/judge-tlc.py";
    assert!(
        fs::symlink_metadata(checkout().join(script)).is_err(),
        "{script} stands in the tree"
    );
    for name in &names {
        let content = fs::read_to_string(directory.join(name)).expect("a recorded document reads");
        let Ok(Value::Object(document)) = json::parse(&content) else {
            panic!("{name:?} is no JSON object");
        };
        let (first, head) = document.iter().next().expect("a document has members");
        assert_eq!(*first, "recorded", "{name:?}");
        let blob = string(get(object(get(object(head), "blobs")), script));
        assert!(
            blob.len() == 40 && blob.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "{name:?} {script}: {blob}"
        );
    }
}

/// The head's blobs name its embedded registry and `.cfg` texts, and its `command` is the recorder's
/// text.
#[test]
fn the_head_names_the_blobs_of_its_texts() {
    let head = &RECORDED.head;
    let blobs = object(get(head, "blobs"));
    assert_eq!(
        string(get(blobs, REGISTRY)),
        blob_id::<Sha1>(string(get(head, "registry")).as_bytes())
    );
    let configurations = object(get(head, "configurations"));
    assert_eq!(configurations.len(), 4);
    for (name, configuration) in configurations.iter() {
        assert_eq!(
            string(get(blobs, &format!("tla/{name}"))),
            blob_id::<Sha1>(string(configuration).as_bytes()),
            "{name}"
        );
    }
    let command = string(get(head, "command"));
    assert!(
        command.starts_with("\"\"\"Record the registry rows of scripts/judge-tlc.py.")
            && command.contains("\nrows = []\n"),
        "{}",
        &command[..command.len().min(80)]
    );
}

/// `MARKED` lists each marked row as `(function, input, mark)` in document order.
const MARKED: [(&str, &str, &str); 24] = [
    ("read_json", "deep nesting", "words"),
    ("read_json", "bytes that are no UTF-8", "words"),
    ("read_json", "a text that is no JSON", "words"),
    ("read_json", "a byte order mark", "words"),
    ("read_json", "trailing text", "words"),
    (
        "read_json",
        "CR LF line ends in a text that is no JSON",
        "words",
    ),
    (
        "read_json",
        "a repeated name that Unicode 13.0 leaves unassigned",
        "repr",
    ),
    ("read_json", "nesting at the interpreter's limit", "words"),
    (
        "read_json",
        "nesting one level past the module's bound",
        "bound",
    ),
    ("read_json", "nesting one level past the reader's", "words"),
    ("read_json", "a link at verification", "link"),
    ("read_json", "a link at tlc", "link"),
    ("read_json", "a link at the file's own name", "link"),
    ("registry", "a link at verification", "link"),
    ("registry", "a link at the file's own name", "link"),
    ("model_digests", "a link among the models", "link"),
    ("model_digests", "a tla that is a link", "link"),
    ("check_entries", "an outcome with no exit status", "class"),
    (
        "check_entries",
        "a setting's name that is pattern text",
        "class",
    ),
    ("entry", "a setting's name that is pattern text", "class"),
    (
        "check_entries",
        "a setting's name that is a pattern of another name",
        "pattern",
    ),
    (
        "check_entries",
        "an invariant outside the identifier class",
        "pattern",
    ),
    (
        "entry",
        "a setting's name that is a pattern of another name",
        "pattern",
    ),
    (
        "entry",
        "an invariant outside the identifier class",
        "pattern",
    ),
];

/// A mark added to another row or taken from one changes the rows [`holds`] compares with the
/// library's result, and fails here.
#[test]
fn the_marked_rows_are_the_stated_differences() {
    let marked: Vec<(&str, &str, &str)> = RECORDED
        .rows
        .iter()
        .filter_map(|row| {
            row.get("stated")
                .map(|mark| (function(row), string(get(row, "input")), string(mark)))
        })
        .collect();
    assert_eq!(
        marked
            .iter()
            .copied()
            .filter(|(_, _, mark)| *mark != "retired-runner")
            .collect::<Vec<_>>(),
        MARKED
    );
    assert_eq!(
        marked
            .iter()
            .filter(|(_, _, mark)| *mark == "retired-runner")
            .count(),
        21
    );
}

#[test]
fn a_path_below_the_top_holds_names_alone() {
    let scratch = Scratch::new("judge-tlc");
    build(
        &scratch.0,
        &[
            json::parse(r#"{"path": "outside.json", "text": "[]"}"#).expect("an entry"),
            json::parse(r#"{"path": "top/verification/tlc/expected.json", "text": "{}"}"#)
                .expect("an entry"),
        ],
    );
    let top = scratch.0.join("top");
    let outside = scratch.0.join("outside.json");
    let refused = [
        "",
        "..",
        "../outside.json",
        "verification/../../outside.json",
        "./verification/tlc/expected.json",
        outside.to_str().expect("the scratch path is UTF-8"),
    ];
    for below in refused {
        assert_eq!(
            outcome(read_json(&top, Path::new(below)).map(|(value, _)| value)),
            outcome(Err(Error::Value(format!(
                "{below} is no path below the top"
            )))),
            "{below:?}"
        );
    }
    assert_eq!(
        read_json(&top, Path::new(REGISTRY))
            .map(|(value, _)| value)
            .ok(),
        Some(Value::Object(Object::new()))
    );
}

fn linux_gated(package: &Path, root: &str) -> BTreeSet<String> {
    const GATE: &str = "#[cfg(target_os = \"linux\")]";
    let code = |line: &str| {
        let line = line.trim();
        line.split_once("//")
            .map_or(line, |(code, _)| code)
            .trim_end()
            .to_owned()
    };
    let mut lines = root.lines().map(code).filter(|line| !line.is_empty());
    let mut gated = BTreeSet::new();
    while let Some(line) = lines.next() {
        assert!(
            !line.contains("#[path") && !line.contains("cfg_attr"),
            "a module form the case does not resolve: {line}"
        );
        if line != GATE {
            assert!(
                !line.contains("target_os") && (!line.contains("#[cfg") || line.ends_with(")]")),
                "a platform gate the case does not resolve: {line}"
            );
            continue;
        }
        let item = loop {
            let next = lines.next().expect("an item follows the attribute");
            assert!(
                !next.contains("#[path") && !next.contains("cfg_attr") && !next.contains("#[cfg"),
                "a module form the case does not resolve: {next}"
            );
            if !next.starts_with("#[") {
                break next;
            }
        };
        let item = match item.strip_prefix("pub") {
            Some(rest) if rest.starts_with('(') => rest
                .split_once(") ")
                .map_or(rest.to_owned(), |(_, item)| item.to_owned()),
            Some(rest) => rest.trim_start().to_owned(),
            None => item,
        };
        if let Some(module) = item
            .strip_prefix("mod ")
            .and_then(|name| name.strip_suffix(';'))
        {
            let files = [
                format!("src/tla_check/{module}.rs"),
                format!("src/tla_check/{module}/mod.rs"),
            ];
            let found: Vec<_> = files
                .into_iter()
                .filter(|file| package.join(file).is_file())
                .collect();
            let [file] = <[String; 1]>::try_from(found)
                .unwrap_or_else(|found| panic!("the module {module} has one file: {found:?}"));
            assert!(gated.insert(file), "{module} is declared once");
        } else {
            assert!(
                item.starts_with("use "),
                "a gated item of another kind: {item}"
            );
        }
    }
    gated
}

#[test]
fn the_runner_digest_covers_each_module_the_runner_compiles_on_linux_alone() {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = fs::read_to_string(package.join("src/tla_check/mod.rs")).expect("the root reads");
    let gated = linux_gated(package, &root);
    for spread in [
        "#[cfg(\n    target_os = \"linux\"\n)]\nmod command;\n",
        "#[cfg(\n    unix\n)]\nmod command;\n",
        "#[cfg(all(unix, target_os = \"linux\"))]\nmod command;\n",
        "#![cfg(target_os = \"linux\")]\nmod command;\n",
    ] {
        let refused = std::panic::catch_unwind(|| linux_gated(package, spread));
        assert!(
            refused.is_err(),
            "a gate the case does not resolve: {spread}"
        );
    }
    let plain = "#[cfg(test)]\nmod made;\n#[cfg(target_os = \"linux\")]\nmod command;\n";
    let one = BTreeSet::from(["src/tla_check/command.rs".to_owned()]);
    assert_eq!(linux_gated(package, plain), one);
    assert_eq!(
        gated,
        BTreeSet::from([
            "src/tla_check/command.rs".to_owned(),
            "src/tla_check/run.rs".to_owned()
        ])
    );
    let hashed = crate::judges::files("tla_check").expect("the build enrolls the runner");
    let top = Path::new("/made-top");
    let bound = model_files(top).expect("the listing of an absent top is the runner sources");
    for module in &gated {
        assert!(hashed.contains(&module.as_str()), "{module} is hashed");
        let path = top.join("crates/kestrike-tools").join(module);
        assert!(bound.contains(&path), "the receipt binds {module}");
    }
}
