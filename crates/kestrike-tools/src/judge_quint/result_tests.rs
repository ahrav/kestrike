use std::cell::Cell;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::result::{Checked, RunnerView, check_result, common_checks};
use crate::genmc::case::tests::socket_at;
use crate::genmc::refusal::Error;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::quint_check::{
    Case, CaseFields, Command, DISPATCH, Expected, Refused, SessionModel, judge,
};
use crate::text::Text;

const RECORDED: &str = include_str!("result_recorded.json");

const QUINT: &str = "/opt/quint/npm/node_modules/.bin/quint";

const ROOT: &str = "/recorded-scratch";

const STEPS: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "pass"];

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

fn integer(value: &Value) -> &Integer {
    match value {
        Value::Integer(integer) => integer,
        other => panic!("{other:?} is no integer"),
    }
}

fn flag(object: &Object, key: &str) -> bool {
    match get(object, key) {
        Value::Bool(flag) => *flag,
        other => panic!("{key} {other:?} is no boolean"),
    }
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

fn filled(text: &str, scratch: &Path) -> String {
    text.replace(
        "<scratch>",
        scratch.to_str().expect("the scratch path is UTF-8"),
    )
}

fn filled_value(value: &Value, scratch: &Path) -> Value {
    match value {
        Value::String(text) => match text.to_str() {
            Some(text) => Value::String(filled(text, scratch).into()),
            None => value.clone(),
        },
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

fn text_of(digest: &str) -> &'static str {
    text_in(&DOCUMENT, digest)
}

fn text_in(document: &'static Object, digest: &str) -> &'static str {
    let text = string(get(object(get(document, "texts")), digest));
    assert_eq!(hexdigest(text.as_bytes()), digest, "a recorded text");
    text
}

fn created(path: &Path) -> File {
    File::options()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn made(scratch: &Path, files: &Value) {
    let entries: Vec<&Object> = array(files).iter().map(object).collect();
    let mut links: Vec<&str> = Vec::new();
    for entry in &entries {
        let name = string(get(entry, "path"));
        assert!(
            name.split('/').all(|part| !matches!(part, "" | "." | "..")),
            "{name} is no relative path of plain names"
        );
        assert!(
            links.iter().all(|link| !Path::new(name).starts_with(link)),
            "{name} stands below a link"
        );
        assert!(entry.get("mode").is_none(), "{name} carries a mode");
        if string(get(entry, "kind")) == "link" {
            let target = filled(string(get(entry, "target")), scratch);
            let inside = Path::new(&target).strip_prefix(scratch).is_ok_and(|below| {
                below
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_)))
            });
            assert!(inside, "{target} lies outside the scratch directory");
            links.push(name);
        }
    }
    for entry in entries {
        let path = scratch.join(string(get(entry, "path")));
        match string(get(entry, "kind")) {
            "directory" => fs::create_dir(&path).expect("the directory is made"),
            "file" => {
                let bytes = match (entry.get("hex"), entry.get("text_sha256")) {
                    (Some(hex), _) => unhex(string(hex)),
                    (None, Some(digest)) => text_of(string(digest)).as_bytes().to_vec(),
                    (None, None) => string(get(entry, "text")).as_bytes().to_vec(),
                };
                crate::fixtures::fits(bytes.len()).expect("the soft RLIMIT_FSIZE admits the file");
                created(&path)
                    .write_all(&bytes)
                    .expect("the file is written");
            }
            "link" => symlink(filled(string(get(entry, "target")), scratch), &path)
                .expect("the link is made"),
            "socket" => socket_at(&path),
            "sparse" => {
                let size = integer(get(entry, "size")).to_string();
                let size = size.parse().expect("a size");
                crate::hit_gate::test_support::sparse(&created(&path), size);
            }
            other => panic!("no entry kind {other}"),
        }
    }
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("two hexadecimal digits"))
        .collect()
}

fn case_of(name: &str) -> Case {
    case_in(&DOCUMENT, name)
}

fn case_in(document: &Object, name: &str) -> Case {
    let recorded = object(get(object(get(document, "cases")), name));
    let optional = |key: &str| match get(recorded, key) {
        Value::Null => None,
        other => Some(string(other).to_owned()),
    };
    let mut fields = CaseFields::new(name);
    fields.command = match string(get(recorded, "command")) {
        "tlc" => Command::Tlc,
        "typecheck" => Command::Typecheck,
        "replay" => Command::Replay,
        "simulate" => Command::Simulate,
        other => panic!("no command {other}"),
    };
    fields.expected = match string(get(recorded, "expected")) {
        "ok" => Expected::Ok,
        "violation" => Expected::Violation,
        other => panic!("no outcome {other}"),
    };
    fields.family = string(get(recorded, "family")).to_owned();
    fields.invariant = optional("invariant");
    fields.temporal = optional("temporal");
    fields.lasso = flag(recorded, "lasso");
    Case::try_from(fields).expect("a recorded case validates")
}

fn raised_error(raised: &Object) -> Error {
    let sentence = string(get(raised, "sentence")).to_owned();
    match string(get(raised, "class")) {
        "ValueError" => Error::Value(sentence),
        "RuntimeError" => Error::Runtime(sentence),
        "OSError" => Error::Os(io::Error::other(sentence)),
        "KeyError" => Error::Key(sentence),
        other => panic!("no class {other}"),
    }
}

struct Recorded<'a> {
    calls: &'a [Value],
    made: Cell<usize>,
    case: &'a Case,
    scratch: &'a Path,
    label: &'a str,
}

impl Recorded<'_> {
    fn next(&self, method: &str, case: &Case) -> &Object {
        assert_eq!(
            case, self.case,
            "{}: the case {method} receives",
            self.label
        );
        let at = self.made.get();
        let call = self
            .calls
            .get(at)
            .map(object)
            .unwrap_or_else(|| panic!("{}: call {at} of {method} is unrecorded", self.label));
        assert_eq!(
            string(get(call, "method")),
            method,
            "{}: call {at}",
            self.label
        );
        self.made.set(at + 1);
        call
    }

    fn answer<T>(&self, call: &Object, returned: impl FnOnce(&Value) -> T) -> Result<T, Error> {
        match (call.get("returned"), call.get("raised")) {
            (Some(value), None) => Ok(returned(value)),
            (None, Some(raised)) => Err(raised_error(object(raised))),
            _ => panic!("{}: a call holds returned or raised", self.label),
        }
    }
}

impl RunnerView for Recorded<'_> {
    fn command(
        &self,
        case: &Case,
        quint: &Path,
        directory: &Path,
        port: Option<u16>,
    ) -> Result<Vec<Text>, Error> {
        let call = self.next("command", case);
        let arguments = object(get(call, "arguments"));
        assert_eq!(
            quint,
            Path::new(string(get(arguments, "quint"))),
            "{}",
            self.label
        );
        let named = filled(string(get(arguments, "directory")), Path::new(ROOT));
        assert_eq!(directory, Path::new(&named), "{}", self.label);
        let recorded = match get(arguments, "port") {
            Value::Null => None,
            other => Some(integer(other).to_string()),
        };
        assert_eq!(
            port.map(|port| port.to_string()),
            recorded,
            "{}",
            self.label
        );
        self.answer(call, |argv| {
            array(argv)
                .iter()
                .map(|item| Text::from(filled(string(item), Path::new(ROOT)).as_str()))
                .collect()
        })
    }

    fn inputs(&self, case: &Case) -> Result<Vec<(String, String)>, Error> {
        let call = self.next("inputs", case);
        self.answer(call, |texts| {
            array(texts)
                .iter()
                .map(|pair| {
                    let pair = array(pair);
                    let name = string(&pair[0]).to_owned();
                    (name, text_of(string(&pair[1])).to_owned())
                })
                .collect()
        })
    }

    fn judge(&self, case: &Case, log: &str, returncode: &Integer) -> Result<Object, Error> {
        let call = self.next("judge", case);
        let arguments = object(get(call, "arguments"));
        match arguments.get("log") {
            Some(recorded) => assert_eq!(log, string(recorded), "{}", self.label),
            None => assert_eq!(
                hexdigest(log.as_bytes()),
                string(get(arguments, "log_sha256")),
                "{}",
                self.label
            ),
        }
        let recorded = integer(get(arguments, "returncode"));
        assert_eq!(returncode, recorded, "{}", self.label);
        let log = self
            .scratch
            .join("quint")
            .join(case.fields().name.as_str())
            .join("quint.log");
        let rewritten = "rewritten after the judgment\n";
        crate::fixtures::fits(rewritten.len()).expect("the soft RLIMIT_FSIZE admits the log");
        fs::write(&log, rewritten).expect("the log is written again");
        self.answer(call, |facts| object(facts).clone())
    }

    fn constants(&self, _: &Case) -> Result<Object, Error> {
        panic!("{}: constants is called", self.label)
    }

    fn replays(&self, _: &Case) -> Result<bool, Error> {
        panic!("{}: replays is called", self.label)
    }

    fn replay_traces(&self) -> u64 {
        panic!("{}: replay_traces is called", self.label)
    }

    fn replay_actions(&self) -> Result<Vec<String>, Error> {
        panic!("{}: replay_actions is called", self.label)
    }

    fn samples(&self) -> String {
        panic!("{}: samples is called", self.label)
    }

    fn witnesses(&self) -> Result<Vec<String>, Error> {
        panic!("{}: witnesses is called", self.label)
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

fn class(error: &Error) -> &'static str {
    match error {
        Error::Refusal(_) => "Refusal",
        Error::Value(_) => "ValueError",
        Error::Runtime(_) | Error::Loop(_) => "RuntimeError",
        Error::Os(_) => "OSError",
        Error::Key(_) => "KeyError",
        Error::Type(_) => "TypeError",
        Error::Index(_) => "IndexError",
    }
}

fn raised(error: &Error) -> Value {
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
        other => members(vec![
            ("class", text_value(class(other))),
            ("sentence", text_value(other.to_string())),
        ]),
    }
}

fn checked(found: &Checked) -> Value {
    members(vec![
        ("facts", Value::Object(found.facts().clone())),
        ("seconds", found.seconds().clone()),
        ("digest", text_value(found.digest())),
    ])
}

fn difference(row: &Object) -> Option<&str> {
    match get(row, "difference") {
        Value::Null => None,
        other => Some(string(other)),
    }
}

fn library(row: &Object) -> Option<&Value> {
    Some(get(row, "library")).filter(|value| **value != Value::Null)
}

fn common(row: &Object) -> bool {
    flag(row, "common")
}

fn labelled(row: &Object) -> Result<(), String> {
    let step = step(row);
    let on_reads = matches!(step.as_str(), "6" | "7");
    let on_lookups = matches!(step.as_str(), "5" | "6" | "7");
    match (difference(row), library(row)) {
        (None, None) => Ok(()),
        (Some("read"), Some(library)) if on_reads => match row.get("raised") {
            Some(script) if script == library => {
                Err("a read difference holds another result".to_owned())
            }
            _ => Ok(()),
        },
        (Some("words"), None) if on_lookups && common(row) => {
            let sentence = string(get(object(get(row, "raised")), "sentence"));
            if sentence.contains("[Errno ") {
                Ok(())
            } else {
                Err(format!("{sentence} names no failed read"))
            }
        }
        (Some("utf8"), None) if step == "7" && common(row) => Ok(()),
        (said, library) => Err(format!(
            "{said:?} with {library:?} stands for no row of step {step}"
        )),
    }
}

fn script_raised(row: &Object, scratch: &Path) -> Value {
    let script = object(get(row, "raised"));
    let keys: &[&str] = if string(get(script, "class")) == "Refusal" {
        &["class", "code", "completion", "sentence"]
    } else {
        &["class", "sentence"]
    };
    let pairs = keys
        .iter()
        .map(|key| (*key, filled_value(get(script, key), scratch)))
        .collect();
    members(pairs)
}

fn replay(row: &Object) {
    let name = string(get(row, "name"));
    let label = format!(
        "{} of {name} ({})",
        string(get(row, "change")),
        string(get(row, "case"))
    );
    labelled(row).unwrap_or_else(|said| panic!("{label}: {said}"));
    let scratch = Scratch::new("judge-quint-result");
    made(&scratch.0, get(row, "files"));
    let root = Path::new(ROOT);
    let result = filled_value(get(row, "result"), root);
    let calls = array(get(row, "calls"));
    let case = case_of(name);
    let view = Recorded {
        calls,
        made: Cell::new(0),
        case: &case,
        scratch: &scratch.0,
        label: &label,
    };
    let producer = PathBuf::from(filled(string(get(row, "producer")), root));
    let found = common_checks(
        &view,
        &case,
        object(&result),
        &scratch.0.join("quint"),
        Path::new(name),
        Path::new(QUINT),
        &producer,
        flag(row, "shard"),
    );
    let made = view.made.get();
    if let Some(library) = library(row) {
        let wanted = integer(get(row, "library_calls")).to_string();
        assert_eq!(
            made.to_string(),
            wanted,
            "{label}: the calls the library makes"
        );
        match found {
            Err(error) => assert_eq!(raised(&error), *library, "{label}"),
            Ok(found) => panic!("{label}: {found:?} for the library's refusal"),
        }
        return;
    }
    assert_eq!(made, calls.len(), "{label}: the calls the script made");
    match (found, common(row)) {
        (Ok(found), false) => {
            let wanted = filled_value(get(row, "checked"), root);
            assert_eq!(checked(&found), wanted, "{label}");
        }
        (Err(error), true) => {
            let found = raised(&error);
            let script = script_raised(row, root);
            match difference(row) {
                Some("words") => {
                    for (key, wanted) in object(&script).iter() {
                        if key.to_str() != Some("sentence") {
                            let found = object(&found).get_text(key);
                            assert_eq!(found, Some(wanted), "{label}: {key}");
                        }
                    }
                    let recorded = string(get(object(&script), "sentence"));
                    let lead = &recorded[..recorded.find("[Errno ").expect("a failed read")];
                    let sentence = string(get(object(&found), "sentence"));
                    let cause = sentence.strip_prefix(lead).unwrap_or_default();
                    let errno = recorded[lead.len() + "[Errno ".len()..]
                        .split(']')
                        .next()
                        .expect("an errno");
                    let wanted = format!("(os error {errno})");
                    assert!(cause.contains(&wanted), "{label}: {sentence} for {lead}");
                }
                Some(_) => assert_eq!(
                    get(object(&found), "class"),
                    get(object(&script), "class"),
                    "{label}"
                ),
                None => assert_eq!(found, script, "{label}"),
            }
        }
        (found, _) => panic!(
            "{label}: {found:?} where the script ends at line {}",
            json::line(get(row, "line"))
        ),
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
fn a_result_that_passes_returns_the_facts_seconds_and_digest_of_its_log() {
    replayed("pass");
}

#[test]
fn a_port_other_than_a_tlc_cases_own_integer_is_a_mismatch() {
    replayed("1");
}

#[test]
fn another_outcome_or_command_is_a_mismatch_and_the_outcome_is_read_first() {
    replayed("2");
}

#[test]
fn an_exit_status_that_is_no_integer_or_disagrees_with_the_outcome_is_a_mismatch() {
    replayed("3");
}

#[test]
fn input_texts_other_than_the_runners_are_a_tool_failure() {
    replayed("4");
}

#[test]
fn a_link_in_a_shards_case_artifact_is_a_tool_failure() {
    replayed("5");
}

#[test]
fn a_retained_input_that_is_unreadable_or_differs_is_a_tool_failure() {
    replayed("6");
}

#[test]
fn a_raw_log_that_is_unreadable_or_that_the_runner_refuses_is_a_mismatch() {
    replayed("7");
}

#[test]
fn a_summary_off_its_raw_log_is_a_mismatch() {
    replayed("8");
}

#[test]
fn seconds_other_than_a_finite_count_are_a_tool_failure() {
    replayed("9");
}

#[test]
fn the_rows_hold_exactly_the_listed_steps_and_one_case_of_each_kind() {
    let mut found: Vec<String> = rows().map(step).collect();
    found.sort_unstable();
    found.dedup();
    assert_eq!(found, STEPS);
    let cases: Vec<String> = object(get(&DOCUMENT, "cases"))
        .iter()
        .map(|(name, _)| name.to_string())
        .collect();
    let mut named: Vec<&str> = rows().map(|row| string(get(row, "name"))).collect();
    named.sort_unstable();
    named.dedup();
    let mut listed: Vec<&str> = cases.iter().map(String::as_str).collect();
    listed.sort_unstable();
    assert_eq!(named, listed);
    let mut kinds: Vec<(&str, &str, bool, bool)> = object(get(&DOCUMENT, "cases"))
        .iter()
        .map(|(_, case)| {
            let case = object(case);
            (
                string(get(case, "command")),
                string(get(case, "expected")),
                flag(case, "lasso"),
                flag(case, "replays"),
            )
        })
        .collect();
    kinds.sort_unstable();
    assert_eq!(
        kinds,
        [
            ("replay", "ok", false, false),
            ("replay", "ok", false, true),
            ("simulate", "ok", false, false),
            ("tlc", "ok", false, false),
            ("tlc", "violation", false, false),
            ("tlc", "violation", true, false),
            ("typecheck", "ok", false, false),
        ]
    );
}

struct Bare {
    inputs: Vec<(String, String)>,
}

impl RunnerView for Bare {
    fn command(
        &self,
        _: &Case,
        quint: &Path,
        _: &Path,
        _: Option<u16>,
    ) -> Result<Vec<Text>, Error> {
        let quint = quint.to_str().expect("the Quint path is UTF-8");
        Ok(vec![Text::from(quint), Text::from("typecheck")])
    }

    fn inputs(&self, _: &Case) -> Result<Vec<(String, String)>, Error> {
        Ok(self.inputs.clone())
    }

    fn judge(&self, _: &Case, _: &str, _: &Integer) -> Result<Object, Error> {
        Ok(Object::new())
    }

    fn constants(&self, _: &Case) -> Result<Object, Error> {
        panic!("constants is called")
    }

    fn replays(&self, _: &Case) -> Result<bool, Error> {
        panic!("replays is called")
    }

    fn replay_traces(&self) -> u64 {
        panic!("replay_traces is called")
    }

    fn replay_actions(&self) -> Result<Vec<String>, Error> {
        panic!("replay_actions is called")
    }

    fn samples(&self) -> String {
        panic!("samples is called")
    }

    fn witnesses(&self) -> Result<Vec<String>, Error> {
        panic!("witnesses is called")
    }
}

/// `bare` runs `common_checks` on the typecheck case under the thread's allocation limit `limit`,
/// with a result that passes every check ahead of the reads and whose `inputs` are the digests of the
/// texts `view` gives.
fn bare(view: &Bare, evidence: &Path, below: &Path, limit: usize) -> Result<Checked, Error> {
    let mut digests = Object::new();
    for (file, text) in &view.inputs {
        digests.insert(file.as_str(), text_value(hexdigest(text.as_bytes())));
    }
    let result = members(vec![
        ("expected", text_value("ok")),
        ("command", Value::Array(vec![text_value("typecheck")])),
        ("returncode", Value::Integer(Integer::from(0u64))),
        ("inputs", Value::Object(digests)),
        ("seconds", Value::Integer(Integer::from(1u64))),
    ]);
    let case = case_of("typecheck");
    let (quint, root) = (Path::new(QUINT), Path::new(ROOT));
    crate::heap::limited(limit, || {
        common_checks(
            view,
            &case,
            object(&result),
            evidence,
            below,
            quint,
            root,
            false,
        )
    })
}

fn written(path: &Path, size: usize) {
    crate::fixtures::fits(size).expect("the soft RLIMIT_FSIZE admits the file");
    created(path)
        .write_all(&vec![b'x'; size])
        .expect("the file is written");
}

fn unreserved(found: &Result<Checked, Error>) -> bool {
    matches!(found, Err(Error::Os(error))
        if error.kind() == io::ErrorKind::OutOfMemory && error.raw_os_error().is_none())
}

/// Under a thread limit of 16,384 bytes the reservation for a retained input of 65,536 bytes fails,
/// and `common_checks` returns that `Error::Os` of kind `OutOfMemory` with no system error code; with
/// no limit the same input is read and differs from the view's text.
#[test]
fn a_failed_reservation_for_a_retained_input_is_returned_unwrapped() {
    let scratch = Scratch::new("judge-quint-result");
    let directory = scratch.0.join("typecheck");
    fs::create_dir(&directory).expect("the case directory is made");
    written(&directory.join("a.qnt"), 65_536);
    let view = Bare {
        inputs: vec![("a.qnt".to_owned(), "x".to_owned())],
    };
    let below = Path::new("typecheck");
    let limited = bare(&view, &scratch.0, below, 16_384);
    assert!(unreserved(&limited), "{limited:?}");
    match bare(&view, &scratch.0, below, usize::MAX) {
        Err(Error::Refusal(refusal)) => assert_eq!(
            refusal.reason(),
            "typecheck: executed input differs from the declared instance"
        ),
        other => panic!("{other:?} with no limit"),
    }
}

/// Under a thread limit of 16,384 bytes the reservation for a `quint.log` of 65,536 bytes fails, and
/// `common_checks` returns that `Error::Os` of kind `OutOfMemory` with no system error code; with no
/// limit the same log is read and passes.
#[test]
fn a_failed_reservation_for_the_log_is_returned_unwrapped() {
    let scratch = Scratch::new("judge-quint-result");
    let directory = scratch.0.join("typecheck");
    fs::create_dir(&directory).expect("the case directory is made");
    written(&directory.join("quint.log"), 65_536);
    let view = Bare { inputs: Vec::new() };
    let below = Path::new("typecheck");
    let limited = bare(&view, &scratch.0, below, 16_384);
    assert!(unreserved(&limited), "{limited:?}");
    let found = bare(&view, &scratch.0, below, usize::MAX);
    assert!(found.is_ok(), "{found:?} with no limit");
}

/// A case directory whose name holds a NUL makes the read of `quint.log` fail with `read_below`'s
/// `Error::Value`, which `common_checks` returns as it stands.
#[test]
fn a_nul_in_the_case_directory_is_a_value_error_at_the_logs_read() {
    let scratch = Scratch::new("judge-quint-result");
    let view = Bare { inputs: Vec::new() };
    match bare(&view, &scratch.0, Path::new("type\0check"), usize::MAX) {
        Err(Error::Value(text)) => assert_eq!(text, "embedded null byte"),
        other => panic!("{other:?} for a NUL in the case directory"),
    }
}

const KINDS_RECORDED: &str = include_str!("result_kinds_recorded.json");

const KIND_STEPS: [&str; 6] = [
    "opening",
    "replay",
    "simulate",
    "tlc",
    "traces",
    "typecheck",
];

static KINDS: LazyLock<Object> = LazyLock::new(|| match json::parse_unique(KINDS_RECORDED) {
    Ok(Value::Object(document)) => document,
    other => panic!("the recorded document is no JSON object: {other:?}"),
});

fn kind_rows() -> impl Iterator<Item = &'static Object> {
    array(get(&KINDS, "rows")).iter().map(object)
}

fn strings(value: &Value) -> Vec<String> {
    array(value)
        .iter()
        .map(|item| string(item).to_owned())
        .collect()
}

/// `Kind` answers `check_result` from one row and from `start`, the entry of the row's case in the
/// document's `cases`.
struct Kind<'a> {
    row: &'a Object,
    start: &'a Object,
    case: &'a Case,
    result: &'a Object,
    log: &'a str,
    label: &'a str,
}

impl Kind<'_> {
    fn fault(&self, method: &str) -> Result<(), Error> {
        match object(get(self.row, "faults")).get(method) {
            Some(raised) => Err(raised_error(object(raised))),
            None => Ok(()),
        }
    }

    fn runner(&self, key: &str) -> &Value {
        object(get(self.row, "runner"))
            .get(key)
            .unwrap_or_else(|| get(object(get(&KINDS, "runner")), key))
    }
}

impl RunnerView for Kind<'_> {
    fn command(
        &self,
        case: &Case,
        quint: &Path,
        directory: &Path,
        port: Option<u16>,
    ) -> Result<Vec<Text>, Error> {
        assert_eq!(case, self.case, "{}", self.label);
        assert_eq!(quint, Path::new(QUINT), "{}", self.label);
        let name = case.fields().name.as_str();
        let producer = Path::new(ROOT).join("quint").join(name);
        assert_eq!(directory, producer, "{}", self.label);
        let recorded = match get(self.result, "port") {
            Value::Null => None,
            other => Some(integer(other).to_string()),
        };
        let port = port.map(|port| port.to_string());
        assert_eq!(port, recorded, "{}", self.label);
        Ok(array(get(self.start, "argv"))
            .iter()
            .map(|item| Text::from(filled(string(item), Path::new(ROOT)).as_str()))
            .collect())
    }

    fn inputs(&self, case: &Case) -> Result<Vec<(String, String)>, Error> {
        assert_eq!(case, self.case, "{}", self.label);
        Ok(array(get(self.start, "inputs"))
            .iter()
            .map(|pair| {
                let pair = array(pair);
                let text = text_in(&KINDS, string(&pair[1]));
                (string(&pair[0]).to_owned(), text.to_owned())
            })
            .collect())
    }

    fn judge(&self, case: &Case, log: &str, returncode: &Integer) -> Result<Object, Error> {
        assert_eq!(case, self.case, "{}", self.label);
        assert_eq!(log, self.log, "{}", self.label);
        let recorded = integer(get(self.result, "returncode"));
        assert_eq!(returncode, recorded, "{}", self.label);
        let facts = match get(self.row, "facts") {
            Value::Null => get(self.start, "facts"),
            facts => facts,
        };
        Ok(object(facts).clone())
    }

    fn constants(&self, case: &Case) -> Result<Object, Error> {
        assert_eq!(case, self.case, "{}", self.label);
        self.fault("constants")?;
        Ok(object(get(self.start, "constants")).clone())
    }

    fn replays(&self, case: &Case) -> Result<bool, Error> {
        assert_eq!(case, self.case, "{}", self.label);
        self.fault("replay_traces")?;
        Ok(flag(self.start, "replays"))
    }

    fn replay_traces(&self) -> u64 {
        let traces = integer(self.runner("REPLAY_TRACES")).to_string();
        traces.parse().expect("a count of traces")
    }

    fn replay_actions(&self) -> Result<Vec<String>, Error> {
        self.fault("replay_actions")?;
        Ok(strings(self.runner("REPLAY_ACTIONS")))
    }

    fn samples(&self) -> String {
        string(self.runner("SAMPLES")).to_owned()
    }

    fn witnesses(&self) -> Result<Vec<String>, Error> {
        self.fault("witnesses")?;
        Ok(strings(self.runner("WITNESSES")))
    }
}

fn marked(row: &Object) -> Result<(), String> {
    let class = |raised: &Value| string(get(object(raised), "class")).to_owned();
    let sentence = |raised: &Value| string(get(object(raised), "sentence")).to_owned();
    let script = row.get("raised");
    let library = library(row);
    let classes = (script.map(class), library.map(class));
    let classes = (classes.0.as_deref(), classes.1.as_deref());
    match (difference(row), classes) {
        (None, (_, None)) => Ok(()),
        (Some("words"), (Some("TypeError"), Some("TypeError")))
            if script.map(sentence) != library.map(sentence) =>
        {
            Ok(())
        }
        (Some("attribute"), (Some("AttributeError"), Some("TypeError"))) => Ok(()),
        (said, classes) => Err(format!("{said:?} stands for no row of {classes:?}")),
    }
}

fn judged(row: &Object) {
    let name = string(get(row, "name"));
    let label = format!(
        "{} of {name} ({})",
        string(get(row, "change")),
        string(get(row, "case"))
    );
    marked(row).unwrap_or_else(|said| panic!("{label}: {said}"));
    let start = object(get(object(get(&KINDS, "cases")), name));
    let log = match get(row, "log") {
        Value::Null => string(get(start, "log")),
        log => string(log),
    };
    let scratch = Scratch::new("judge-quint-kinds");
    let evidence = scratch.0.join("quint");
    let single = |name: &str| {
        assert!(
            !matches!(name, "" | "." | "..") && !name.contains(['/', '\0']),
            "{label}: {name:?} is no single plain name"
        );
    };
    single(name);
    for pair in array(get(start, "inputs")) {
        single(string(&array(pair)[0]));
    }
    let directory = evidence.join(name);
    fs::create_dir(&evidence).expect("the evidence directory is made");
    fs::create_dir(&directory).expect("the case directory is made");
    let mut files: Vec<(PathBuf, &str)> = array(get(start, "inputs"))
        .iter()
        .map(|pair| {
            let pair = array(pair);
            let text = text_in(&KINDS, string(&pair[1]));
            (directory.join(string(&pair[0])), text)
        })
        .collect();
    match get(row, "link") {
        Value::Null => files.push((directory.join("quint.log"), log)),
        link => {
            assert_eq!(string(link), "quint.log", "{label}");
            let kept = scratch.0.join("linked");
            symlink(&kept, directory.join("quint.log")).expect("the link is made");
            files.push((kept, log));
        }
    }
    for (path, text) in files {
        crate::fixtures::fits(text.len()).expect("the soft RLIMIT_FSIZE admits the file");
        created(&path)
            .write_all(text.as_bytes())
            .expect("the file is written");
    }
    let mut result = object(get(start, "result")).clone();
    for key in array(get(row, "drop")) {
        let dropped = result.remove(string(key));
        assert!(dropped.is_some(), "{label}: no member {key:?} to drop");
    }
    for (key, value) in object(get(row, "set")).iter() {
        result.insert(key.clone(), value.clone());
    }
    let root = Path::new(ROOT);
    let result = filled_value(&Value::Object(result), root);
    let case = case_in(&KINDS, name);
    let view = Kind {
        row,
        start,
        case: &case,
        result: object(&result),
        log,
        label: &label,
    };
    let pin = match get(row, "pin") {
        Value::Null => None,
        pin => Some(object(pin)),
    };
    let found = check_result(
        &view,
        &case,
        object(&result),
        &evidence,
        Path::new(name),
        Path::new(QUINT),
        pin,
        &root.join("quint").join(name),
        flag(row, "shard"),
    );
    match (found, row.get("bounds"), library(row)) {
        (Ok(found), Some(bounds), None) => {
            let written = json::line(&Value::Object(found.bounds().clone()));
            assert_eq!(written, json::line(bounds), "{label}");
            assert_eq!(found.digest(), string(get(row, "digest")), "{label}");
        }
        (Err(error), None, None) => assert_eq!(raised(&error), script_raised(row, root), "{label}"),
        (Err(error), _, Some(library)) => assert_eq!(raised(&error), *library, "{label}"),
        (found, ..) => panic!(
            "{label}: {found:?} where the script ends at line {}",
            json::line(get(row, "line"))
        ),
    }
}

fn judged_at(step: &str) {
    let found: Vec<&Object> = kind_rows()
        .filter(|row| string(get(row, "step")) == step)
        .collect();
    assert!(!found.is_empty(), "no row holds step {step}");
    for row in found {
        judged(row);
    }
}

#[test]
fn the_bounds_open_behind_the_common_checks_with_the_views_constants() {
    judged_at("opening");
}

#[test]
fn a_replay_of_committed_traces_reports_the_results_traces_and_actions() {
    judged_at("traces");
}

/// The `longest = 0` row supplies the script's facts for the result check.
/// `judge` returns `Refused::Mismatch` because the log reports 2050 actions across 60 traces with `longest = 0`.
#[test]
fn a_connect_replay_short_of_its_traces_its_longest_its_actions_or_an_action_is_a_mismatch() {
    judged_at("replay");
    let change = "quint.log and the summary with longest 0";
    let rows: Vec<_> = kind_rows()
        .filter(|row| string(get(row, "change")) == change)
        .collect();
    let [row] = rows[..] else {
        panic!("one row holds a longest of 0: {}", rows.len())
    };
    let zero = Value::Integer(Integer::from(0u64));
    assert_eq!(object(get(row, "facts")).get("longest"), Some(&zero));
    let replay = CaseFields {
        command: Command::Replay,
        ..CaseFields::new("connect-replay")
    };
    let case = Case::try_from(replay).expect("the Connect replay's case");
    let model = include_str!("../../../../quint/session.qnt");
    let session = SessionModel::new(model, Path::new("quint/session.qnt"));
    let session = session.expect("the session model lists its actions");
    assert_eq!(
        judge(&DISPATCH, &case, string(get(row, "log")), &zero, &session),
        Err(Refused::Mismatch(
            "connect-replay: the replay ran 60 traces of 2050 actions, more than 60 traces of its \
             longest, 0 actions, hold"
                .into()
        ))
    );
}

#[test]
fn a_simulation_off_its_samples_or_witnesses_is_a_mismatch_and_its_average_is_finite() {
    judged_at("simulate");
}

#[test]
fn a_tlc_case_is_held_to_its_pin_then_its_counterexample_then_its_loop() {
    judged_at("tlc");
}

#[test]
fn a_typecheck_reports_the_opening_bounds_alone() {
    judged_at("typecheck");
}

#[test]
fn a_view_error_for_the_replay_actions_or_for_the_witnesses_ends_the_judgment_with_that_error() {
    for (step, method) in [("replay", "replay_actions"), ("simulate", "witnesses")] {
        let passing = kind_rows()
            .find(|row| string(get(row, "step")) == step && string(get(row, "change")) == "none")
            .unwrap_or_else(|| panic!("{step}: no passing row"));
        let planted = members(vec![
            ("class", text_value("OSError")),
            ("sentence", text_value(format!("{method}: out of memory"))),
        ]);
        let mut faults = Object::new();
        faults.insert(method, planted.clone());
        let mut row = passing.clone();
        assert!(row.remove("bounds").is_some(), "{step}: the row passes");
        row.insert("faults", Value::Object(faults));
        row.insert("raised", planted);
        judged(&row);
    }
}

const KIND_LINES: [&str; 18] = [
    "566", "582", "585", "586", "587", "588", "592", "593", "594", "599", "600", "602", "604",
    "608", "609", "610", "614", "617",
];

#[test]
fn the_kinds_rows_hold_the_listed_steps_and_lines_and_one_credited_case_of_each_kind() {
    let mut steps: Vec<&str> = kind_rows().map(|row| string(get(row, "step"))).collect();
    steps.sort_unstable();
    steps.dedup();
    assert_eq!(steps, KIND_STEPS);
    let mut lines: Vec<String> = kind_rows()
        .filter_map(|row| match get(row, "line") {
            Value::Null => None,
            line => Some(integer(line).to_string()),
        })
        .collect();
    lines.sort_unstable();
    lines.dedup();
    assert_eq!(lines, KIND_LINES);
    let mut whole: Vec<&str> = kind_rows()
        .filter(|row| string(get(row, "change")) == "none" && row.get("bounds").is_some())
        .map(|row| string(get(row, "name")))
        .collect();
    whole.sort_unstable();
    assert_eq!(
        whole,
        [
            "broken-progress",
            "connect-replay",
            "mutant-reuse-epoch",
            "route-replay",
            "safety",
            "simulation",
            "typecheck",
        ]
    );
}

#[test]
fn each_control_drawn_from_the_self_test_is_refused_with_its_code_and_sentence() {
    let controls: Vec<(String, &str)> = kind_rows()
        .filter(|row| string(get(row, "case")) != "composed")
        .filter_map(|row| row.get("raised"))
        .map(|raised| {
            let raised = object(raised);
            let code = integer(get(raised, "code")).to_string();
            (code, string(get(raised, "sentence")))
        })
        .collect();
    let average = "malformed evidence: simulation records an average trace length of inf, not a finite \
                   number at or above zero";
    assert_eq!(
        controls,
        [
            (
                "1".to_owned(),
                "broken-progress: summary differs from raw evidence"
            ),
            ("2".to_owned(), average),
            (
                "1".to_owned(),
                "safety's quint.log records 24353796 distinct states, the registry pins 24353797"
            ),
            (
                "1".to_owned(),
                "safety's quint.log records 24353801 distinct states, the registry pins 24353796"
            ),
            (
                "1".to_owned(),
                "mutant-reuse-epoch adds the broken variant's loop"
            ),
        ]
    );
}

fn named_as(found: &[&str], declared: &[&str], limit: usize) -> bool {
    let found = found.iter().map(|name| Value::String((*name).into()));
    let witnessed = Value::Array(found.collect());
    let declared: Vec<String> = declared.iter().map(|name| (*name).to_owned()).collect();
    let matched = crate::heap::limited(limit, || {
        super::result::named(&witnessed, move || Ok(declared))
    });
    matched.expect("lists of texts compare")
}

#[test]
fn the_witness_names_compare_with_no_second_copy_of_the_declared_names() {
    let long = "w".repeat(1 << 20);
    let all = usize::MAX;
    assert!(named_as(&["b", "a", &long], &[&long, "a", "b"], 1 << 16));
    assert!(named_as(&["b", "a", "b"], &["b", "b", "a"], all));
    assert!(!named_as(&["a", "a", "b"], &["a", "b", "b"], all));
    assert!(!named_as(&["a"], &["a", "a"], all));
    assert!(named_as(
        &["\u{e9}", "z", "\u{10000}"],
        &["\u{10000}", "\u{e9}", "z"],
        all
    ));
}
