use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Write as _};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use sha1::Sha1;

use super::installation::{check_identity, trees};
use crate::genmc::case::tests::socket_at;
use crate::genmc::refusal::Error;
use crate::install_digest::DigestError;
use crate::json::{self, Object, Value};
use crate::ownership::real_uid;
use crate::paths::tests::Scratch;
use crate::python::equal;
use crate::red_green::tree::blob_id;
use crate::text::Text;

const RECORDED: &str = include_str!("installation_recorded.json");

const RULES: [&str; 21] = [
    "absent",
    "declaration",
    "declared",
    "install",
    "link",
    "match",
    "model",
    "models",
    "modules",
    "name",
    "number",
    "order",
    "pass",
    "read",
    "root",
    "special",
    "staged",
    "tool",
    "type",
    "unreadable",
    "walk",
];

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| match json::parse_unique(RECORDED) {
    Ok(Value::Object(document)) => document,
    other => panic!("the recorded document is no JSON object: {other:?}"),
});

fn get<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or_else(|| {
        panic!(
            "no member {key} in {}",
            json::line(&Value::Object(object.clone()))
        )
    })
}

fn string(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("{other:?} is no text"),
    }
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{other:?} is no object"),
    }
}

fn array(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("{other:?} is no array"),
    }
}

fn number(value: &Value) -> u32 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a small integer"),
        other => panic!("{other:?} is no integer"),
    }
}

fn integer_value(number: impl ToString) -> Value {
    Value::Integer(json::Integer::from_digits(false, &number.to_string()).expect("decimal digits"))
}

fn members(pairs: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in pairs {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn rows() -> impl Iterator<Item = &'static Object> {
    array(get(&DOCUMENT, "rows")).iter().map(object)
}

fn ruled(rule: &str) -> Vec<&'static Object> {
    let found: Vec<_> = rows()
        .filter(|row| string(get(row, "rule")) == rule)
        .collect();
    assert!(!found.is_empty(), "no row holds the rule {rule}");
    found
}

fn errno(error: &io::Error) -> Option<i32> {
    error
        .raw_os_error()
        .or_else(|| match error.get_ref()?.downcast_ref::<DigestError>()? {
            DigestError::Entry(entry) => entry.error().raw_os_error(),
            DigestError::Walk { error, .. } => error.raw_os_error(),
            DigestError::NameNotUtf8 { .. } => None,
        })
}

fn raised(error: &Error, scratch: &Path) -> Value {
    let spelled = |text: &str| {
        Value::String(Text::from(text.replace(
            scratch.to_str().expect("the scratch path is UTF-8"),
            "<scratch>",
        )))
    };
    let class = |name: &str, sentence: &str| {
        members(vec![
            ("class", Value::String(Text::from(name))),
            ("sentence", spelled(sentence)),
        ])
    };
    let raised = match error {
        Error::Refusal(refusal) => members(vec![
            ("class", Value::String(Text::from("Refusal"))),
            ("code", integer_value(refusal.code().exit())),
            (
                "completion",
                Value::String(Text::from(refusal.completion())),
            ),
            ("sentence", spelled(refusal.reason())),
        ]),
        Error::Os(error) => members(vec![
            ("class", Value::String(Text::from("OSError"))),
            ("sentence", spelled(&error.to_string())),
            ("errno", errno(error).map_or(Value::Null, integer_value)),
        ]),
        Error::Value(sentence) => class("ValueError", sentence),
        Error::Key(sentence) => class("KeyError", sentence),
        Error::Type(sentence) => class("TypeError", sentence),
        other => panic!("{other:?} is no class the checks raise"),
    };
    members(vec![("raised", raised)])
}

fn made(scratch: &Path, files: &Value) {
    for entry in array(files).iter().map(object) {
        let name = string(get(entry, "path"));
        assert!(
            name.split('/').all(|part| !matches!(part, "" | "." | "..")),
            "{name} is no relative path of plain names"
        );
        let mut path = scratch.join(name);
        if let Some(hex) = entry.get("name_hex") {
            let bytes: Vec<u8> = (0..string(hex).len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&string(hex)[at..at + 2], 16).expect("hex digits"))
                .collect();
            path.set_file_name(OsStr::from_bytes(&bytes));
        }
        match string(get(entry, "kind")) {
            "directory" => DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .expect("the directory is made"),
            "file" => created(&path)
                .write_all(string(get(entry, "text")).as_bytes())
                .expect("the file is written"),
            "link" => symlink(string(get(entry, "target")), &path).expect("the link is made"),
            "socket" => socket_at(&path),
            "nested" => {
                let depth = usize::try_from(number(get(entry, "depth"))).expect("a depth");
                let deepest: PathBuf = std::iter::once(path.clone())
                    .chain(std::iter::repeat_n(PathBuf::from("d"), depth))
                    .collect();
                DirBuilder::new()
                    .mode(0o700)
                    .recursive(true)
                    .create(&deepest)
                    .expect("the nested directories are made");
                created(&deepest.join("file"))
                    .write_all(b"x")
                    .expect("the file is written");
            }
            other => panic!("no entry kind {other}"),
        }
        if let Some(mode) = entry.get("mode") {
            fs::set_permissions(&path, fs::Permissions::from_mode(number(mode)))
                .expect("the mode is set");
        }
    }
}

fn created(path: &Path) -> File {
    File::options()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn outcome(row: &Object, scratch: &Path) -> Value {
    match string(get(row, "function")) {
        "check_identity" => {
            let models = object(get(row, "models"));
            let listing = match models.get("listing") {
                Some(listing) => Ok(object(listing)),
                None => match string(get(models, "failure")) {
                    "absent" => Err(Error::Os(io::Error::from_raw_os_error(libc::ENOENT))),
                    other => panic!("no listing failure {other}"),
                },
            };
            let registry = object(get(row, "registry"));
            match check_identity(registry, object(get(row, "record")), listing) {
                Ok(()) => members(vec![("returned", Value::Null)]),
                Err(error) => raised(&error, scratch),
            }
        }
        "trees" => {
            made(scratch, get(row, "files"));
            if let Value::String(text) = get(row, "registry") {
                let directory = scratch.join("verification/quint");
                DirBuilder::new()
                    .mode(0o700)
                    .recursive(true)
                    .create(&directory)
                    .expect("the registry's directory is made");
                created(&directory.join("expected.json"))
                    .write_all(text.to_str().expect("UTF-8").as_bytes())
                    .expect("the registry is written");
            }
            let arguments = object(get(row, "arguments"));
            let root = |key: &str| scratch.join(string(get(arguments, key)));
            match trees(scratch, &root("node"), &root("modules")) {
                Ok(()) => members(vec![("returned", integer_value(0))]),
                Err(error) => raised(&error, scratch),
            }
        }
        other => panic!("no function {other}"),
    }
}

fn expected(row: &Object) -> Value {
    match get(row, "library") {
        Value::Null => match (row.get("returned"), row.get("raised")) {
            (Some(value), None) => members(vec![("returned", value.clone())]),
            (None, Some(error)) => members(vec![("raised", error.clone())]),
            _ => panic!("a row holds returned or raised"),
        },
        library => library.clone(),
    }
}

fn raised_of(value: &Value) -> Option<&Object> {
    object(value).get("raised").map(object)
}

fn lead(sentence: &str) -> &str {
    let end = sentence.find(": ").expect("a sentence with a lead") + 2;
    &sentence[..end]
}

fn needs_permissions(row: &Object) -> bool {
    row.get("files").is_some_and(|files| {
        array(files)
            .iter()
            .any(|entry| object(entry).get("mode").is_some())
    })
}

fn difference(row: &Object) -> Option<&str> {
    match get(row, "difference") {
        Value::Null => None,
        said => Some(string(said)),
    }
}

fn quoted_path(sentence: &str) -> Option<&str> {
    let (_, path) = sentence.rsplit_once(": '")?;
    path.strip_suffix('\'')
}

fn compared(difference: Option<&str>, found: &Value, wanted: &Value, label: &str) {
    let Some(difference) = difference else {
        assert_eq!(found, wanted, "{label}");
        return;
    };
    let found = raised_of(found).unwrap_or_else(|| panic!("{label}: {found:?} is no error"));
    let wanted = raised_of(wanted).expect("a row with a difference records an error");
    let class = |raised: &Object| string(get(raised, "class")).to_owned();
    let sentence = string(get(found, "sentence"));
    let recorded = || string(get(wanted, "sentence"));
    match (difference, class(wanted).as_str()) {
        ("words", "Refusal") => {
            assert_eq!(class(found), "Refusal", "{label}");
            for key in ["code", "completion"] {
                assert_eq!(get(found, key), get(wanted, key), "{label}: {key}");
            }
            let lead = lead(recorded());
            assert!(
                sentence.starts_with(lead) && sentence.len() > lead.len(),
                "{label}: {sentence}"
            );
            let tail = &sentence[lead.len()..];
            assert!(
                !tail.starts_with('\'') || recorded().contains(tail),
                "{label}: the key {tail} stands in no part of {}",
                recorded()
            );
        }
        ("words", "OSError") => {
            assert_eq!(class(found), "OSError", "{label}");
            assert_eq!(get(found, "errno"), get(wanted, "errno"), "{label}");
            let path = quoted_path(recorded()).expect("an error that names its path");
            assert!(
                sentence.contains(path),
                "{label}: {sentence} names no {path}"
            );
        }
        ("words", wanted @ ("TypeError" | "ValueError")) => {
            assert_eq!(class(found), wanted, "{label}");
        }
        ("attribute", "AttributeError") => assert_eq!(class(found), "TypeError", "{label}"),
        ("listing" | "special" | "walk", "OSError") => {
            assert_eq!(class(found), "OSError", "{label}");
            assert_eq!(get(found, "errno"), get(wanted, "errno"), "{label}");
        }
        (difference, class) => panic!("{label}: {difference} of {class} is no stated difference"),
    }
}

fn replay(row: &Object) {
    let label = format!(
        "{} of {} ({}) on {}",
        string(get(row, "function")),
        string(get(row, "case")),
        string(get(row, "rule")),
        json::line(&Value::Object(row.clone()))
    );
    if real_uid() == 0 && needs_permissions(row) {
        eprintln!("{label}: skipped, since root reads a file of mode 0");
        return;
    }
    let scratch = Scratch::new("judge-quint-installation");
    let found = outcome(row, &scratch.0);
    compared(difference(row), &found, &expected(row), &label);
}

fn replayed(rule: &str) {
    for row in ruled(rule) {
        replay(row);
    }
}

#[test]
fn each_tool_other_than_the_declared_one_is_drift() {
    replayed("tool");
}

#[test]
fn a_model_changed_since_the_identity_is_drift() {
    replayed("model");
}

#[test]
fn staged_trees_other_than_the_declared_ones_are_refused() {
    replayed("staged");
}

#[test]
fn a_registry_without_an_object_install_declaration_is_refused_by_trees() {
    replayed("declaration");
}

#[test]
fn a_record_that_matches_the_registry_passes() {
    replayed("pass");
}

#[test]
fn an_absent_tool_reads_as_an_empty_object_and_an_absent_subscript_is_a_key_error() {
    replayed("absent");
}

#[test]
fn a_value_of_another_type_is_a_type_error() {
    replayed("type");
}

#[test]
fn an_install_that_python_reads_as_false_has_no_digest() {
    replayed("install");
}

#[test]
fn a_declared_value_compares_by_python_equality_and_is_written_by_str() {
    replayed("declared");
}

#[test]
fn the_record_models_are_held_to_the_callers_listing() {
    replayed("models");
}

#[test]
fn the_first_of_two_breaches_ends_the_check() {
    replayed("order");
}

#[test]
fn trees_that_match_the_declared_digests_pass() {
    replayed("match");
}

#[test]
fn the_modules_tree_is_digested_behind_a_passing_node_tree() {
    replayed("modules");
}

#[test]
fn a_declared_digest_of_another_type_is_written_by_str() {
    replayed("number");
}

#[test]
fn an_unreadable_registry_is_a_tool_failure_whose_exit_is_2() {
    replayed("read");
}

#[test]
fn an_unreadable_tree_is_an_operating_system_error() {
    replayed("unreadable");
}

#[test]
fn a_link_below_a_root_is_digested_as_a_link() {
    replayed("link");
}

#[test]
fn a_name_outside_utf8_is_a_value_error() {
    replayed("name");
}

#[test]
fn a_special_file_in_a_tree_is_an_operating_system_error() {
    replayed("special");
}

#[test]
fn a_root_that_is_no_directory_digests_as_the_empty_tree() {
    replayed("root");
}

#[test]
fn a_tree_nested_past_the_walk_depth_is_an_operating_system_error() {
    replayed("walk");
}

#[test]
fn every_row_holds_one_result_and_a_stated_difference_or_none() {
    for row in rows() {
        let label = json::line(&Value::Object(row.clone()));
        assert!(
            row.get("returned").is_some() != row.get("raised").is_some(),
            "{label}: a row holds the script's result once"
        );
        let difference = difference(row);
        assert!(
            matches!(
                difference,
                None | Some("words" | "attribute" | "listing" | "special" | "walk")
            ),
            "{label}: {difference:?} is no stated difference"
        );
        assert_eq!(
            !matches!(get(row, "library"), Value::Null),
            matches!(difference, Some("special" | "walk")),
            "{label}: a library result stands for a special file and a walk past its depth alone"
        );
    }
}

#[test]
fn the_rows_hold_exactly_the_listed_rules() {
    let mut found: Vec<&str> = rows().map(|row| string(get(row, "rule"))).collect();
    found.sort_unstable();
    found.dedup();
    assert_eq!(found, RULES);
}

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_recorded_head_names_its_commit_release_command_and_blobs() {
    let head = object(get(&DOCUMENT, "recorded"));
    let keys: Vec<String> = head.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(keys, ["commit", "python", "command", "blobs"]);
    let commit = string(get(head, "commit"));
    assert!(
        commit.len() == 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{commit}"
    );
    assert!(string(get(head, "python")).starts_with("3.9."));
    assert!(string(get(head, "command")).starts_with("python3 -I -B "));
    let blobs: Vec<String> = object(get(head, "blobs"))
        .iter()
        .map(|(path, _)| path.to_string())
        .collect();
    assert_eq!(
        blobs,
        [
            "scripts/judge-quint.py",
            "scripts/judge-verus.py",
            "verification/quint/expected.json"
        ]
    );
}

#[test]
fn the_recorded_blobs_of_the_scripts_are_the_blobs_in_the_tree() {
    let blobs = object(get(object(get(&DOCUMENT, "recorded")), "blobs"));
    for path in ["scripts/judge-quint.py", "scripts/judge-verus.py"] {
        let script = match fs::read(top().join(path)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => panic!("{path}: {error}"),
        };
        assert_eq!(string(get(blobs, path)), blob_id::<Sha1>(&script), "{path}");
    }
}

fn read_tree_json(below: &str) -> Object {
    let text =
        fs::read_to_string(top().join(below)).unwrap_or_else(|error| panic!("{below}: {error}"));
    match json::parse(&text) {
        Ok(Value::Object(object)) => object,
        other => panic!("{below} is no JSON object: {other:?}"),
    }
}

#[test]
fn the_lockfile_pins_every_dependency_and_quint_to_the_declared_archive() {
    let manifest = read_tree_json("verification/quint/package.json");
    let lock = read_tree_json("verification/quint/package-lock.json");
    let registry = read_tree_json("verification/quint/expected.json");
    let dependencies = get(&manifest, "dependencies");
    let archive = || Value::String(Text::from("file:quint.tgz"));
    assert!(equal(
        dependencies,
        &members(vec![("@informalsystems/quint", archive())])
    ));
    let packages = object(get(&lock, "packages"));
    assert!(equal(
        get(object(get(packages, "")), "dependencies"),
        dependencies
    ));
    let quint = object(get(packages, "node_modules/@informalsystems/quint"));
    assert!(equal(
        get(quint, "version"),
        get(object(get(&registry, "quint")), "version")
    ));
    assert!(equal(get(quint, "resolved"), &archive()));
    for (name, entry) in packages.iter().filter(|(name, _)| !name.is_empty()) {
        let entry = object(entry);
        let field = |key: &str| entry.get(key).map_or("", string);
        assert!(
            field("integrity").starts_with("sha512-"),
            "{name}: {entry:?}"
        );
        assert!(
            ["https://registry.npmjs.org/", "file:quint.tgz"]
                .iter()
                .any(|prefix| field("resolved").starts_with(prefix)),
            "{name}: {entry:?}"
        );
    }
}
