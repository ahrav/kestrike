use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use super::cases::{Outcomes, Reads, RunPaths, judge_cases, lane_checks, pin_of};
use super::models::with_judge;
use super::registry::Pinned;
use super::result::RunnerView;
use super::run::{Run, shard_run};
use crate::genmc::refusal::Error;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::quint_check::{Case, CaseFields, Command, Expected};
use crate::text::Text;

const RECORDED: &str = include_str!("cases_recorded.json");

const RESULTS: &str = include_str!("cases_results_recorded.json");

/// Each pair gives a step label and its row count; `pass` counts rows that pass every step.
const STEPS: [(&str, usize); 9] = [
    ("1", 4),
    ("2", 19),
    ("3", 6),
    ("4", 11),
    ("5", 40),
    ("6", 25),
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
/// steps the table holds; a row that ends past the last line passes every step.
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

fn bound_record(record: Value) -> Value {
    match record {
        Value::Object(mut record) => {
            if let Some(Value::Object(models)) = record.get("models") {
                let models = with_judge(models);
                record.insert("models", Value::Object(models));
            }
            Value::Object(record)
        }
        other => other,
    }
}

fn run_of(shard: &Object) -> Run {
    let run = object(get(shard, "run"));
    let named = |key: &str| run.get(key).map(|value| Text::from(string(value)));
    let id = named("GITHUB_RUN_ID");
    let attempt = named("GITHUB_RUN_ATTEMPT");
    let host = named("QUINT_HOST_RUN");
    shard_run(id.as_ref(), attempt.as_ref(), host.as_ref()).expect("a recorded run")
}

/// `found` holds the result of [`checked`], `reads` holds the reads it recorded, and `written` maps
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

/// `checked` judges the row's lane files and its runner's exit on the row's registry, record,
/// `cases`, shard, listing and working directory, with the evidence directory `root/evidence`,
/// and returns the result with the reads the judgment recorded. A run whose lane files
/// [`lane_checks`] passes with the runner's exit 0 passes every step of the table, with the
/// paths `lane_checks` returns. A run of another exit is judged by [`judge_cases`], the one
/// judgment of an exit, with `cases` as type checks of the recorded runner and the revision of
/// the recorded results as the judged one: it ends as a refusal, whose reads are that
/// judgment's own.
fn checked(row: &Object, cases: &[&str], root: &Path) -> (Result<RunPaths, Error>, Reads) {
    let registry = filled_value(get(row, "registry"), root);
    let record = bound_record(filled_value(get(row, "record"), root));
    let models = object(get(row, "models"));
    let listing = || match models.get("listing") {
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
    let registry = (object(&registry), string(get(row, "registry_digest")));
    let evidence = root.join("evidence");
    let mut reads = Reads::new();
    let lane = lane_checks(
        registry,
        &evidence,
        object(&record),
        cases,
        shard,
        listing(),
        &directory,
        &mut reads,
    );
    let found = match lane {
        Err(error) => Err(error),
        Ok((paths, exit)) if exit == Integer::from(0u64) => Ok(paths),
        Ok(_) => {
            let set: Vec<Case> = cases.iter().map(|name| typecheck(name)).collect();
            let set: Vec<&Case> = set.iter().collect();
            reads = Reads::new();
            let ended = judge_cases(
                &Made,
                registry,
                &evidence,
                object(&record),
                Some(&Text::from(JUDGED)),
                &set,
                Pinned::Unchecked,
                shard,
                listing(),
                &directory,
                &mut reads,
            );
            Err(ended.expect_err("a run of another exit than 0 ends as a refusal"))
        }
    };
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

/// `compared` holds `found`, what the judgment raised, to `script`, what the row records. With no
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
    // The judgment holds an interrupted run to the judged revision by its results, so it reads
    // them where they stand; the script's function ended such a run ahead of that read.
    let mut read = array(get(row, "reads")).to_vec();
    if step(row) == "7" && written.contains_key("evidence/results.json") {
        read.push(text_value("results.json"));
    }
    let wanted = reads_of(&Value::Array(read), &written);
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
fn a_single_runs_quint_path_and_ninth_line_are_resolved_under_the_working_directory() {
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
/// place of the lane file `name`, and returns what [`checked`] gives while the thread refuses each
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
/// the judgment returns that `Error::Os` of kind `OutOfMemory` with no system error code. With no
/// limit, it reads the same file and reports its content as a tool failure.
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
/// `embedded null byte` error. `lane_checks` prefixes the error with `the lane recorded no runner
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
    let record = bound_record(filled_value(get(row, "record"), &scratch.0));
    let evidence = scratch.0.join("evi\0dence");
    let mut reads = Reads::new();
    let found = lane_checks(
        registry,
        &evidence,
        object(&record),
        &[],
        None,
        Ok(listing),
        &scratch.0,
        &mut reads,
    )
    .map(|(paths, _)| paths);
    assert_eq!(
        reason(&found),
        "the lane recorded no runner command or exit: embedded null byte"
    );
    assert_eq!(reads, Reads::new());
}

/// The script's lines at which a row of each step of the results record ends.
const RESULT_STEPS: [(&str, usize, usize, usize); 12] = [
    ("1", 678, 678, 3),
    ("2", 680, 680, 5),
    ("3", 682, 682, 8),
    ("4", 684, 684, 10),
    ("5", 686, 686, 3),
    ("6", 688, 688, 4),
    ("7", 690, 690, 4),
    ("8", 691, 692, 7),
    ("9", 694, 694, 3),
    ("10", 695, 698, 15),
    ("11", 699, 702, 8),
    ("pass", 0, 0, 16),
];

static RESULTS_DOCUMENT: LazyLock<Object> = LazyLock::new(|| match json::parse_unique(RESULTS) {
    Ok(Value::Object(document)) => document,
    other => panic!("the recorded document is no JSON object: {other:?}"),
});

fn result_rows() -> impl Iterator<Item = &'static Object> {
    array(get(&RESULTS_DOCUMENT, "rows")).iter().map(object)
}

fn runner() -> &'static Object {
    object(get(&RESULTS_DOCUMENT, "runner"))
}

/// The runner the recorder handed the script: each case typechecks one model, and a log other than
/// the recorded one is the runner's refusal.
struct Made;

impl RunnerView for Made {
    fn command(
        &self,
        _case: &Case,
        quint: &Path,
        directory: &Path,
        _port: Option<u16>,
    ) -> Result<Vec<Text>, Error> {
        let model = directory.join(string(get(runner(), "model_name")));
        Ok(vec![
            Text::from_os(quint.as_os_str()),
            Text::from("typecheck"),
            Text::from_os(model.as_os_str()),
        ])
    }

    fn inputs(&self, _case: &Case) -> Result<Vec<(String, String)>, Error> {
        Ok(vec![(
            string(get(runner(), "model_name")).to_owned(),
            string(get(runner(), "model")).to_owned(),
        )])
    }

    fn judge(&self, case: &Case, log: &str, _returncode: &Integer) -> Result<Object, Error> {
        if log == string(get(runner(), "log")) {
            return Ok(Object::new());
        }
        let refusal = string(get(runner(), "refusal"));
        Err(Error::Runtime(
            refusal.replace("<name>", &case.fields().name),
        ))
    }

    fn constants(&self, _case: &Case) -> Result<Object, Error> {
        Ok(object(get(runner(), "constants")).clone())
    }

    fn replays(&self, _case: &Case) -> Result<bool, Error> {
        Ok(false)
    }

    fn replay_traces(&self) -> u64 {
        0
    }

    fn replay_actions(&self) -> Result<Vec<String>, Error> {
        Ok(Vec::new())
    }

    fn samples(&self) -> String {
        "0".to_owned()
    }

    fn witnesses(&self) -> Result<Vec<String>, Error> {
        Ok(Vec::new())
    }
}

fn typecheck(name: &str) -> Case {
    let mut fields = CaseFields::new(name);
    fields.command = Command::Typecheck;
    Case::try_from(fields).expect("a typecheck case validates")
}

fn flag(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        other => panic!("{other:?} is no boolean"),
    }
}

struct Set {
    found: Result<Outcomes, Error>,
    reads: Reads,
    written: BTreeMap<String, Vec<u8>>,
}

/// `judged_set` makes the row's files below `root` and calls `judge_cases` on the row's registry,
/// record, revision, cases in the row's order, pin mode, shard, listing and working directory.
fn judged_set(row: &Object, root: &Path) -> Set {
    let written = made(root, get(row, "files"));
    let registry = filled_value(get(row, "registry"), root);
    let record = bound_record(filled_value(get(row, "record"), root));
    let listing = object(get(object(get(row, "models")), "listing"));
    let cases: Vec<Case> = array(get(row, "cases"))
        .iter()
        .map(|name| typecheck(string(name)))
        .collect();
    let cases: Vec<&Case> = cases.iter().collect();
    let run = match get(row, "shard") {
        Value::Null => None,
        shard => Some((number(get(object(shard), "index")), run_of(object(shard)))),
    };
    let revision = match get(row, "revision") {
        Value::Null => None,
        revision => Some(Text::from(string(revision))),
    };
    let pinned = if flag(get(row, "pinned")) {
        Pinned::Checked
    } else {
        Pinned::Unchecked
    };
    let directory = PathBuf::from(filled(string(get(row, "cwd")), root));
    let mut reads = Reads::new();
    let found = judge_cases(
        &Made,
        (object(&registry), string(get(row, "registry_digest"))),
        &root.join("evidence"),
        object(&record),
        revision.as_ref(),
        &cases,
        pinned,
        run.as_ref().map(|(index, run)| (*index, run)),
        Ok(listing),
        &directory,
        &mut reads,
    );
    Set {
        found,
        reads,
        written,
    }
}

fn returned(outcomes: &Outcomes) -> Value {
    members(vec![
        ("bounds", Value::Object(outcomes.bounds().clone())),
        ("logs", outcomes.logs().map_or(Value::Null, text_value)),
    ])
}

fn replay_set(row: &Object) {
    let label = format!(
        "{} ({})",
        string(get(row, "change")),
        string(get(row, "case"))
    );
    let scratch = Scratch::new("judge-quint-results");
    let root = scratch.0.as_path();
    let Set {
        found,
        reads,
        written,
    } = judged_set(row, root);
    if let Some(library) = library(row) {
        let wanted = filled_value(get(library, "raised"), root);
        match found {
            Err(error) => assert_eq!(raised(&error), wanted, "{label}"),
            Ok(outcomes) => panic!("{label}: {outcomes:?} for the library's refusal"),
        }
        assert_eq!(reads, reads_of(get(library, "reads"), &written), "{label}");
        return;
    }
    assert_eq!(reads, reads_of(get(row, "reads"), &written), "{label}");
    match (found, row.get("returned")) {
        (Ok(outcomes), Some(wanted)) => {
            assert_eq!(returned(&outcomes), filled_value(wanted, root), "{label}");
        }
        (Err(error), None) => {
            let script = filled_value(get(row, "raised"), root);
            compared(difference(row), &raised(&error), &script, &label);
        }
        (found, _) => panic!("{label}: {found:?} where the script ends otherwise"),
    }
}

fn results_replayed(step: &str) {
    let found: Vec<&Object> = result_rows()
        .filter(|row| self::step(row) == step)
        .collect();
    assert!(!found.is_empty(), "no row holds step {step}");
    for row in found {
        replay_set(row);
    }
}

#[test]
fn a_credited_case_set_returns_each_cases_bounds_in_name_order_and_a_shards_log_digest() {
    results_replayed("pass");
}

#[test]
fn a_results_record_the_reader_refuses_is_a_tool_failure() {
    results_replayed("1");
}

#[test]
fn results_of_another_revision_than_the_judged_one_are_a_tool_failure() {
    results_replayed("2");
}

#[test]
fn a_shards_results_of_another_run_attempt_or_kind_are_a_tool_failure() {
    results_replayed("3");
}

#[test]
fn a_host_shards_start_outside_its_runs_window_is_a_tool_failure() {
    results_replayed("4");
}

#[test]
fn a_record_that_names_a_failure_is_a_mismatch() {
    results_replayed("5");
}

#[test]
fn a_record_whose_complete_is_not_true_is_a_mismatch() {
    results_replayed("6");
}

#[test]
fn a_record_of_a_dirty_worktree_is_a_mismatch() {
    results_replayed("7");
}

#[test]
fn a_runtime_without_the_declared_java_version_is_a_tool_failure() {
    results_replayed("8");
}

#[test]
fn another_quint_version_is_a_tool_failure() {
    results_replayed("9");
}

#[test]
fn results_that_miss_add_or_repeat_a_case_are_a_tool_failure() {
    results_replayed("10");
}

#[test]
fn the_first_case_in_name_order_whose_pin_or_result_fails_decides() {
    results_replayed("11");
}

#[test]
fn each_results_row_ends_at_its_steps_lines_with_a_stated_difference_or_none() {
    let source = include_str!("cases_tests.rs");
    for (listed, first, last, count) in RESULT_STEPS {
        let held: Vec<&Object> = result_rows().filter(|row| step(row) == listed).collect();
        assert_eq!(held.len(), count, "the rows of step {listed}");
        let call = format!("\n    results_replayed({listed:?});\n");
        assert_eq!(
            source.matches(&call).count(),
            1,
            "the cases that call {call}"
        );
        for row in held {
            let label = json::line(&Value::Object(row.clone()));
            match (listed, get(row, "line")) {
                ("pass", Value::Null) => assert!(row.get("returned").is_some(), "{label}"),
                (_, line) => {
                    let line = number(line);
                    assert!((first..=last).contains(&line), "{label}");
                    assert!(row.get("raised").is_some(), "{label}");
                }
            }
            let difference = difference(row);
            assert!(
                matches!(difference, None | Some("words" | "read" | "attribute")),
                "{label}"
            );
            assert_eq!(
                library(row).is_some(),
                difference == Some("read"),
                "{label}"
            );
        }
    }
    let total: usize = RESULT_STEPS.iter().map(|(_, _, _, count)| count).sum();
    assert_eq!(result_rows().count(), total);
}

#[test]
fn the_results_document_names_its_commit_release_program_blobs_and_runner() {
    let head = object(get(&RESULTS_DOCUMENT, "recorded"));
    let commit = string(get(head, "commit"));
    assert!(
        commit.len() == 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{commit}"
    );
    assert!(string(get(head, "python")).starts_with("3.9."));
    assert!(string(get(head, "command")).contains(commit));
    let blobs: Vec<String> = object(get(head, "blobs"))
        .iter()
        .map(|(path, _)| path.to_string())
        .collect();
    assert_eq!(
        blobs,
        ["scripts/judge-quint.py", "verification/quint/expected.json"]
    );
    assert_eq!(
        get(head, "blobs"),
        get(object(get(&DOCUMENT, "recorded")), "blobs"),
        "both documents record one blob of the script"
    );
    let program = string(get(head, "program"));
    for key in ["model", "model_name", "log", "constants", "refusal"] {
        get(runner(), key);
    }
    assert!(
        program.contains("class Runner"),
        "the program holds its runner"
    );
}

/// A passing TLC case's check reads its pin's `distinct`, so a pin of another type than an object
/// or a null is `Error::Type` for that case alone; for a typecheck the pin is unread.
#[test]
fn a_pin_that_is_no_object_is_a_type_error_for_a_passing_tlc_case_alone() {
    let mut fields = CaseFields::new("counted");
    fields.invariant = Some("Safe".to_owned());
    let tlc = Case::try_from(fields.clone()).expect("a TLC case validates");
    fields.expected = Expected::Violation;
    let violation = Case::try_from(fields).expect("a violation validates");
    let listed = Value::Array(Vec::new());
    assert!(matches!(pin_of(&tlc, &listed), Err(Error::Type(_))));
    assert!(matches!(pin_of(&violation, &listed), Ok(None)));
    assert!(matches!(pin_of(&typecheck("made"), &listed), Ok(None)));
    assert!(matches!(pin_of(&tlc, &Value::Null), Ok(None)));
    let entry = Value::Object(Object::new());
    assert!(matches!(pin_of(&tlc, &entry), Ok(Some(_))));
}

const JUDGED: &str = "ffffffffffffffffffffffffffffffffffffffff";
const EARLIER: &str = "1111111111111111111111111111111111111111";

/// `stopped` is the recorded row of a single run of two cases with the runner's exit `exit` in
/// its `quint.exit` and, by `results`, its `results.json` rewritten or left out: `None` leaves
/// the run with no results, and a pair replaces the judged revision by the first text and the
/// null failure by the second. An empty first text leaves the results with no `revision`
/// member: the member stands under another name.
fn stopped(exit: &str, results: Option<(&str, &str)>) -> Object {
    stopped_of("a single run of two cases", exit, results)
}

/// `stopped_of` is [`stopped`] over the recorded row of the results document whose change is
/// `change`, in the place of the single run of two cases.
fn stopped_of(change: &str, exit: &str, results: Option<(&str, &str)>) -> Object {
    let recorded = result_rows()
        .find(|row| string(get(row, "change")) == change)
        .unwrap_or_else(|| panic!("the document holds no row of the change {change}"));
    let mut files = Vec::new();
    for entry in array(get(recorded, "files")).iter().map(object) {
        let mut entry = entry.clone();
        match (string(get(&entry, "path")), results) {
            ("evidence/quint.exit", _) => {
                entry.insert("text", text_value(format!("{exit}\n")));
            }
            ("evidence/results.json", None) => continue,
            ("evidence/results.json", Some((revision, failure))) => {
                let text = string(get(&entry, "text"));
                let (judged, null) = (format!("\"{JUDGED}\""), "\"failure\": null");
                assert!(text.contains(&judged) && text.contains(null), "{text}");
                let text = match revision {
                    "" => text.replace("\"revision\"", "\"revised\""),
                    revision => text.replace(&judged, &format!("\"{revision}\"")),
                };
                let text = text.replace(null, &format!("\"failure\": {failure}"));
                entry.insert("text", text_value(text));
            }
            _ => {}
        }
        files.push(Value::Object(entry));
    }
    let mut row = recorded.clone();
    row.insert("files", Value::Array(files));
    row
}

/// One row of the stopped runs: what it shows, the runner's exit, the run's results as
/// [`stopped`] takes them, and the refusal's code, completion and sentence.
type Stopped<'a> = (
    &'a str,
    &'a str,
    Option<(&'a str, &'a str)>,
    (u64, &'a str, &'a str),
);

/// A run that was interrupted or that failed is held to the judged revision wherever its runner
/// wrote `results.json`: results of another revision are the tool failure of a run of mixed
/// commits, ahead of the incomplete refusal and of the mismatch, so no judgment of such a run
/// names a commit the run was not made at. Results that state no revision are such results:
/// an absent member is no judged revision. With the judged revision in its results the run ends
/// as the lane files alone end it, and so does a run that was stopped ahead of its results,
/// which states no revision. Each row also holds the judgment to its reads: `results.json` is
/// read where it stands, an interrupted run's as well. Each of the three exits of an
/// interrupted run, 124, 130 and 143, is held so, and an interrupted run whose results name a
/// failure ends as incomplete and as no mismatch. A runner whose write to one of its
/// streams failed exits with the code of that failure, 120 by the runner's own text, and where
/// the write was a case's progress line its results name that case as the failure: such a run
/// is a tool failure with or without results, and a judgment that reads the named case of
/// every failed exit as a case the runner refused by its outcome ends it as a mismatch.
#[test]
fn an_interrupted_or_a_failed_run_is_held_to_the_judged_revision_where_its_results_stand() {
    let refused = r#"{"case": "made-a", "reason": "its outcome"}"#;
    let unwritten =
        r#"{"case": "made-a", "reason": "made-a: standard output: Broken pipe (os error 32)"}"#;
    let stream = "the runner exited 120: a write to one of its streams failed, which is no outcome of a case";
    let mixed = format!("runner revision '{EARLIER}' differs from receipt revision '{JUDGED}'");
    let unstated = format!("runner revision None differs from receipt revision '{JUDGED}'");
    let interrupted = "the run was interrupted (exit 124)";
    let failed = "the runner exited 1: it refused made-a by its outcome: its outcome";
    let unrecorded = "the runner exited 1 before recording a case outcome";
    let interrupt = "the run was interrupted (exit 130)";
    let termination = "the run was interrupted (exit 143)";
    let rows: [Stopped<'_>; 18] = [
        (
            "an interrupted run whose results name a failure, at the judged revision",
            "124",
            Some((JUDGED, refused)),
            (3, "timeout", interrupted),
        ),
        (
            "an interrupted run whose results name a failure, at another revision",
            "124",
            Some((EARLIER, refused)),
            (2, "tool failure", &mixed),
        ),
        (
            "a run that an interrupt stopped, with results of the judged revision",
            "130",
            Some((JUDGED, "null")),
            (3, "timeout", interrupt),
        ),
        (
            "a run that an interrupt stopped, with results of another revision",
            "130",
            Some((EARLIER, "null")),
            (2, "tool failure", &mixed),
        ),
        (
            "a run that a termination stopped, with results of the judged revision",
            "143",
            Some((JUDGED, "null")),
            (3, "timeout", termination),
        ),
        (
            "a run that a termination stopped, with results of another revision",
            "143",
            Some((EARLIER, "null")),
            (2, "tool failure", &mixed),
        ),
        (
            "a runner whose write of a case's progress line failed, with that case as its failure",
            "120",
            Some((JUDGED, unwritten)),
            (2, "tool failure", stream),
        ),
        (
            "a runner whose write to a stream failed ahead of its results",
            "120",
            None,
            (2, "tool failure", stream),
        ),
        (
            "an interrupted run whose results state no revision",
            "124",
            Some(("", "null")),
            (2, "tool failure", &unstated),
        ),
        (
            "a failed run whose results state no revision",
            "1",
            Some(("", refused)),
            (2, "tool failure", &unstated),
        ),
        (
            "an interrupted run with results of another revision",
            "124",
            Some((EARLIER, "null")),
            (2, "tool failure", &mixed),
        ),
        (
            "a failed run with results of another revision",
            "1",
            Some((EARLIER, refused)),
            (2, "tool failure", &mixed),
        ),
        (
            "a failed run that recorded no case, with results of another revision",
            "1",
            Some((EARLIER, "null")),
            (2, "tool failure", &mixed),
        ),
        (
            "an interrupted run with results of the judged revision",
            "124",
            Some((JUDGED, "null")),
            (3, "timeout", interrupted),
        ),
        (
            "a failed run with results of the judged revision",
            "1",
            Some((JUDGED, refused)),
            (1, "completed", failed),
        ),
        (
            "a failed run that recorded no case, with results of the judged revision",
            "1",
            Some((JUDGED, "null")),
            (2, "tool failure", unrecorded),
        ),
        (
            "an interrupted run that left no results",
            "124",
            None,
            (3, "timeout", interrupted),
        ),
        (
            "a failed run that left no results",
            "1",
            None,
            (2, "tool failure", unrecorded),
        ),
    ];
    for (shows, exit, results, (code, completion, sentence)) in rows {
        let scratch = Scratch::new("judge-quint-stopped");
        let row = stopped(exit, results);
        let Set {
            found,
            reads,
            written,
        } = judged_set(&row, scratch.0.as_path());
        let error = found.expect_err(shows);
        let wanted = members(vec![
            ("class", text_value("Refusal")),
            ("code", Value::Integer(Integer::from(code))),
            ("completion", text_value(completion)),
            ("sentence", text_value(sentence)),
        ]);
        assert_eq!(raised(&error), wanted, "{shows}");
        let mut read = vec![text_value("quint.argv"), text_value("quint.exit")];
        if results.is_some() {
            read.push(text_value("results.json"));
        }
        assert_eq!(reads, reads_of(&Value::Array(read), &written), "{shows}");
    }
}

/// A shard that failed or was interrupted is held to the join's run and attempt and, under a
/// host run, to the window of its start wherever its runner wrote `results.json`, ahead of the
/// use of the failure those results name. Each of three recorded rows is a shard whose runner
/// exited 0 and whose results the earlier judge refused: results of another GitHub run,
/// results of another host run, and a host shard's start a second ahead of its window. With
/// the runner's exit 1 and a named failure, and with the exit 124, the shard ends in the
/// refusal that row records for the exit 0. The control is the recorded GitHub shard whose
/// results are the join's own run's: it ends as the mismatch of the named case and as the
/// incomplete refusal. A judgment that compares the results of a failed or an interrupted
/// shard with the judged revision alone ends each of the three rows as the control ends.
#[test]
fn a_failed_or_an_interrupted_shard_is_held_to_the_join_s_run_and_start_by_its_results() {
    let refused = r#"{"case": "made-a", "reason": "its outcome"}"#;
    let own = "a GitHub shard of one case";
    let others = [
        "results of another github run",
        "results of another host run",
        "a second ahead of the earliest start",
    ];
    for change in [own].into_iter().chain(others) {
        let recorded = result_rows()
            .find(|row| string(get(row, "change")) == change)
            .unwrap_or_else(|| panic!("the document holds no row of the change {change}"));
        for (exit, failure) in [("1", refused), ("124", "null")] {
            let label = format!("{change}, exit {exit}");
            let scratch = Scratch::new("judge-quint-stopped-shard");
            let root = scratch.0.as_path();
            let row = stopped_of(change, exit, Some((JUDGED, failure)));
            let Set {
                found,
                reads,
                written,
            } = judged_set(&row, root);
            let found = raised(&found.expect_err(&label));
            let ends = |code: u64, completion: &str, sentence: &str| {
                members(vec![
                    ("class", text_value("Refusal")),
                    ("code", Value::Integer(Integer::from(code))),
                    ("completion", text_value(completion)),
                    ("sentence", text_value(sentence)),
                ])
            };
            match (change == own, exit) {
                (false, _) => {
                    let script = filled_value(get(recorded, "raised"), root);
                    compared(difference(recorded), &found, &script, &label);
                }
                (true, "1") => {
                    let failed =
                        "the runner exited 1: it refused made-a by its outcome: its outcome";
                    assert_eq!(found, ends(1, "completed", failed), "{label}");
                }
                (true, _) => {
                    let interrupted = "the run was interrupted (exit 124)";
                    assert_eq!(found, ends(3, "timeout", interrupted), "{label}");
                }
            }
            let read = ["quint.argv", "quint.exit", "results.json"].map(text_value);
            let read = Value::Array(read.to_vec());
            assert_eq!(reads, reads_of(&read, &written), "{label}");
        }
    }
}
