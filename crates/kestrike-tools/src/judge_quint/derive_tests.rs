use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{DirBuilder, File};
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;

use super::derive::{Runner, derive, pins};
use super::models::with_judge;
use super::registry::Pinned;
use super::result::RunnerView;
use super::run::{Run, shard_run};
use super::shards::shard_manifest;
use crate::environ::Environ;
use crate::genmc::refusal::Error;
use crate::git::git_spawned;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::process::{self, Interrupt};
use crate::python::hexdigest;
use crate::quint_check::{Case, CaseFields, Command};
use crate::text::Text;

const RECORDED: &str = include_str!("derive_recorded.json");

const GIT_LIMIT: Duration = Duration::from_secs(30);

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

fn flag(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        other => panic!("{other:?} is no boolean"),
    }
}

fn rows() -> impl Iterator<Item = &'static Object> {
    array(get(&DOCUMENT, "rows")).iter().map(object)
}

fn runner() -> &'static Object {
    object(get(&DOCUMENT, "runner"))
}

pub(super) fn row(change: &str) -> &'static Object {
    rows()
        .find(|row| string(get(row, "change")) == change)
        .unwrap_or_else(|| panic!("no row holds the change {change}"))
}

fn filled(text: &str, scratch: &Path) -> String {
    text.replace(
        "<scratch>",
        scratch.to_str().expect("the scratch path is UTF-8"),
    )
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("two hexadecimal digits"))
        .collect()
}

fn plain(path: &Path) -> bool {
    path.components()
        .all(|part| matches!(part, Component::Normal(_)))
}

fn directory(path: &Path) {
    if !path.is_dir() {
        DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(path)
            .expect("the directory is made");
    }
}

/// `made` makes the row's entries below `scratch` in their order, each file's parents ahead of it,
/// and returns the bytes of each file by its recorded path.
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
            "directory" => directory(&path),
            "file" => {
                directory(path.parent().expect("a file has a parent"));
                let bytes = match entry.get("hex") {
                    Some(hex) => unhex(string(hex)),
                    None => filled(string(get(entry, "text")), scratch).into_bytes(),
                };
                let bytes = match name.ends_with("/identity.json") {
                    true => bound_identity(bytes),
                    false => bytes,
                };
                File::options()
                    .write(true)
                    .create_new(true)
                    .mode(0o644)
                    .open(&path)
                    .and_then(|mut file| file.write_all(&bytes))
                    .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                written.insert(name.to_owned(), bytes);
            }
            other => panic!("no entry kind {other}"),
        }
    }
    written
}

fn bound_identity(bytes: Vec<u8>) -> Vec<u8> {
    let parsed = std::str::from_utf8(&bytes).ok().map(json::parse_unique);
    let Some(Ok(Value::Object(mut record))) = parsed else {
        return bytes;
    };
    if let Some(Value::Object(models)) = record.get("models") {
        let models = with_judge(models);
        record.insert("models", Value::Object(models));
    }
    json::line(&Value::Object(record)).into_bytes()
}

fn rebound(wanted: &mut Value, written: &BTreeMap<String, Vec<u8>>) {
    let Value::Object(wanted) = wanted else {
        return;
    };
    let Some(Value::Object(report)) = wanted.get_mut("report") else {
        return;
    };
    let Some(Value::Object(shards)) = report.get_mut("shards") else {
        return;
    };
    let names: Vec<String> = shards.iter().map(|(name, _)| name.to_string()).collect();
    for name in names {
        let record = written.get(&format!("evidence/shards/{name}/identity.json"));
        if let (Some(record), Some(Value::Object(entry))) = (record, shards.get_mut(&name))
            && let Some(Value::Object(inputs)) = entry.get_mut("inputs")
        {
            inputs.insert("identity.json", Value::String(hexdigest(record).into()));
        }
    }
    let manifest = shard_manifest(shards);
    if let Some(Value::Object(receipt)) = wanted.get_mut("receipt")
        && let Some(Value::Object(inputs)) = receipt.get_mut("inputs")
        && inputs.get("quint-shards.json").is_some()
    {
        inputs.insert(
            "quint-shards.json",
            Value::String(hexdigest(manifest.as_bytes()).into()),
        );
    }
}

fn git(top: &Path, environ: &Environ, args: &[&OsStr]) {
    let child = git_spawned(environ, |git| {
        git.arg("-C")
            .arg(top)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .expect("git starts");
    let output = process::captured_within(child, GIT_LIMIT, &Interrupt::new())
        .expect("no signal is recorded")
        .expect("the capture ends")
        .expect("git ends within the bound");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// `Built` holds a row's scratch directory, the bytes of each file it made and the environment
/// the row's Git start and receipt read.
pub(super) struct Built {
    pub(super) scratch: Scratch,
    pub(super) written: BTreeMap<String, Vec<u8>>,
    pub(super) environ: Environ,
}

pub(super) fn built(row: &Object) -> Built {
    let scratch = Scratch::new("judge-quint-derive");
    let written = made(&scratch.0, get(row, "files"));
    let mut environ: Environ = vec![
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("GIT_CEILING_DIRECTORIES".into(), scratch.0.clone().into()),
    ];
    for (name, value) in object(get(row, "environ")).iter() {
        environ.push((
            name.to_os().expect("a variable's name"),
            Text::from(string(value))
                .to_os()
                .expect("a variable's value"),
        ));
    }
    if flag(get(row, "git")) {
        let top = scratch.0.join("top");
        git(&top, &environ, &[OsStr::new("init"), OsStr::new("-q")]);
        let mut args = vec![OsStr::new("add"), OsStr::new("--")];
        let tracked: Vec<&str> = written
            .keys()
            .filter_map(|path| path.strip_prefix("top/"))
            .collect();
        args.extend(tracked.iter().map(OsStr::new));
        git(&top, &environ, &args);
    }
    Built {
        scratch,
        written,
        environ,
    }
}

pub(super) struct Made {
    pub(super) fails: bool,
}

impl RunnerView for Made {
    fn command(
        &self,
        case: &Case,
        quint: &Path,
        directory: &Path,
        _port: Option<u16>,
    ) -> Result<Vec<Text>, Error> {
        let word = match case.fields().command {
            Command::Tlc => "tlc",
            _ => "typecheck",
        };
        let model = directory.join(string(get(runner(), "model_name")));
        Ok(vec![
            Text::from_os(quint.as_os_str()),
            Text::from(word),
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
        if log != string(get(runner(), "log")) {
            let refusal = string(get(runner(), "refusal"));
            return Err(Error::Runtime(
                refusal.replace("<name>", &case.fields().name),
            ));
        }
        let mut facts = Object::new();
        if case.fields().command == Command::Tlc {
            facts.insert("states", get(runner(), "states").clone());
        }
        Ok(facts)
    }

    fn constants(&self, _case: &Case) -> Result<Object, Error> {
        if self.fails {
            return Err(Error::Runtime(
                string(get(runner(), "constants_refusal")).to_owned(),
            ));
        }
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

pub(super) fn cases() -> Vec<Case> {
    array(get(runner(), "cases"))
        .iter()
        .map(object)
        .map(|recorded| {
            let mut fields = CaseFields::new(string(get(recorded, "name")));
            if string(get(recorded, "command")) == "tlc" {
                fields.command = Command::Tlc;
                fields.invariant = Some(string(get(recorded, "invariant")).to_owned());
            } else {
                fields.command = Command::Typecheck;
            }
            Case::try_from(fields).expect("a recorded case validates")
        })
        .collect()
}

fn given(row: &Object) -> Option<Run> {
    let run = match get(row, "run") {
        Value::Null => return None,
        run => object(run),
    };
    let named = |key: &str| run.get(key).map(|value| Text::from(string(value)));
    let run = shard_run(
        named("GITHUB_RUN_ID").as_ref(),
        named("GITHUB_RUN_ATTEMPT").as_ref(),
        named("QUINT_HOST_RUN").as_ref(),
    );
    Some(run.expect("a recorded run"))
}

/// `expected` fills in the scratch directory and replaces each string of the form `<sha256:PATH>`
/// by the digest of the bytes the row wrote at PATH.
fn expected(value: &Value, scratch: &Path, written: &BTreeMap<String, Vec<u8>>) -> Value {
    match value {
        Value::String(text) => {
            let text = filled(text.to_str().expect("a recorded text is UTF-8"), scratch);
            match text
                .strip_prefix("<sha256:")
                .and_then(|rest| rest.strip_suffix('>'))
            {
                Some(path) => Value::String(Text::from(hexdigest(&written[path]))),
                None => Value::String(Text::from(text)),
            }
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| expected(item, scratch, written))
                .collect(),
        ),
        Value::Object(members) => {
            let mut filled = Object::new();
            for (key, item) in members.iter() {
                filled.insert(key.clone(), expected(item, scratch, written));
            }
            Value::Object(filled)
        }
        other => other.clone(),
    }
}

fn raised(error: &Error) -> Value {
    let mut object = Object::new();
    match error {
        Error::Refusal(refusal) => {
            object.insert("class", Value::String("Refusal".into()));
            object.insert(
                "code",
                Value::Integer(u64::from(refusal.code().exit()).into()),
            );
            object.insert("completion", Value::String(refusal.completion().into()));
            object.insert("sentence", Value::String(refusal.reason().into()));
        }
        other => {
            object.insert("class", Value::String(format!("{other:?}").into()));
            object.insert("sentence", Value::String(other.to_string().into()));
        }
    }
    Value::Object(object)
}

/// The part of a recorded sentence through its first colon and space, which a stated difference of
/// words leaves equal.
fn lead(sentence: &str) -> &str {
    sentence
        .find(": ")
        .map_or(sentence, |end| &sentence[..end + 2])
}

/// `worded` replaces the text at `keys` of `found` and `wanted` by one placeholder once the found
/// text starts with `lead` of the wanted text and holds at least one more byte.
fn worded(found: &mut Value, wanted: &mut Value, keys: &[&[&str]], label: &str) {
    for path in keys {
        let (mut at_found, mut at_wanted) = (&mut *found, &mut *wanted);
        for key in &path[..path.len() - 1] {
            at_found = object_mut(at_found).get_mut(key).expect("a found member");
            at_wanted = object_mut(at_wanted).get_mut(key).expect("a wanted member");
        }
        let last = path[path.len() - 1];
        let found_text = object_mut(at_found).get_mut(last).expect("a found member");
        let wanted_text = object_mut(at_wanted)
            .get_mut(last)
            .expect("a wanted member");
        let (Value::String(found_words), Value::String(wanted_words)) =
            (&*found_text, &*wanted_text)
        else {
            assert_eq!(found_text, wanted_text, "{label}: {path:?}");
            continue;
        };
        let wanted_lead = lead(wanted_words.to_str().expect("UTF-8")).to_owned();
        let found_words = found_words.to_str().expect("UTF-8");
        assert!(
            found_words.starts_with(&wanted_lead)
                && (found_words.len() > wanted_lead.len()
                    || found_words == wanted_words.to_str().expect("UTF-8")),
            "{label}: {found_words} for {wanted_lead}"
        );
        *found_text = Value::String("<words>".into());
        *wanted_text = Value::String("<words>".into());
    }
}

fn object_mut(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{other:?} is no object"),
    }
}

const REASONS: [&[&str]; 4] = [
    &["report", "reason"],
    &["receipt", "detail"],
    &["receipt", "selection", "reason"],
    &["sentence"],
];

/// `replay` builds the row's tree, calls `derive` with the recorded runner and the row's revision,
/// pin mode, run and working directory, then `pins`, and holds each result to the recorded one.
fn replay(row: &Object) {
    replay_beside(row, &[]);
}

fn replay_beside(row: &Object, retained: &[(&str, &str)]) {
    let label = format!(
        "{} ({})",
        string(get(row, "change")),
        string(get(row, "case"))
    );
    let Built {
        scratch,
        written,
        environ,
    } = built(row);
    let root = scratch.0.as_path();
    let (top, evidence) = (root.join("top"), root.join("evidence"));
    for (name, text) in retained {
        std::fs::write(evidence.join(name), text).expect("the retained file is written");
    }
    let cases = cases();
    let constants = get(runner(), "runner_constants").clone();
    let side = Runner::new(&cases, &constants);
    let view = Made {
        fails: !matches!(get(row, "runner"), Value::Null),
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
    let run = given(row);
    let directory = PathBuf::from(filled(string(get(row, "cwd")), root));
    let derived = derive(
        &view,
        &top,
        &top,
        &evidence,
        revision.as_ref(),
        pinned,
        run.as_ref(),
        side,
        &environ,
        &directory,
    );
    let mut found = match derived {
        Ok((report, receipt)) => {
            let mut found = Object::new();
            found.insert("report", report);
            found.insert("receipt", receipt);
            Value::Object(found)
        }
        Err(error) => {
            let mut found = Object::new();
            found.insert("raised", raised(&error));
            Value::Object(found)
        }
    };
    let mut wanted = expected(get(row, "derived"), root, &written);
    rebound(&mut wanted, &written);
    let words = matches!(get(row, "difference"), Value::String(_));
    if words && object(&wanted).get("report").is_some() {
        worded(&mut found, &mut wanted, &REASONS[..3], &label);
    }
    assert_eq!(
        json::line_sorted(&found),
        json::line_sorted(&wanted),
        "{label}"
    );
    let pinned = pins(
        &view,
        &top,
        &top,
        &evidence,
        revision.as_ref(),
        side,
        &environ,
        &directory,
    );
    let mut found = match pinned {
        Ok(text) => {
            let mut found = Object::new();
            found.insert("text", Value::String(text.into()));
            Value::Object(found)
        }
        Err(error) => raised(&error),
    };
    let mut wanted = expected(get(row, "pins"), root, &written);
    if let Some(raised) = object(&wanted).get("raised").cloned() {
        wanted = raised;
        if words {
            worded(&mut found, &mut wanted, &REASONS[3..], &label);
        }
    }
    assert_eq!(
        json::line_sorted(&found),
        json::line_sorted(&wanted),
        "{label}: pins"
    );
}

fn replayed(kind: &str, credited: bool) {
    let found: Vec<&Object> = rows()
        .filter(|row| string(get(row, "kind")) == kind)
        .filter(|row| {
            let report = object(get(row, "derived")).get("report");
            let code = report.map(|report| get(object(report), "code").clone());
            (code == Some(Value::Integer(0u64.into()))) == credited
        })
        .collect();
    assert!(!found.is_empty(), "no row of {kind} credits {credited}");
    for row in found {
        replay(row);
    }
}

#[test]
fn a_credited_single_run_gives_the_recorded_report_receipt_and_pins() {
    replayed("single", true);
}

#[test]
fn a_refused_single_run_gives_the_recorded_report_receipt_and_pins_refusal() {
    replayed("single", false);
}

#[test]
fn a_credited_join_gives_the_manifest_provenance_and_one_kind_of_run() {
    replayed("github", true);
    replayed("host", true);
}

#[test]
fn a_refused_join_keeps_the_shards_that_passed_and_names_the_run_it_read() {
    replayed("github", false);
    replayed("host", false);
}

#[test]
fn a_join_beside_the_pins_and_manifest_of_an_earlier_join_gives_the_recorded_report_and_receipt() {
    let retained = [
        ("pins.txt", "- an earlier join's pin\n"),
        ("quint-shards.json", "{\"an earlier join's\": {}}\n"),
    ];
    let joins: Vec<&Object> = rows()
        .filter(|row| matches!(string(get(row, "kind")), "github" | "host"))
        .collect();
    assert!(
        joins.len() >= 4,
        "the document holds credited and refused joins"
    );
    for row in joins {
        replay_beside(row, &retained);
    }
}

#[test]
fn every_row_is_replayed_and_names_a_stated_difference_or_none() {
    for row in rows() {
        let label = string(get(row, "change"));
        assert!(
            matches!(string(get(row, "kind")), "single" | "github" | "host"),
            "{label}"
        );
        match get(row, "difference") {
            Value::Null => {}
            said => assert_eq!(string(said), "words", "{label}"),
        }
    }
    let source = include_str!("derive_tests.rs");
    assert!(!source.contains(concat!("#[", "ignore")));
}

#[test]
fn the_recorded_head_names_its_commit_release_program_and_blobs() {
    let head = object(get(&DOCUMENT, "recorded"));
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
        [
            "scripts/judge-quint.py",
            "verification/quint/expected.json",
            "scripts/judge-kani.py",
            "scripts/judge-genmc.py",
            "scripts/judge-verus.py",
            "scripts/judge-rc11.py"
        ]
    );
    assert!(string(get(head, "program")).contains("class Runner"));
}

/// A join's receipt binds the provenance lines and the manifest by the digests of the texts the join
/// wrote, and a single run's receipt binds its `pins.txt` by the bytes read.
#[test]
fn a_joins_pins_and_manifest_are_bound_by_the_digests_of_their_texts() {
    let joined = row("a credited join of a github run");
    let receipt = object(get(object(get(joined, "derived")), "receipt"));
    let inputs = object(get(receipt, "inputs"));
    let lines: Vec<&str> = array(get(object(get(receipt, "tool")), "provenance"))
        .iter()
        .map(string)
        .collect();
    let mut text = lines.join("\n");
    text.push('\n');
    assert_eq!(string(get(inputs, "pins.txt")), hexdigest(text.as_bytes()));
    assert!(inputs.get("quint-shards.json").is_some());
    let single = row("a credited single run");
    let receipt = object(get(object(get(single, "derived")), "receipt"));
    assert_eq!(
        string(get(object(get(receipt, "inputs")), "pins.txt")),
        "<sha256:evidence/pins.txt>"
    );
}

struct Leaving<'a> {
    made: Made,
    gone: &'a [PathBuf],
    with: Option<&'a [u8]>,
}

impl RunnerView for Leaving<'_> {
    fn command(
        &self,
        case: &Case,
        quint: &Path,
        directory: &Path,
        port: Option<u16>,
    ) -> Result<Vec<Text>, Error> {
        self.made.command(case, quint, directory, port)
    }

    fn inputs(&self, case: &Case) -> Result<Vec<(String, String)>, Error> {
        self.made.inputs(case)
    }

    fn judge(&self, case: &Case, log: &str, returncode: &Integer) -> Result<Object, Error> {
        for path in self.gone {
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => panic!("{}: {error}", path.display()),
            }
            if let Some(bytes) = self.with {
                File::options()
                    .write(true)
                    .create_new(true)
                    .mode(0o644)
                    .open(path)
                    .and_then(|mut file| file.write_all(bytes))
                    .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            }
        }
        self.made.judge(case, log, returncode)
    }

    fn constants(&self, case: &Case) -> Result<Object, Error> {
        self.made.constants(case)
    }

    fn replays(&self, case: &Case) -> Result<bool, Error> {
        self.made.replays(case)
    }

    fn replay_traces(&self) -> u64 {
        self.made.replay_traces()
    }

    fn replay_actions(&self) -> Result<Vec<String>, Error> {
        self.made.replay_actions()
    }

    fn samples(&self) -> String {
        self.made.samples()
    }

    fn witnesses(&self) -> Result<Vec<String>, Error> {
        self.made.witnesses()
    }
}

const REGISTRY: &str = "verification/quint/expected.json";

fn declared(scratch: &Path, bytes: &[u8]) -> PathBuf {
    let at = scratch.join("declared");
    let path = at.join(REGISTRY);
    directory(path.parent().expect("a file has a parent"));
    File::options()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    at
}

fn padded(directory: &Path) -> PathBuf {
    let length = directory.as_os_str().len() + 4200;
    padded_to(directory, length)
}

fn padded_to(directory: &Path, length: usize) -> PathBuf {
    let mut spelled = directory.as_os_str().to_owned();
    while spelled.len() + 2 <= length {
        spelled.push("/.");
    }
    if spelled.len() < length {
        spelled.push("/");
    }
    assert_eq!(spelled.len(), length);
    PathBuf::from(spelled)
}

fn derived_under(
    built: &Built,
    registry: &Path,
    evidence: &Path,
    view: &impl RunnerView,
) -> (Object, Object) {
    let root = built.scratch.0.as_path();
    let top = root.join("top");
    let cases = cases();
    let constants = get(runner(), "runner_constants").clone();
    let revision = Text::from("f".repeat(40));
    let (report, receipt) = derive(
        view,
        &top,
        registry,
        evidence,
        Some(&revision),
        Pinned::Checked,
        None,
        Runner::new(&cases, &constants),
        &built.environ,
        root,
    )
    .expect("the evidence is judged");
    let inputs = object(get(object(&receipt), "inputs")).clone();
    (object(&report).clone(), inputs)
}

fn digest_at(inputs: &Object, name: &str) -> Option<String> {
    inputs.get(name).map(|digest| string(digest).to_owned())
}

#[test]
fn the_receipt_binds_the_bytes_the_first_turn_read_of_files_that_leave_before_the_second() {
    for with in [None, Some(&b"replaced\n"[..])] {
        let built = built(row("a credited single run"));
        let root = built.scratch.0.as_path();
        let registry = declared(root, &built.written["top/verification/quint/expected.json"]);
        std::fs::remove_file(root.join("top").join(REGISTRY)).expect("the checkout's copy goes");
        let gone = [
            registry.join(REGISTRY),
            root.join("evidence/results.json"),
            root.join("top/quint/made.qnt"),
        ];
        let view = Leaving {
            made: Made { fails: false },
            gone: &gone,
            with,
        };
        let (report, inputs) = derived_under(&built, &registry, &root.join("evidence"), &view);
        assert_eq!(get(&report, "verdict"), &Value::String("credited".into()));
        for path in &gone {
            let now = std::fs::read(path).ok();
            assert_eq!(now.as_deref(), with, "{}", path.display());
        }
        let bound = [
            (REGISTRY, "top/verification/quint/expected.json"),
            ("results.json", "evidence/results.json"),
            ("quint/made.qnt", "top/quint/made.qnt"),
        ];
        let found: Vec<(&str, Option<String>)> = bound
            .iter()
            .map(|(name, _)| (*name, digest_at(&inputs, name)))
            .collect();
        let wanted: Vec<(&str, Option<String>)> = bound
            .iter()
            .map(|(name, written)| (*name, Some(hexdigest(&built.written[*written]))))
            .collect();
        assert_eq!(found, wanted, "{with:?}");
    }
}

#[test]
fn a_registry_directory_spelled_past_path_max_is_judged_and_bound_as_its_plain_spelling() {
    let built = built(row("a credited single run"));
    let root = built.scratch.0.as_path();
    let bytes = &built.written["top/verification/quint/expected.json"];
    let registry = declared(root, bytes);
    let view = Made { fails: false };
    let evidence = root.join("evidence");
    let plain = derived_under(&built, &registry, &evidence, &view);
    assert_eq!(get(&plain.0, "verdict"), &Value::String("credited".into()));
    assert_eq!(digest_at(&plain.1, REGISTRY), Some(hexdigest(bytes)));
    let long = derived_under(&built, &padded(&registry), &evidence, &view);
    assert_eq!(long.0, plain.0);
    assert_eq!(digest_at(&long.1, REGISTRY), digest_at(&plain.1, REGISTRY));
    let unread = Scratch::new("judge-quint-derive-unread");
    let registry = declared(&unread.0, b"no json\n");
    let (report, inputs) = derived_under(&built, &padded(&registry), &evidence, &view);
    assert_eq!(
        get(&report, "verdict"),
        &Value::String("tool failure".into())
    );
    let reason = string(get(&report, "reason"));
    assert!(reason.ends_with(": expected a value at byte 0"), "{reason}");
    assert_eq!(digest_at(&inputs, REGISTRY), Some(hexdigest(b"no json\n")));
}

#[test]
fn an_evidence_directory_spelled_past_path_max_below_its_files_is_judged_as_its_plain_spelling() {
    let built = built(row("a credited single run"));
    let root = built.scratch.0.as_path();
    let (top, evidence) = (root.join("top"), root.join("evidence"));
    let view = Made { fails: false };
    let plain = derived_under(&built, &top, &evidence, &view);
    assert_eq!(get(&plain.0, "verdict"), &Value::String("credited".into()));
    let long = padded_to(&evidence, 4086);
    assert!(long.join("shards").as_os_str().len() < 4096);
    assert!(long.join("report.json").as_os_str().len() >= 4096);
    assert_eq!(derived_under(&built, &top, &long, &view), plain);
}

#[test]
fn a_listed_link_to_a_regular_file_refuses_the_receipt_and_a_dangling_one_is_left_out() {
    for dangling in [false, true] {
        let built = built(row("no identity.json"));
        let root = built.scratch.0.as_path();
        let top = root.join("top");
        let (model, kept) = (top.join("quint/made.qnt"), root.join("kept.qnt"));
        std::fs::rename(&model, &kept).expect("the model moves");
        std::os::unix::fs::symlink(&kept, &model).expect("the link is made");
        if dangling {
            std::fs::remove_file(&kept).expect("the link's target goes");
        }
        let (report, inputs) =
            derived_under(&built, &top, &root.join("evidence"), &Made { fails: false });
        let reason = string(get(&report, "reason"));
        assert!(digest_at(&inputs, "quint/check.py").is_some(), "{inputs:?}");
        if dangling {
            assert!(reason.contains("evidence/identity.json"), "{reason}");
            assert!(digest_at(&inputs, "Cargo.toml").is_some(), "{inputs:?}");
        } else {
            assert!(
                reason.ends_with("quint/made.qnt is a symbolic link"),
                "{reason}"
            );
            assert_eq!(digest_at(&inputs, "Cargo.toml"), None);
        }
    }
}
