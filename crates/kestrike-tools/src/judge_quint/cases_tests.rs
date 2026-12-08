use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use super::cases::{Reads, RunPaths, run_checks};
use super::run::{Run, shard_run};
use crate::genmc::refusal::Error;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::text::Text;

const RECORDED: &str = include_str!("cases_recorded.json");

/// Each pair gives a step label and its row count; `pass` counts rows that pass every step.
const STEPS: [(&str, usize); 9] = [
    ("1", 4),
    ("2", 19),
    ("3", 6),
    ("4", 11),
    ("5", 40),
    ("6", 22),
    ("7", 9),
    ("8", 25),
    ("pass", 30),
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

fn number(value: &Value) -> usize {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a small integer"),
        other => panic!("{other:?} is no integer"),
    }
}

fn text_value(text: impl Into<Text>) -> Value {
    Value::String(text.into())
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

fn step(row: &Object) -> String {
    match get(row, "step") {
        Value::Integer(step) => step.to_string(),
        other => string(other).to_owned(),
    }
}

fn changed(change: &str) -> &'static Object {
    rows()
        .find(|row| string(get(row, "change")) == change)
        .unwrap_or_else(|| panic!("no row holds the change {change}"))
}

/// The first and the last line of the script's function at which a row's call can end inside the
/// steps `run_checks` holds; a row that ends past the last line passes every step.
fn lines() -> (usize, usize) {
    match array(get(&DOCUMENT, "lines")) {
        [first, last] => (number(first), number(last)),
        other => panic!("{other:?} is no pair of lines"),
    }
}

fn filled(text: &str, scratch: &Path) -> String {
    text.replace(
        "<scratch>",
        scratch.to_str().expect("the scratch path is UTF-8"),
    )
}

fn filled_value(value: &Value, scratch: &Path) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace(
            &Text::from("<scratch>"),
            &Text::from_os(scratch.as_os_str()),
        )),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| filled_value(item, scratch))
                .collect(),
        ),
        Value::Object(members) => {
            let mut filled = Object::new();
            for (key, item) in members.iter() {
                filled.insert(key.clone(), filled_value(item, scratch));
            }
            Value::Object(filled)
        }
        other => other.clone(),
    }
}

fn plain(path: &Path) -> bool {
    path.components().next().is_some()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

fn created(path: &Path) -> File {
    File::options()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("two hexadecimal digits"))
        .collect()
}

/// `made` makes the row's entries below `scratch` in their order, each under a name that is free,
/// and returns the bytes of each file by its recorded path. An entry's path is a relative path of
/// plain names, and a link's target is such a path or lies below `scratch`.
fn made(scratch: &Path, files: &Value) -> BTreeMap<String, Vec<u8>> {
    let mut written = BTreeMap::new();
    for entry in array(files).iter().map(object) {
        let name = string(get(entry, "path"));
        assert!(
            plain(Path::new(name)),
            "{name} is no relative path of plain names"
        );
        let path = scratch.join(name);
        match string(get(entry, "kind")) {
            "directory" => DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .expect("the directory is made"),
            "file" => {
                let bytes = match entry.get("hex") {
                    Some(hex) => unhex(string(hex)),
                    None => filled(string(get(entry, "text")), scratch).into_bytes(),
                };
                crate::fixtures::fits(bytes.len()).expect("the soft RLIMIT_FSIZE admits the file");
                created(&path)
                    .write_all(&bytes)
                    .expect("the file is written");
                written.insert(name.to_owned(), bytes);
            }
            "link" => {
                let target = PathBuf::from(filled(string(get(entry, "target")), scratch));
                assert!(
                    plain(target.strip_prefix(scratch).unwrap_or(&target)),
                    "{} leaves the scratch directory",
                    target.display()
                );
                symlink(&target, &path).expect("the link is made");
            }
            other => panic!("no entry kind {other}"),
        }
    }
    written
}

fn run_of(shard: &Object) -> Run {
    let run = object(get(shard, "run"));
    let named = |key: &str| run.get(key).map(|value| Text::from(string(value)));
    let id = named("GITHUB_RUN_ID");
    let attempt = named("GITHUB_RUN_ATTEMPT");
    let host = named("QUINT_HOST_RUN");
    shard_run(id.as_ref(), attempt.as_ref(), host.as_ref()).expect("a recorded run")
}

/// `found` holds the `run_checks` result, `reads` holds the reads it recorded, and `written` maps
/// each `"file"` entry's path relative to `root` to the bytes `made` wrote before the checks.
struct Judged {
    found: Result<RunPaths, Error>,
    reads: Reads,
    written: BTreeMap<String, Vec<u8>>,
}

fn judged(row: &Object, cases: &[&str], root: &Path) -> Judged {
    let written = made(root, get(row, "files"));
    let (found, reads) = checked(row, cases, root);
    Judged {
        found,
        reads,
        written,
    }
}

/// `checked` calls `run_checks` on the row's registry, record, `cases`, shard, listing and working
/// directory, with the evidence directory `root/evidence`, and returns its result with the reads it
/// recorded.
fn checked(row: &Object, cases: &[&str], root: &Path) -> (Result<RunPaths, Error>, Reads) {
    let registry = filled_value(get(row, "registry"), root);
    let record = filled_value(get(row, "record"), root);
    let models = object(get(row, "models"));
    let listing = match models.get("listing") {
        Some(listing) => Ok(object(listing)),
        None => {
            assert_eq!(string(get(models, "failure")), "absent");
            Err(Error::Os(io::Error::from_raw_os_error(libc::ENOENT)))
        }
    };
    let run = match get(row, "shard") {
        Value::Null => None,
        shard => Some((number(get(object(shard), "index")), run_of(object(shard)))),
    };
    let shard = run.as_ref().map(|(index, run)| (*index, run));
    let directory = PathBuf::from(filled(string(get(row, "cwd")), root));
    let mut reads = Reads::new();
    let found = run_checks(
        (object(&registry), string(get(row, "registry_digest"))),
        &root.join("evidence"),
        object(&record),
        cases,
        shard,
        listing,
        &directory,
        &mut reads,
    );
    (found, reads)
}

fn raised(error: &Error) -> Value {
    let class = |name: &str, sentence: &str| {
        members(vec![
            ("class", text_value(name)),
            ("sentence", text_value(sentence)),
        ])
    };
    match error {
        Error::Refusal(refusal) => members(vec![
            ("class", text_value("Refusal")),
            (
                "code",
                Value::Integer(Integer::from(u64::from(refusal.code().exit()))),
            ),
            ("completion", text_value(refusal.completion())),
            ("sentence", text_value(refusal.reason())),
        ]),
        Error::Os(error) => members(vec![
            ("class", text_value("OSError")),
            (
                "errno",
                error.raw_os_error().map_or(Value::Null, |code| {
                    Value::Integer(Integer::from(u64::try_from(code).expect("an errno")))
                }),
            ),
            ("sentence", text_value(error.to_string())),
        ]),
        Error::Value(sentence) => class("ValueError", sentence),
        Error::Key(sentence) => class("KeyError", sentence),
        Error::Type(sentence) => class("TypeError", sentence),
        other => panic!("{other:?} is no class the checks raise"),
    }
}

fn passed(paths: &RunPaths) -> Value {
    members(vec![
        (
            "directory",
            text_value(Text::from_os(paths.directory().as_os_str())),
        ),
        ("output", text_value(paths.output().clone())),
        ("quint", text_value(paths.quint().clone())),
    ])
}

/// `reads_of` records, for each name of `names`, the SHA-256 of the bytes `written` holds for that
/// name in the evidence directory.
fn reads_of(names: &Value, written: &BTreeMap<String, Vec<u8>>) -> Reads {
    let mut reads = Reads::new();
    for name in array(names).iter().map(string) {
        let bytes = written
            .get(&format!("evidence/{name}"))
            .unwrap_or_else(|| panic!("the row writes no file evidence/{name}"));
        reads.record(Path::new(name), &hexdigest(bytes));
    }
    reads
}

fn difference(row: &Object) -> Option<&str> {
    match get(row, "difference") {
        Value::Null => None,
        said => Some(string(said)),
    }
}

fn library(row: &Object) -> Option<&Object> {
    match get(row, "library") {
        Value::Null => None,
        library => Some(object(library)),
    }
}

fn class(raised: &Object) -> &str {
    string(get(raised, "class"))
}

fn sentence(raised: &Object) -> &str {
    string(get(raised, "sentence"))
}

/// The part of a recorded sentence through its first colon and space, which a stated difference of
/// words leaves equal.
fn lead(sentence: &str) -> &str {
    let end = sentence.find(": ").expect("a sentence with a lead") + 2;
    &sentence[..end]
}

/// `compared` holds `found`, what `run_checks` raised, to `script`, what the row records. With no
/// stated difference the two are equal. Under `words` and `utf8` a refusal keeps its code,
/// completion and lead. When the recorded suffix starts with `[Errno `, `words` requires
/// `(os error {errno})` in the found suffix. `utf8` requires `utf-8` in the found suffix. Under
/// `words`, `OSError` must match both class and errno, `TypeError` must match class, and a recorded
/// `UnicodeEncodeError` requires a found `ValueError`. Under `attribute`, a recorded
/// `AttributeError` requires a found `TypeError`. Every other difference/class pairing panics.
fn compared(difference: Option<&str>, found: &Value, script: &Value, label: &str) {
    let (found, script) = (object(found), object(script));
    match (difference, class(script)) {
        (None, _) => assert_eq!(found, script, "{label}"),
        (Some("words" | "utf8"), "Refusal") => {
            for key in ["class", "code", "completion"] {
                assert_eq!(get(found, key), get(script, key), "{label}: {key}");
            }
            let recorded = sentence(script);
            let lead = lead(recorded);
            let words = sentence(found)
                .strip_prefix(lead)
                .unwrap_or_else(|| panic!("{label}: {} for {lead}", sentence(found)));
            assert!(!words.is_empty(), "{label}: no words behind {lead}");
            let errno = recorded[lead.len()..]
                .strip_prefix("[Errno ")
                .and_then(|rest| rest.split(']').next());
            if difference == Some("utf8") {
                assert!(words.contains("utf-8"), "{label}: {words}");
            } else if let Some(errno) = errno {
                let wanted = format!("(os error {errno})");
                assert!(words.contains(&wanted), "{label}: {words}");
            }
        }
        (Some("words"), "OSError") => {
            assert_eq!(class(found), "OSError", "{label}");
            assert_eq!(get(found, "errno"), get(script, "errno"), "{label}");
        }
        (Some("words"), "TypeError") => assert_eq!(class(found), "TypeError", "{label}"),
        (Some("words"), "UnicodeEncodeError") => {
            assert_eq!(class(found), "ValueError", "{label}");
        }
        (Some("attribute"), "AttributeError") => {
            assert_eq!(class(found), "TypeError", "{label}");
        }
        (difference, class) => panic!("{label}: {difference:?} of {class} is no stated difference"),
    }
}

fn replay(row: &Object) {
    let label = format!(
        "{} ({})",
        string(get(row, "change")),
        string(get(row, "case"))
    );
    let scratch = Scratch::new("judge-quint-cases");
    let root = scratch.0.as_path();
    let cases: Vec<&str> = array(get(row, "cases")).iter().map(string).collect();
    let Judged {
        found,
        reads,
        written,
    } = judged(row, &cases, root);
    let line = number(get(row, "line"));
    let (first, last) = lines();
    assert!(line >= first, "{label}: the script ends at line {line}");
    if let Some(library) = library(row) {
        let wanted = filled_value(get(library, "raised"), root);
        match found {
            Err(error) => assert_eq!(raised(&error), wanted, "{label}"),
            Ok(paths) => panic!("{label}: {paths:?} for the library's refusal"),
        }
        let wanted = reads_of(get(library, "reads"), &written);
        assert_eq!(reads, wanted, "{label}: the reads");
        return;
    }
    let wanted = reads_of(get(row, "reads"), &written);
    assert_eq!(reads, wanted, "{label}: the reads");
    match (found, line > last) {
        (Ok(paths), true) => {
            let wanted = filled_value(get(row, "passed"), root);
            assert_eq!(passed(&paths), wanted, "{label}");
        }
        (Err(error), false) => {
            let script = filled_value(get(row, "raised"), root);
            compared(difference(row), &raised(&error), &script, &label);
        }
        (found, _) => panic!("{label}: {found:?} where the script ends at line {line}"),
    }
}

fn replayed(step: &str) {
    let found: Vec<&Object> = rows().filter(|row| self::step(row) == step).collect();
    assert!(!found.is_empty(), "no row holds step {step}");
    for row in found {
        replay(row);
    }
}

#[test]
fn a_case_set_whose_lane_files_pass_returns_its_directory_output_and_quint_path() {
    replayed("pass");
}

#[test]
fn an_identity_record_off_the_registry_or_the_listing_ends_ahead_of_the_lane_files() {
    replayed("1");
}

#[test]
fn an_unreadable_command_or_an_exit_that_is_no_integer_is_a_tool_failure() {
    replayed("2");
}

#[test]
fn a_shard_whose_quint_entry_is_a_link_or_no_directory_is_a_tool_failure() {
    replayed("3");
}

#[test]
fn a_single_runs_quint_path_and_eighth_line_are_resolved_under_the_working_directory() {
    replayed("4");
}

#[test]
fn a_shard_record_of_another_shard_run_registry_or_producer_tree_is_a_tool_failure() {
    replayed("5");
}

#[test]
fn a_command_other_than_the_declared_one_is_a_tool_failure() {
    replayed("6");
}

#[test]
fn an_interrupted_run_is_incomplete_with_the_completion_timeout() {
    replayed("7");
}

#[test]
fn a_failed_exit_is_a_mismatch_where_the_runner_names_the_case_and_a_tool_failure_elsewhere() {
    replayed("8");
}

#[test]
fn every_row_holds_the_scripts_end_and_a_stated_difference_or_none() {
    let (first, last) = lines();
    for row in rows() {
        let label = json::line(&Value::Object(row.clone()));
        let line = number(get(row, "line"));
        assert!(line >= first, "{label}: the script ends at line {line}");
        let script = object(get(row, "raised"));
        assert_eq!(
            line > last,
            !matches!(get(row, "passed"), Value::Null),
            "{label}: a row past the last line holds the three paths"
        );
        let difference = difference(row);
        assert!(
            matches!(
                difference,
                None | Some("words" | "utf8" | "read" | "attribute")
            ),
            "{label}: {difference:?} is no stated difference"
        );
        assert_eq!(
            library(row).is_some(),
            difference == Some("read"),
            "{label}: a library result stands for a refusal of the readers alone"
        );
        if let Some(library) = library(row) {
            let raised = object(get(library, "raised"));
            assert_eq!(class(raised), "Refusal", "{label}");
            assert_ne!(raised, script, "{label}: the library's end is the script's");
        }
        assert_eq!(
            class(script) == "AttributeError",
            difference == Some("attribute"),
            "{label}"
        );
        assert_eq!(
            sentence(script).contains("codec can't decode"),
            difference == Some("utf8"),
            "{label}"
        );
        assert_eq!(
            step(row) == "pass",
            line > last && library(row).is_none(),
            "{label}: the rows of pass are those the script and the library both pass"
        );
    }
}

#[test]
fn each_listed_step_has_its_count_of_rows_and_one_case_that_replays_them() {
    let mut found: Vec<String> = rows().map(step).collect();
    found.sort_unstable();
    found.dedup();
    let listed: Vec<&str> = STEPS.iter().map(|(step, _)| *step).collect();
    assert_eq!(found, listed);
    let source = include_str!("cases_tests.rs");
    assert!(!source.contains(concat!("#[", "ignore")));
    for (listed, count) in STEPS {
        let held = rows().filter(|row| step(row) == listed).count();
        assert_eq!(held, count, "the rows of step {listed}");
        let call = format!("\n    replayed({listed:?});\n");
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
fn the_recorded_head_names_its_commit_release_command_program_and_blobs() {
    let (first, head) = DOCUMENT.iter().next().expect("a document has members");
    assert_eq!(*first, "recorded");
    let head = object(head);
    let keys: Vec<String> = head.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(keys, ["commit", "python", "command", "program", "blobs"]);
    let commit = string(get(head, "commit"));
    assert!(
        commit.len() == 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{commit}"
    );
    assert!(string(get(head, "python")).starts_with("3.9."));
    let command = string(get(head, "command"));
    assert!(
        command.starts_with("python3 -I -B -c \"$PROGRAM\" \"$PROGRAM\" ")
            && command.contains(commit),
        "{command}"
    );
    let blobs: Vec<String> = object(get(head, "blobs"))
        .iter()
        .map(|(path, _)| path.to_string())
        .collect();
    assert_eq!(
        blobs,
        ["scripts/judge-quint.py", "verification/quint/expected.json"]
    );
    let program = string(get(head, "program"));
    for path in &blobs {
        assert!(program.contains(path.as_str()), "the program loads {path}");
    }
}

#[test]
fn a_path_recorded_again_holds_the_later_reads_digest() {
    let (argv, exit) = (Path::new("quint.argv"), Path::new("quint.exit"));
    let mut reads = Reads::new();
    assert_eq!(reads.digest(argv), None);
    reads.record(argv, "first");
    assert_eq!(reads.digest(argv), Some("first"));
    assert_eq!(reads.digest(exit), None);
    reads.record(argv, "second");
    assert_eq!(reads.digest(argv), Some("second"));
    let mut once = Reads::new();
    once.record(argv, "second");
    assert_eq!(reads, once);
}

fn reason(found: &Result<RunPaths, Error>) -> &str {
    match found {
        Err(Error::Refusal(refusal)) => refusal.reason(),
        other => panic!("{other:?} is no refusal"),
    }
}

/// The row's command names `made-a` and then `made-c`. The same two names in the other order, and
/// with `made-a` repeated, pass. `judged` rejects `made-a` alone because the runner command differs
/// from the declared Quint argv.
#[test]
fn a_shards_cases_in_any_order_give_one_option_each_in_byte_order() {
    let row = changed("two cases in name order");
    for cases in [vec!["made-c", "made-a"], vec!["made-a", "made-c", "made-a"]] {
        let scratch = Scratch::new("judge-quint-cases");
        let found = judged(row, &cases, &scratch.0).found;
        assert!(found.is_ok(), "{cases:?}: {found:?}");
    }
    let scratch = Scratch::new("judge-quint-cases");
    let found = judged(row, &["made-a"], &scratch.0).found;
    assert_eq!(
        reason(&found),
        "the lane's runner command differs from its declared Quint argv"
    );
}

/// `oversized` makes the row's files below a fresh scratch directory, writes 65,536 digits `1` in
/// place of the lane file `name`, and returns what `run_checks` gives while the thread refuses each
/// allocation above `limit` bytes.
fn oversized(row: &Object, name: &str, limit: usize) -> Result<RunPaths, Error> {
    let scratch = Scratch::new("judge-quint-cases");
    let root = scratch.0.as_path();
    made(root, get(row, "files"));
    let path = root.join("evidence").join(name);
    fs::remove_file(&path).expect("the lane file is removed");
    crate::fixtures::fits(65_536).expect("the soft RLIMIT_FSIZE admits the file");
    created(&path)
        .write_all(&[b'1'; 65_536])
        .expect("the file is written");
    let cases: Vec<&str> = array(get(row, "cases")).iter().map(string).collect();
    crate::heap::limited(limit, || checked(row, &cases, root).0)
}

/// Under a thread limit of 16,384 bytes the reservation for a lane file of 65,536 bytes fails, and
/// `run_checks` returns that `Error::Os` of kind `OutOfMemory` with no system error code. With no
/// limit, `run_checks` reads the same file and reports its content as a tool failure.
#[test]
fn a_failed_reservation_for_a_lane_file_is_returned_unwrapped() {
    let passing = changed("a single run's evidence");
    let failed = changed("an exit of 1 and a null failure");
    let rows = [
        (passing, "quint.argv", "the lane's runner command differs"),
        (
            passing,
            "quint.exit",
            "the lane recorded no runner command or exit: ",
        ),
        (failed, "results.json", "unreadable "),
    ];
    for (row, name, lead) in rows {
        let limited = oversized(row, name, 16_384);
        assert!(
            matches!(&limited, Err(Error::Os(error))
                if error.kind() == io::ErrorKind::OutOfMemory && error.raw_os_error().is_none()),
            "{name}: {limited:?}"
        );
        let read = oversized(row, name, usize::MAX);
        assert!(reason(&read).starts_with(lead), "{name}: {read:?}");
    }
}

/// A NUL in the evidence directory's path fails the read of `quint.argv` with the reader's
/// `embedded null byte` error. `run_checks` prefixes the error with `the lane recorded no runner
/// command or exit: ` and leaves `reads` empty.
#[test]
fn a_nul_in_the_evidence_directory_is_the_tool_failure_of_the_lane_files() {
    let row = changed("a single run's evidence");
    let scratch = Scratch::new("judge-quint-cases");
    let registry = (
        object(get(row, "registry")),
        string(get(row, "registry_digest")),
    );
    let listing = object(get(object(get(row, "models")), "listing"));
    let record = filled_value(get(row, "record"), &scratch.0);
    let evidence = scratch.0.join("evi\0dence");
    let mut reads = Reads::new();
    let found = run_checks(
        registry,
        &evidence,
        object(&record),
        &[],
        None,
        Ok(listing),
        &scratch.0,
        &mut reads,
    );
    assert_eq!(
        reason(&found),
        "the lane recorded no runner command or exit: embedded null byte"
    );
    assert_eq!(reads, Reads::new());
}
