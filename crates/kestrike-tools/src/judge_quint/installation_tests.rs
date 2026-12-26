use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Write as _};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use sha1::Sha1;

use super::installation::{self, check_identity, trees, trees_by};
use super::models::{JUDGE, with_judge};
use crate::genmc::case::tests::socket_at;
use crate::genmc::refusal::Error;
use crate::install_digest::{DigestError, install_digest};
use crate::json::{self, Object, Value};
use crate::ownership::real_uid;
use crate::paths::tests::Scratch;
use crate::python::equal;
use crate::red_green::tree::blob_id;
use crate::text::Text;

const RECORDED: &str = include_str!("installation_recorded.json");

const RULES: [(&str, usize); 21] = [
    ("absent", 23),
    ("declaration", 10),
    ("declared", 6),
    ("install", 17),
    ("link", 2),
    ("match", 2),
    ("model", 1),
    ("models", 6),
    ("modules", 3),
    ("name", 1),
    ("number", 3),
    ("order", 17),
    ("pass", 5),
    ("read", 5),
    ("root", 5),
    ("special", 2),
    ("staged", 1),
    ("tool", 8),
    ("type", 10),
    ("unreadable", 3),
    ("walk", 1),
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
    let Some(held) = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<DigestError>())
    else {
        return error.raw_os_error();
    };
    let inner = match held {
        DigestError::Entry(entry) => entry.error(),
        DigestError::Walk { error, .. } => error,
        DigestError::NameNotUtf8 { .. } => panic!("{held} is held by no operating-system error"),
    };
    assert_eq!(error.kind(), inner.kind(), "{held}");
    inner.raw_os_error()
}

fn raised(error: &Error, scratch: Option<&Path>) -> Value {
    let spelled = |text: &str| {
        Value::String(Text::from(match scratch {
            Some(scratch) => {
                text.replace(&Text::from_os(scratch.as_os_str()).to_string(), "<scratch>")
            }
            None => text.to_owned(),
        }))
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

fn plain(name: &str) -> bool {
    !name.is_empty() && name.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

fn made(scratch: &Path, files: &Value) {
    let mut links: Vec<PathBuf> = Vec::new();
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in array(files).iter().map(object) {
        let name = string(get(entry, "path"));
        assert!(plain(name), "{name} is no relative path of plain names");
        let kind = string(get(entry, "kind"));
        assert!(
            kind != "link" || entry.get("mode").is_none(),
            "the link {name} carries a mode"
        );
        let mut path = scratch.join(name);
        if let Some(hex) = entry.get("name_hex") {
            let hex = string(hex);
            assert!(
                kind == "file"
                    && hex.len().is_multiple_of(2)
                    && hex.bytes().all(|byte| byte.is_ascii_hexdigit()),
                "{name}: {hex:?} names no file in hexadecimal pairs"
            );
            let bytes: Vec<u8> = (0..hex.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hex digits"))
                .collect();
            assert!(
                !bytes.is_empty()
                    && !bytes.contains(&b'/')
                    && !bytes.contains(&0)
                    && bytes != b"."
                    && bytes != b"..",
                "{hex:?} is no single plain name"
            );
            path.set_file_name(OsStr::from_bytes(&bytes));
        }
        let below = path.strip_prefix(scratch).expect("a path below scratch");
        assert!(
            !below.starts_with("verification"),
            "{name} stands where the registry is written"
        );
        assert!(
            paths.iter().all(|earlier| earlier != below)
                && links.iter().all(|link| !below.starts_with(link)),
            "{name} is made twice or stands below a recorded link"
        );
        paths.push(below.to_path_buf());
        match kind {
            "directory" => DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .expect("the directory is made"),
            "file" => created(&path)
                .write_all(string(get(entry, "text")).as_bytes())
                .expect("the file is written"),
            "link" => {
                symlink(string(get(entry, "target")), &path).expect("the link is made");
                links.push(
                    path.strip_prefix(scratch)
                        .expect("below scratch")
                        .to_path_buf(),
                );
            }
            "socket" => socket_at(&path),
            "nested" => {
                let depth = number(get(entry, "depth"));
                assert!(depth <= 1_000, "{name} nests {depth} levels");
                let deepest = nested(&path, depth);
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

fn nested(path: &Path, depth: u32) -> PathBuf {
    std::iter::once(path.to_path_buf())
        .chain(std::iter::repeat_n(
            PathBuf::from("d"),
            usize::try_from(depth).expect("a depth"),
        ))
        .collect()
}

/// `unnested` removes each nested chain from its file up, one directory at a time, so the scratch
/// directory's recursive removal holds one descriptor for each level that is left.
fn unnested(scratch: &Path, files: &Value) {
    for entry in array(files).iter().map(object) {
        if string(get(entry, "kind")) != "nested" {
            continue;
        }
        let mut deepest = nested(
            &scratch.join(string(get(entry, "path"))),
            number(get(entry, "depth")),
        );
        fs::remove_file(deepest.join("file")).expect("the nested file is removed");
        for _ in 0..number(get(entry, "depth")) {
            fs::remove_dir(&deepest).expect("the nested directory is removed");
            deepest.pop();
        }
    }
}

fn registered(scratch: &Path, text: &str) {
    let directory = scratch.join("verification/quint");
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&directory)
        .expect("the registry's directory is made");
    created(&directory.join("expected.json"))
        .write_all(text.as_bytes())
        .expect("the registry is written");
}

fn argument<'a>(arguments: &'a Object, key: &str) -> &'a str {
    let spelled = string(get(arguments, key));
    assert!(
        spelled.split('/').filter(|part| *part != ".").all(plain),
        "{key} {spelled} is no relative path of plain names and `.`"
    );
    spelled
}

fn bound_record(record: &Value) -> Value {
    let mut record = object(record).clone();
    if let Some(Value::Object(models)) = record.get("models") {
        let models = with_judge(models);
        record.insert("models", Value::Object(models));
    }
    Value::Object(record)
}

fn outcome(row: &Object) -> Value {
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
            let record = bound_record(get(row, "record"));
            match check_identity(registry, object(&record), listing) {
                Ok(()) => members(vec![("returned", Value::Null)]),
                Err(error) => raised(&error, None),
            }
        }
        "trees" => {
            let scratch = Scratch::new("judge-quint-installation");
            let scratch = scratch.0.as_path();
            let files = get(row, "files");
            made(scratch, files);
            if let Value::String(text) = get(row, "registry") {
                registered(scratch, text.to_str().expect("UTF-8"));
            }
            let arguments = object(get(row, "arguments"));
            let root = |key: &str| scratch.join(argument(arguments, key));
            let found = trees(scratch, &root("node"), &root("modules"));
            unnested(scratch, files);
            match found {
                Ok(()) => members(vec![("returned", integer_value(0))]),
                Err(error) => raised(&error, Some(scratch)),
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
    raised_of(&expected(row)).is_some_and(|raised| {
        string(get(raised, "class")) == "OSError"
            && get(raised, "errno") == &integer_value(libc::EACCES)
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
            if let Some(key) = recorded()[lead.len()..]
                .strip_prefix("KeyError(")
                .and_then(|key| key.strip_suffix(')'))
            {
                assert_eq!(tail, key, "{label}: the key the library names");
            }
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

fn replay(row: &Object) -> bool {
    let label = format!(
        "{} of {} ({}) on {}",
        string(get(row, "function")),
        string(get(row, "case")),
        string(get(row, "rule")),
        json::line(&Value::Object(row.clone()))
    );
    if real_uid() == 0 && needs_permissions(row) {
        eprintln!("{label}: skipped, since root reads a file of mode 0");
        return false;
    }
    let found = outcome(row);
    compared(difference(row), &found, &expected(row), &label);
    true
}

fn replayed(rule: &str) {
    let ran = ruled(rule).into_iter().filter(|row| replay(row)).count();
    assert!(ran > 0, "every row of the rule {rule} was skipped");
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
fn a_passing_record_without_the_judges_digest_or_with_another_is_refused() {
    let mut ran = 0;
    for row in ruled("pass") {
        if string(get(row, "function")) != "check_identity" {
            continue;
        }
        let Some(listing) = object(get(row, "models")).get("listing") else {
            continue;
        };
        let (registry, listing) = (object(get(row, "registry")), object(listing));
        let bound = bound_record(get(row, "record"));
        assert!(check_identity(registry, object(&bound), Ok(listing)).is_ok());
        let mut other = object(&bound).clone();
        let mut models = object(get(&other, "models")).clone();
        models.insert(JUDGE, Value::String("0".repeat(64).into()));
        other.insert("models", Value::Object(models));
        for record in [object(get(row, "record")), &other] {
            match check_identity(registry, record, Ok(listing)) {
                Err(Error::Refusal(refusal)) => assert_eq!(
                    refusal.reason(),
                    "the model, runner or replay source changed since the identity was taken"
                ),
                other => panic!("{other:?}"),
            }
        }
        ran += 1;
    }
    assert!(ran > 0, "no passing row of check_identity ran");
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
    let listed: Vec<&str> = RULES.iter().map(|(rule, _)| *rule).collect();
    assert_eq!(found, listed);
}

#[test]
fn each_listed_rule_has_its_count_of_rows_and_one_case_that_replays_them() {
    let source = include_str!("installation_tests.rs");
    assert!(!source.contains(concat!("#[", "ignore")));
    for (rule, count) in RULES {
        assert_eq!(ruled(rule).len(), count, "the rows of {rule}");
        let call = format!("\n    replayed({rule:?});\n");
        let at = source
            .find(&call)
            .unwrap_or_else(|| panic!("no case calls {call}"));
        let case = source[..at]
            .rfind("\n}\n")
            .expect("an item ahead of the case");
        assert!(
            source[case..at].starts_with("\n}\n\n#[test]\nfn "),
            "{call} stands in no case"
        );
        assert_eq!(
            source.matches(&call).count(),
            1,
            "the cases that call {call}"
        );
    }
}

#[test]
fn trees_digests_the_node_tree_then_the_modules_tree_each_once_behind_both_declarations() {
    let declared = |node: &str, modules: &str| {
        format!(r#"{{"node": {{"install": "{node}"}}, "quint": {{"install": "{modules}"}}}}"#)
    };
    let cases = [
        (r#"{"node": {"install": "n"}}"#.to_owned(), vec![]),
        (declared("other", "m"), vec!["node"]),
        (declared("n", "other"), vec!["node", "modules"]),
        (declared("n", "m"), vec!["node", "modules"]),
    ];
    for (registry, wanted) in cases {
        let scratch = Scratch::new("judge-quint-installation");
        let scratch = scratch.0.as_path();
        registered(scratch, &registry);
        let mut digested = Vec::new();
        let found = trees_by(
            scratch,
            &scratch.join("node/./"),
            &scratch.join("modules"),
            |root| {
                digested.push(root.to_path_buf());
                Ok(if root.ends_with("node") { "n" } else { "m" }.to_owned())
            },
        );
        let wanted: Vec<PathBuf> = wanted.iter().map(|name| scratch.join(name)).collect();
        assert_eq!(digested, wanted, "{registry}");
        assert_eq!(
            found.is_ok(),
            wanted.len() == 2 && registry.contains("\"m\""),
            "{registry}"
        );
    }
}

#[test]
fn a_failed_listing_comes_back_as_the_caller_gave_it_behind_every_earlier_check() {
    let passing = ruled("pass")[0];
    let registry = object(get(passing, "registry"));
    let record = object(get(passing, "record"));
    let failure = || Error::Os(io::Error::other("the listing's own failure"));
    match check_identity(registry, record, Err(failure())) {
        Err(Error::Os(error)) => {
            assert_eq!(error.kind(), io::ErrorKind::Other);
            assert_eq!(error.to_string(), "the listing's own failure");
        }
        other => panic!("{other:?}"),
    }
    let mut breached = record.clone();
    let quint = breached.get_mut("quint").expect("a quint member");
    let Value::Object(quint) = quint else {
        panic!("{quint:?} is no object");
    };
    quint.insert("apalache", Value::String(Text::from("0.61.0")));
    match check_identity(registry, &breached, Err(failure())) {
        Err(Error::Refusal(refusal)) => assert!(
            refusal
                .reason()
                .starts_with("quint launches Apalache '0.61.0'"),
            "{}",
            refusal.reason()
        ),
        other => panic!("{other:?}"),
    }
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
            "scripts/judge-rc11.py",
            "scripts/judge-verus.py",
            "verification/quint/expected.json"
        ]
    );
}

#[test]
fn the_recorded_blobs_of_the_scripts_are_the_blobs_in_the_tree() {
    let blobs = object(get(object(get(&DOCUMENT, "recorded")), "blobs"));
    for path in ["scripts/judge-rc11.py", "scripts/judge-verus.py"] {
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
        let empty = Text::new();
        let field = |key: &str| match entry.get(key) {
            Some(Value::String(text)) => text,
            Some(other) => panic!("{name}: {key} {other:?} is no text"),
            None => &empty,
        };
        assert!(
            field("integrity").starts_with(&Text::from("sha512-")),
            "{name}: {entry:?}"
        );
        assert!(
            ["https://registry.npmjs.org/", "file:quint.tgz"]
                .iter()
                .any(|prefix| field("resolved").starts_with(&Text::from(*prefix))),
            "{name}: {entry:?}"
        );
    }
}

/// The Quint release that [`FLAGGED`]'s overrides were decided on.
const QUINT: &str = "0.33.0";

/// A flagged package, the first release outside its advisories' ranges, and, where an override lifts
/// it there, the range that Quint [`QUINT`] declares for it.
type Flagged = (&'static str, &'static str, Option<&'static str>);

const FLAGGED: [Flagged; 3] = [
    ("adm-zip", "0.6.1", Some("^0.5.16")),
    ("tar", "8.0.2", Some("^7.5.13")),
    ("cross-spawn", "7.1.1", None),
];

/// `release` returns `Some([major, minor, patch])` for exactly three dot-separated ASCII
/// decimal fields that each fit in `u64` and carry no leading zero. Every other input yields
/// `None`.
fn release(version: &str) -> Option<[u64; 3]> {
    let number = |part: &str| {
        let digits = !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
        let plain = part == "0" || !part.starts_with('0');
        (digits && plain)
            .then(|| part.parse::<u64>().ok())
            .flatten()
    };
    let mut parts = version.split('.').map(number);
    let numbers = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(numbers)
}

fn stated(version: &str) -> [u64; 3] {
    release(version).unwrap_or_else(|| panic!("{version} is no major.minor.patch release"))
}

/// The package a lock entry installs: its `name`, which npm writes where the directory bears
/// another name, and otherwise the path behind the last `node_modules/`.
fn installed<'a>(path: &'a str, entry: &'a Object) -> &'a str {
    match entry.get("name") {
        Some(name) => string(name),
        None => path
            .rsplit_once("node_modules/")
            .map_or(path, |(_, name)| name),
    }
}

/// Refuses a flagged package with no locked copy, a copy below its floor, and a copy whose
/// `resolved` is another archive than its version's on the registry.
fn check_floors(packages: &Object) -> Result<(), String> {
    for (package, floor, _) in FLAGGED {
        let least = stated(floor);
        let archives = format!("https://registry.npmjs.org/{package}/-/{package}-");
        let mut found = false;
        for (path, entry) in packages.iter() {
            let path = path.to_str().expect("a UTF-8 path");
            let entry = object(entry);
            let from = match entry.get("resolved") {
                Some(Value::String(text)) => text.to_str().unwrap_or_default(),
                _ => "",
            };
            let copy = installed(path, entry) == package || from.starts_with(&archives);
            if path.is_empty() || !copy {
                continue;
            }
            found = true;
            let version = string(get(entry, "version"));
            let Some(held) = release(version) else {
                return Err(format!(
                    "{path}: {package} {version} is no major.minor.patch release"
                ));
            };
            if held < least {
                return Err(format!("{path}: {version}"));
            }
            let resolved = string(get(entry, "resolved"));
            if resolved != archive(package, version) {
                return Err(format!("{path}: {version} from {resolved}"));
            }
        }
        if !found {
            return Err(format!("no {package}"));
        }
    }
    Ok(())
}

fn archive(package: &str, version: &str) -> String {
    format!("https://registry.npmjs.org/{package}/-/{package}-{version}.tgz")
}

/// Refuses another Quint release than [`QUINT`], overrides other than `flagged`'s, a declared range
/// other than the row's, and a row whose range admits no release below the floor.
fn check_overrides(flagged: &[Flagged], manifest: &Object, quint: &Object) -> Result<(), String> {
    let version = string(get(quint, "version"));
    if version != QUINT {
        return Err(format!("Quint {version}"));
    }
    let lifted = || {
        flagged
            .iter()
            .filter_map(|(package, floor, range)| range.map(|range| (*package, *floor, range)))
    };
    let decided = lifted().map(|(package, floor, _)| (package, text_value(&format!("^{floor}"))));
    let decided = members(decided.collect());
    let none = members(Vec::new());
    let overrides = manifest.get("overrides").unwrap_or(&none);
    if !equal(overrides, &decided) {
        return Err(format!("overrides {}", json::line(overrides)));
    }
    for (package, floor, range) in lifted() {
        let declared = string(get(object(get(quint, "dependencies")), package));
        if declared != range {
            return Err(format!("Quint declares {package} {declared}"));
        }
        let base = range
            .strip_prefix('^')
            .unwrap_or_else(|| panic!("{package}: {range} is no caret range"));
        if stated(base) >= stated(floor) {
            return Err(format!("{package}: {range} needs no override"));
        }
    }
    Ok(())
}

fn text_value(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn locked_packages() -> Object {
    let lock = read_tree_json("verification/quint/package-lock.json");
    object(get(&lock, "packages")).clone()
}

fn locked_quint() -> Object {
    object(get(
        &locked_packages(),
        "node_modules/@informalsystems/quint",
    ))
    .clone()
}

#[test]
fn the_lockfile_holds_each_flagged_package_at_or_above_its_fixed_release() {
    assert_eq!(check_floors(&locked_packages()), Ok(()));
}

#[test]
fn a_locked_copy_below_its_floor_is_refused_at_its_path() {
    let entry = |package: &str, version: &str| {
        vec![
            ("version", text_value(version)),
            ("resolved", text_value(&archive(package, version))),
        ]
    };
    let named = |package: &str, version: &str| {
        let mut entry = entry(package, version);
        entry.push(("name", text_value(package)));
        entry
    };
    let nested = "node_modules/@informalsystems/quint/node_modules/tar";
    let relabeled = vec![
        ("version", text_value("8.1.12")),
        ("resolved", text_value(&archive("tar", "7.5.22"))),
    ];
    let relabeled_fault = format!("node_modules/tar: 8.1.12 from {}", archive("tar", "7.5.22"));
    let planted = [
        (
            "node_modules/adm-zip",
            entry("adm-zip", "0.5.18"),
            "node_modules/adm-zip: 0.5.18",
        ),
        (
            "node_modules/tar",
            entry("tar", "7.5.22"),
            "node_modules/tar: 7.5.22",
        ),
        (
            "node_modules/cross-spawn",
            entry("cross-spawn", "7.1.0"),
            "node_modules/cross-spawn: 7.1.0",
        ),
        (
            nested,
            entry("tar", "7.5.22"),
            "node_modules/@informalsystems/quint/node_modules/tar: 7.5.22",
        ),
        (
            "node_modules/unpack",
            named("tar", "7.5.22"),
            "node_modules/unpack: 7.5.22",
        ),
        ("node_modules/tar", relabeled, relabeled_fault.as_str()),
    ];
    for (path, entry, fault) in planted {
        let mut packages = locked_packages();
        packages.insert(path, members(entry));
        assert_eq!(check_floors(&packages), Err(fault.to_owned()));
    }

    let mut packages = locked_packages();
    packages.insert(nested, members(entry("tar", "10.0.0")));
    packages.insert(
        "node_modules/other/node_modules/tar",
        members(named("other", "1.0.0")),
    );
    assert_eq!(check_floors(&packages), Ok(()));
    packages.remove("node_modules/cross-spawn");
    assert_eq!(check_floors(&packages), Err("no cross-spawn".to_owned()));
}

#[test]
fn a_locked_copy_whose_name_states_another_package_is_held_by_its_archive() {
    let relabeled = |version: &str| {
        members(vec![
            ("name", text_value("other")),
            ("version", text_value(version)),
            ("resolved", text_value(&archive("tar", version))),
        ])
    };
    for path in ["node_modules/tar", "node_modules/unpack"] {
        let mut packages = locked_packages();
        packages.insert(path, relabeled("7.5.22"));
        let below = format!("{path}: 7.5.22");
        assert_eq!(check_floors(&packages), Err(below), "{path}");
        packages.insert(path, relabeled("10.0.0"));
        assert_eq!(check_floors(&packages), Ok(()), "{path}");
    }
}

#[test]
fn a_locked_version_with_a_prerelease_part_is_refused_by_package_and_version() {
    for version in [
        "8.0.2-beta.1",
        "8.0",
        "8.0.2.1",
        "8.0.+2",
        "v8.0.2",
        "",
        "8.00.2",
        "08.0.2",
    ] {
        let mut packages = locked_packages();
        let entry = vec![
            ("version", text_value(version)),
            ("resolved", text_value(&archive("tar", version))),
        ];
        packages.insert("node_modules/tar", members(entry));
        let refused = format!("node_modules/tar: tar {version} is no major.minor.patch release");
        assert_eq!(check_floors(&packages), Err(refused), "{version}");
    }
    assert_eq!(release("8.0.2"), Some([8, 0, 2]));
    assert_eq!(release("18446744073709551616.0.0"), None);
}

#[test]
fn each_override_stands_beside_the_range_the_locked_quint_declares() {
    let manifest = read_tree_json("verification/quint/package.json");
    assert_eq!(
        check_overrides(&FLAGGED, &manifest, &locked_quint()),
        Ok(())
    );
}

#[test]
fn an_override_outside_its_decision_is_refused() {
    let manifest = read_tree_json("verification/quint/package.json");
    let with_overrides = |pairs: Vec<(&str, &str)>| {
        let mut manifest = manifest.clone();
        let pairs = pairs
            .into_iter()
            .map(|(name, range)| (name, text_value(range)));
        manifest.insert("overrides", members(pairs.collect()));
        manifest
    };
    let with_tar = |range: &str| {
        let mut quint = locked_quint();
        let mut dependencies = object(get(&quint, "dependencies")).clone();
        dependencies.insert("tar", text_value(range));
        quint.insert("dependencies", Value::Object(dependencies));
        quint
    };
    let refused = |flagged: &[Flagged], manifest: &Object, quint: &Object, fault: &str| {
        let result = check_overrides(flagged, manifest, quint);
        assert_eq!(result, Err(fault.to_owned()));
    };
    let quint = locked_quint();

    let mut moved = quint.clone();
    moved.insert("version", text_value("0.34.0"));
    refused(&FLAGGED, &manifest, &moved, "Quint 0.34.0");

    let lowered = with_overrides(vec![("adm-zip", "^0.6.1"), ("tar", "^8.0.0")]);
    let fault = r#"overrides {"adm-zip": "^0.6.1", "tar": "^8.0.0"}"#;
    refused(&FLAGGED, &lowered, &quint, fault);
    refused(
        &FLAGGED,
        &manifest.without("overrides"),
        &quint,
        "overrides {}",
    );

    let fault = "Quint declares tar ^8.0.2";
    refused(&FLAGGED, &manifest, &with_tar("^8.0.2"), fault);

    let tar = |range| [FLAGGED[0], ("tar", "8.0.2", Some(range))];
    let fault = "tar: ^8.0.2 needs no override";
    refused(&tar("^8.0.2"), &manifest, &with_tar("^8.0.2"), fault);
    let admits_lower = check_overrides(&tar("^8.0.0"), &manifest, &with_tar("^8.0.0"));
    assert_eq!(admits_lower, Ok(()));

    let retired = [("tar", "8.0.2", None)];
    let bare = manifest.without("overrides");
    assert_eq!(check_overrides(&retired, &bare, &quint), Ok(()));
}

#[test]
fn installed_refuses_each_tool_tree_with_a_directory_it_cannot_list() {
    let scratch = Scratch::new("judge-quint-installed");
    let at = |name: &str| scratch.0.join(name);
    let tools = ["java", "node", "apalache", "quint"];
    let declared = tools.map(|tool| {
        fs::create_dir(at(tool)).expect("the tree is made");
        fs::write(at(tool).join("tool"), tool).expect("the tree's file is written");
        let found = install_digest(&at(tool)).expect("the tree digests");
        format!(r#""{tool}": {{"install": "{}"}}"#, found.sha256())
    });
    fs::create_dir_all(at("verification/quint")).expect("the registry's directory is made");
    let registry = format!("{{{}}}", declared.join(", "));
    fs::write(at("verification/quint/expected.json"), registry).expect("the registry is written");
    let roots = tools.map(at);
    let checked = || {
        let [java, node, apalache, quint] = &roots;
        let trees: [(&str, &Path); 4] = [
            ("java", java),
            ("node", node),
            ("apalache", apalache),
            ("quint", quint),
        ];
        installation::installed(&scratch.0, trees).map_err(|error| error.to_string())
    };
    assert_eq!(checked(), Ok(()));
    for (tool, root) in tools.iter().zip(&roots) {
        let closed = root.join("closed");
        fs::create_dir(&closed).expect("the directory is made");
        fs::write(closed.join("added"), "unread\n").expect("the added file is written");
        let before = install_digest(&closed).expect("the directory digests");
        fs::set_permissions(&closed, PermissionsExt::from_mode(0o311)).expect("the mode is set");
        let hidden = install_digest(&closed).expect("the closed directory digests");
        let refused = checked();
        fs::set_permissions(&closed, PermissionsExt::from_mode(0o700)).expect("the mode is set");
        assert_ne!(
            before, hidden,
            "{tool}: the digest leaves the added file out"
        );
        let refused = refused.expect_err("an unlisted directory");
        assert!(refused.contains("Permission denied"), "{tool}: {refused}");
        assert!(
            refused.contains(&format!("{tool}/closed")),
            "{tool}: {refused}"
        );
        fs::remove_dir_all(&closed).expect("the directory leaves");
    }
}
