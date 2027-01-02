#![cfg(target_os = "linux")]

//! For non-null `port`, `canonical` requires `--server-endpoint` to equal
//! `127.0.0.1:<port>` before masking the port number in both fields.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;

use crate::quint_check::{
    Outcome, WITHIN, checkout, ended, head_read, observed, scratch, tool, tree,
};
use crate::restart::{bounded, executable, waitable};

const FROZEN: &str = "7592e8ab22ec6810fe3fce64e2ad1d23224842c1";
const RUNNER: &str = "8747df080ea10438b2836b802fe1524cc37038d0";

/// Each tuple identifies a refused run by family, case name, and declared state count.
const SHORT_TRACES: [(&str, &str, usize); 3] = [
    ("creation", "creation-run-create-then-replay-reached", 10),
    ("creation", "creation-run-racing-creations-reached", 14),
    ("creation", "creation-run-attach-once-reached", 13),
];

/// The states of the shortest trace to each witness of the session model, recorded from one-worker runs
/// of the pinned checker. A reach case of the session family holds its witness's count as a floor.
const LEAST_TRACES: &str = include_str!("../src/quint_check/session_least_recorded.json");

/// The declared paths serve as exact keys in the recorded blob map.
#[derive(Clone, Copy)]
pub(crate) struct Sources<'a> {
    pub(crate) module_path: &'a str,
    pub(crate) module_blob: &'a str,
    pub(crate) model_path: &'a str,
    pub(crate) model_blob: &'a str,
}

#[derive(Clone, Copy)]
pub(crate) struct Refusal<'a> {
    pub(crate) id: &'a str,
    pub(crate) exit: i32,
    pub(crate) python_exception: Option<&'a str>,
}

const fn runtime_error(id: &str) -> Refusal<'_> {
    Refusal {
        id,
        exit: 1,
        python_exception: Some("RuntimeError"),
    }
}

const REFUSALS: &[Refusal<'_>] = &[
    runtime_error("typecheck-error"),
    runtime_error("child-nonzero"),
    runtime_error("unordered-violation"),
    runtime_error("short-search"),
];

pub(super) fn object(value: &Value) -> &Object {
    let Value::Object(value) = value else {
        panic!("expected an object")
    };
    value
}

pub(super) fn member<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("missing fixture member {key}"))
}

pub(super) fn text(value: &Value) -> &str {
    let Value::String(value) = value else {
        panic!("expected text")
    };
    value.to_str().expect("fixture text is UTF-8")
}

pub(super) fn array(value: &Value) -> &[Value] {
    let Value::Array(value) = value else {
        panic!("expected an array")
    };
    value
}

fn code(value: &Value) -> i32 {
    let Value::Integer(value) = value else {
        panic!("expected an exit or port integer")
    };
    value.to_string().parse().expect("integer fits i32")
}

fn names(row: &Object) -> Vec<&str> {
    array(member(row, "names")).iter().map(text).collect()
}

fn canonical(results: &str) -> (String, BTreeMap<String, u16>) {
    let Value::Object(mut record) = json::parse_unique(results).expect("strict result JSON") else {
        panic!("expected a result record")
    };
    let Some(Value::Array(results)) = record.get_mut("results") else {
        panic!("missing results")
    };
    let mut ports = BTreeMap::new();
    for entry in results {
        let Value::Object(row) = entry else {
            panic!("expected a case result")
        };
        let port = member(row, "port");
        if port == &Value::Null {
            continue;
        }
        let port = u16::try_from(code(port)).expect("the result port fits u16");
        assert_ne!(port, 0);
        let case = text(member(row, "case")).to_owned();
        assert!(ports.insert(case, port).is_none(), "duplicate TLC result");
        let Some(Value::Array(argv)) = row.get_mut("command") else {
            panic!("missing argv")
        };
        let at = argv
            .iter()
            .position(|word| text(word) == "--server-endpoint")
            .expect("TLC endpoint")
            + 1;
        assert_eq!(text(&argv[at]), format!("127.0.0.1:{port}"));
        argv[at] = Value::String("127.0.0.1:{port}".into());
        row.insert("port", Value::String("{port}".into()));
    }
    (json::text_sorted(&Value::Object(record)), ports)
}

pub(super) fn authority(record: &Object, sources: Sources<'_>) -> bool {
    let info = object(member(record, "recorded"));
    let blobs = object(member(info, "blobs"));
    text(member(info, "commit")) == FROZEN
        && text(member(info, "python")) == "3.9.25"
        && blobs.len()
            == if sources.module_path == "quint/check.py" {
                2
            } else {
                3
            }
        && text(member(blobs, "quint/check.py")) == RUNNER
        && blobs
            .get(sources.module_path)
            .is_some_and(|value| text(value) == sources.module_blob)
        && blobs
            .get(sources.model_path)
            .is_some_and(|value| text(value) == sources.model_blob)
}

fn required_rows(record: &Object, refusals: &[Refusal<'_>]) -> bool {
    let ids: Vec<_> = names(record)
        .into_iter()
        .map(|name| format!("run-{name}"))
        .chain(refusals.iter().map(|rule| rule.id.to_owned()))
        .collect();
    array(member(record, "rows"))
        .iter()
        .map(|row| text(member(object(row), "id")))
        .eq(ids.iter().map(String::as_str))
}

/// The digest covers the child's exit status and log after row overrides for each refusal row and each
/// run row that [`pinned`] names for the recording's family.
fn refusal_stimuli(record: &Object) -> String {
    let pinned = record.get("family").map(text).map(pinned);
    let pinned = pinned.unwrap_or_default();
    let probes = array(member(record, "rows"))
        .iter()
        .filter_map(|row| {
            let row = object(row);
            let id = member(row, "id");
            if text(id)
                .strip_prefix("run-")
                .is_some_and(|name| !pinned.contains_key(name))
            {
                return None;
            }
            let selected = array(member(row, "names"));
            let [name] = selected else {
                panic!("a refusal selects one case");
            };
            let stimulus = row
                .get("override")
                .unwrap_or_else(|| member(object(member(record, "logs")), text(name)));
            Some(Value::Array(vec![
                id.clone(),
                name.clone(),
                stimulus.clone(),
            ]))
        })
        .collect();
    let mut frame = Object::new();
    frame.insert("quint", member(record, "quint").clone());
    frame.insert("cargo", record.get("cargo").cloned().unwrap_or(Value::Null));
    frame.insert("refusals", Value::Array(probes));
    hexdigest(json::line_sorted(&Value::Object(frame)).as_bytes())
}

pub(super) fn exclusive(path: &Path, data: &[u8]) {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap()
        .write_all(data)
        .unwrap();
}

fn cargo_script(record: &Object) -> Option<&str> {
    record
        .get("cargo")
        .filter(|value| **value != Value::Null)
        .map(text)
}

fn cargo_for<'a>(record: &'a Object, selected: &str) -> Result<Option<&'a str>, &'static str> {
    let id = format!("run-{selected}");
    let row = array(member(record, "rows"))
        .iter()
        .map(object)
        .find(|row| text(member(row, "id")) == id)
        .ok_or("the selected case has no passing recording")?;
    let results = array(member(object(member(row, "results")), "results"));
    if results.is_empty() && code(member(row, "code")) == 1 {
        return Ok(None);
    }
    let [result] = results else {
        return Err("the passing recording has no single result");
    };
    let words = array(member(object(result), "command"));
    if words.first().is_some_and(|word| text(word) == "test") {
        return cargo_script(record)
            .map(Some)
            .ok_or("Cargo replay has no recorded relay");
    }
    Ok(None)
}

fn cargo_tripwire(root: &Path) {
    executable(
        &root.join("bin/cargo"),
        "#!/bin/sh\necho 'unexpected Cargo start' >&2\nexit 99\n",
    );
}

fn install_cargo(root: &Path, name: &str, script: &str, command: &mut Command) {
    executable(&root.join("bin/cargo"), script);
    command
        .env("QUINT_REPLAY_ROOT", root)
        .env("QUINT_REPLAY_CASE", name);
}

fn run(top: &Path, record: &Object, row: &Object, selected: &[&str]) -> Outcome {
    let directory = scratch(text(member(record, "quint")));
    let root = &directory.0;
    executable(
        &root.join("bin/git"),
        &head_read(text(member(record, "git"))),
    );
    executable(
        &root.join("bin/python3"),
        "#!/bin/sh\necho 'unexpected Python bridge' >&2\nexit 99\n",
    );
    let logs = object(member(record, "logs"));
    let storage = root.join("logs");
    fs::create_dir(&storage).unwrap();
    for name in selected {
        let [status, log] = array(row.get("override").unwrap_or_else(|| member(logs, name))) else {
            panic!("a case log has one exit status and text")
        };
        let status = code(status);
        assert!((0..=255).contains(&status));
        exclusive(&storage.join(format!("{name}.log")), text(log).as_bytes());
        exclusive(
            &storage.join(format!("{name}.exit")),
            format!("{status}\n").as_bytes(),
        );
    }
    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
    let own = checkout(root);
    let mut cmd = tool(if top == tree() { &own } else { top });
    let mut path = root.join("bin").into_os_string();
    path.push(":/usr/bin:/bin");
    cmd.arg("--quint")
        .arg(root.join("quint"))
        .args(["--workers", "2"]);
    for name in selected {
        cmd.args(["--case", name]);
    }
    cmd.arg("--output")
        .arg(root.join("out"))
        .current_dir(root)
        .env_clear()
        .env("PATH", path)
        .env("LC_ALL", "C.UTF-8")
        .env("QUINT_HOME", root)
        .env("TLA_TOOLS_JAR", root.join("tla2tools.jar"))
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let [name] = selected else {
        panic!("one case selects the child relay");
    };
    match cargo_for(record, name).unwrap() {
        Some(script) => install_cargo(root, name, script, &mut cmd),
        None => cargo_tripwire(root),
    }
    let mut found = observed(bounded(cmd, WITHIN), root);
    let bin = format!("out/{name}/bin/");
    if found.files.remove(&format!("{bin}java")).is_some() {
        assert!(found.files.remove(&bin).is_some(), "{name}");
        let results = found.files.get_mut("out/results.json");
        let results = results.expect("a temporal case's results");
        let jar = format!("\"tools_jar\": \"{}\", ", hexdigest(b""));
        let passed = usize::from(!results.contains("\"results\": []"));
        assert_eq!(results.matches(&jar).count(), passed, "{name}: {results}");
        *results = results.replace(&jar, "");
        let copy = found.files.remove("out/tla2tools.jar");
        assert_eq!(copy.as_deref(), Some(""), "{name}");
    }
    found
}

fn logged(
    contents: &str,
    frozen: Option<&str>,
    expected: Option<u16>,
    cargo: bool,
) -> Result<bool, &'static str> {
    let relayed = cargo && frozen.is_some_and(|frozen| frozen.starts_with("arg=test\n"));
    let locked = contents.starts_with("arg=test\narg=--locked\n");
    let mut wanted = frozen.unwrap_or_default().split_inclusive('\n');
    let mut same = frozen.is_some();
    let mut endpoint = false;
    let mut observed = None;
    for (at, line) in contents.split_inclusive('\n').enumerate() {
        let read = if endpoint {
            let port: u16 = line
                .strip_prefix("arg=127.0.0.1:")
                .and_then(|line| line.strip_suffix('\n'))
                .and_then(|port| port.parse().ok())
                .filter(|port| *port != 0)
                .ok_or("invalid logged TLC endpoint")?;
            if observed.replace(port).is_some() {
                return Err("duplicate logged TLC endpoint");
            }
            "arg=127.0.0.1:{port}\n"
        } else {
            line
        };
        endpoint = line == "arg=--server-endpoint\n";
        if !(relayed && locked && at == 1) {
            same &= wanted.next() == Some(read);
        }
    }
    if endpoint {
        return Err("missing logged TLC endpoint argument");
    }
    if expected.is_some() && expected != observed {
        return Err("logged TLC endpoint differs from result port");
    }
    if relayed && !locked {
        return Err("Cargo --locked immediately after test");
    }
    Ok(same && wanted.next().is_none())
}

pub(super) fn comparison(row: &Object, found: &Outcome, cargo: bool) -> Result<(), &'static str> {
    if found.code != Some(code(member(row, "code"))) {
        return Err("exit");
    }
    if found.out != text(member(row, "stdout")) {
        return Err("stdout");
    }
    if found.err != text(member(row, "stderr")) {
        return Err("stderr and refusal");
    }
    if !found.made {
        return Err("output directory");
    }
    let results = found
        .files
        .get("out/results.json")
        .ok_or("missing results.json")?;
    let (results, mut ports) = canonical(results);
    if results != json::text_sorted(member(row, "results")) {
        return Err("results.json");
    }
    let recorded: BTreeMap<_, _> = object(member(row, "files"))
        .iter()
        .map(|(name, data)| (name.to_str().unwrap(), text(data)))
        .collect();
    let (mut compared, mut same) = (0, true);
    for (name, contents) in &found.files {
        let tail = name
            .strip_prefix("out/")
            .expect("output relative to scratch");
        if tail.is_empty() || tail == "results.json" {
            continue;
        }
        let frozen = recorded.get(tail).copied();
        same &= if tail.ends_with(".qnt") {
            frozen == Some(hexdigest(contents.as_bytes()).as_str())
        } else if let Some(case) = tail.strip_suffix("/quint.log") {
            logged(contents, frozen, ports.remove(case), cargo)?
        } else {
            frozen == Some(contents.as_str())
        };
        compared += 1;
    }
    if !ports.is_empty() {
        return Err("missing TLC log for recorded result port");
    }
    if !same || compared != recorded.len() {
        return Err("output entries or bytes");
    }
    Ok(())
}

/// The runner's judge counts one trace state per `HEADER` match.
static HEADER: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?m)^State \d+: ").expect("a pattern"));

fn trace_refusal(name: &str, held: usize, declared: &str) -> Option<String> {
    if held < 2 {
        return Some(format!("{name}: the violation holds in the initial state"));
    }
    (held.to_string() != declared).then(|| {
        format!(
            "{name}: the violation's trace holds {held} states, not states 1 to {declared} in order"
        )
    })
}

/// Each witness of the session model with the states of its shortest trace, in the model's order, as the
/// recorded runs gave them.
pub(crate) fn least_traces() -> Vec<(String, usize)> {
    let recorded = json::parse_unique(LEAST_TRACES).expect("the recorded traces parse");
    let trace = |row: &Value| {
        let [witness, states] = array(row) else {
            panic!("a row holds a witness and its states")
        };
        let states = usize::try_from(code(states)).expect("a trace holds states");
        (text(witness).to_owned(), states)
    };
    let traces = array(member(object(&recorded), "traces"));
    traces.iter().map(trace).collect()
}

/// The run rows of the session recording that hold the runner's refusal of their two-state log under a
/// reach case's floor, each with the judge's sentence: the row of each witness whose recorded shortest
/// trace holds more than two states. The session family binds no `BOUND`, so the sentence names the
/// log's own count as its upper limit. A recording of another family holds no such row.
fn floored(family: &str) -> BTreeMap<String, String> {
    let refused = |(witness, least): (String, usize)| {
        let name = format!("reach-{witness}");
        let reason = format!(
            "{name}: the violation's trace holds 2 states labelled ['1', '2'], not states 1 to N in \
             order with {} < N <= 2",
            least - 1
        );
        (name, reason)
    };
    let traces = least_traces().into_iter();
    let traces = traces.filter(|(_, least)| family == "session" && *least > 2);
    traces.map(refused).collect()
}

/// The run rows of `family` whose two-state log holds another count than the exact trace their case
/// declares, each with the refusal's sentence: the rows of [`SHORT_TRACES`].
fn exact(family: &str) -> BTreeMap<String, String> {
    SHORT_TRACES
        .iter()
        .filter(|(of, ..)| *of == family)
        .filter_map(|(_, name, declared)| {
            let reason = trace_refusal(name, 2, &declared.to_string())?;
            Some(((*name).to_owned(), reason))
        })
        .collect()
}

/// The run rows of `family` that hold the runner's refusal of their two-state log, each with the
/// refusal's sentence: the rows of [`exact`] and those of [`floored`].
fn pinned(family: &str) -> BTreeMap<String, String> {
    let mut pinned = exact(family);
    pinned.extend(floored(family));
    pinned
}

fn short_traces(top: &Path, family: &str, record: &Object) -> BTreeMap<String, String> {
    let cases = kestrike_tools::quint_check::DISPATCH
        .cases(&top.join("quint"))
        .unwrap();
    let declared: BTreeMap<&str, String> = cases
        .iter()
        .map(|case| case.fields())
        .filter(|f| f.family == family)
        .filter_map(|f| Some((f.name.as_str(), f.trace.as_ref()?.to_string())))
        .collect();
    let logs = object(member(record, "logs"));
    let short = |row: &Value| {
        let row = object(row);
        let name = text(member(row, "id")).strip_prefix("run-")?;
        let declared = declared.get(name)?;
        let [_, log] = array(row.get("override").or_else(|| logs.get(name))?) else {
            panic!("a case log has one exit status and text")
        };
        let held = HEADER.find_iter(text(log)).count();
        trace_refusal(name, held, declared).map(|reason| (name.to_owned(), reason))
    };
    array(member(record, "rows"))
        .iter()
        .filter_map(short)
        .collect()
}

/// The run rows of `family` that hold a refusal by length, each with its sentence. The rows whose log
/// differs from the exact trace their case declares must be those of [`exact`]; the rows of [`floored`]
/// join them, and the run of each row holds it to the runner's own end.
fn departed(top: &Path, family: &str, record: &Object) -> Result<BTreeMap<String, String>, String> {
    let pinned = exact(family);
    let found = short_traces(top, family, record);
    if found != pinned {
        return Err(format!(
            "{family}: the run rows with a short trace are {found:?}, not the pinned {pinned:?}"
        ));
    }
    Ok(self::pinned(family))
}

fn note_names(note: Option<&str>, short: &BTreeMap<String, String>) -> Result<(), String> {
    if note.is_some_and(|note| note.contains(FROZEN)) == short.is_empty() {
        return Err(
            "a note names the frozen commit where a row holds the runner's refusal of a short trace"
                .into(),
        );
    }
    let named = |name: &&String| note.is_some_and(|note| note.contains(&format!("`run-{name}`")));
    match short.keys().find(|name| !named(name)) {
        Some(name) => Err(format!("run-{name}: the note names no such row")),
        None => Ok(()),
    }
}
fn short_trace_refused(row: &Object, name: &str, reason: &str) -> bool {
    let record = object(member(row, "results"));
    let mut failure = Object::new();
    failure.insert("case", Value::String(name.into()));
    failure.insert("reason", Value::String(reason.into()));
    code(member(row, "code")) == 1
        && text(member(row, "stdout")) == format!("Evidence: {{dir}}/out\nRUN  {name}\n")
        && text(member(row, "stderr")) == format!("quint-check: {reason}\n")
        && array(member(record, "results")).is_empty()
        && member(record, "complete") == &Value::Bool(false)
        && member(record, "failure") == &Value::Object(failure)
}

fn refusal_matches(row: &Object, refusal: &Refusal<'_>) -> bool {
    let exception = member(row, "python_exception");
    let class_matches = match refusal.python_exception {
        Some(wanted) => matches!(exception, Value::String(found) if found.to_str() == Some(wanted)),
        None => exception == &Value::Null,
    };
    code(member(row, "code")) == refusal.exit
        && class_matches
        && match refusal.exit {
            1 => true,
            124 => refusal.python_exception.is_none() && text(member(row, "stderr")).is_empty(),
            _ => false,
        }
}

pub(crate) fn check(family: &str, count: usize, source: &str, model: &str, document: &str) {
    check_with(
        family,
        count,
        Sources {
            module_path: &format!("quint/{family}_check.py"),
            module_blob: source,
            model_path: &format!("quint/{family}.qnt"),
            model_blob: model,
        },
        REFUSALS,
        document,
    );
}

fn source_path(name: &str, extension: &str) -> bool {
    let path = Path::new(name);
    path.starts_with("quint")
        && path.extension().is_some_and(|part| part == extension)
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

fn worker_path(text: &str) -> bool {
    let continues_a_path =
        |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'}');
    ["/home/", "/data/"].iter().any(|root| {
        text.match_indices(root)
            .any(|(at, _)| !text[..at].bytes().next_back().is_some_and(continues_a_path))
    })
}

fn names_worker_path(value: &Value) -> bool {
    match value {
        Value::String(text) => worker_path(&text.to_string()),
        Value::Array(items) => items.iter().any(names_worker_path),
        Value::Object(members) => members
            .iter()
            .any(|(key, member)| worker_path(&key.to_string()) || names_worker_path(member)),
        Value::Integer(_) | Value::Float(_) | Value::Bool(_) | Value::Null => false,
    }
}

pub(crate) fn check_with(
    family: &str,
    count: usize,
    sources: Sources<'_>,
    refusals: &[Refusal<'_>],
    document: &str,
) {
    check_at(&tree(), family, count, sources, refusals, document, &[]);
}

/// [`check_with`] for a recording that holds run rows which today's declaration of the family turns away:
/// `turned` names each such case with the sentence of the tool's refusal. The recording keeps the row as the
/// frozen runner gave it, the row is played, and its end has to be that refusal by its words and no longer
/// the recorded one.
pub(crate) fn check_turned(
    family: &str,
    count: usize,
    sources: Sources<'_>,
    refusals: &[Refusal<'_>],
    document: &str,
    turned: &[(&str, &str)],
) {
    check_at(&tree(), family, count, sources, refusals, document, turned);
}

/// The end that the tool gives the recorded run row `row` of the case `name` where today's declaration turns
/// the row's log away with `reason`: the refusal of that case, over the row's own files.
fn turned_away(row: &Object, name: &str, reason: &str) -> Object {
    let mut turned = row.clone();
    let one = json::parse_unique("1").expect("a number parses");
    turned.insert("code", one);
    let stdout = format!("Evidence: {{dir}}/out\nRUN  {name}\n");
    turned.insert("stdout", Value::String(stdout.as_str().into()));
    let stderr = format!("quint-check: {reason}\n");
    turned.insert("stderr", Value::String(stderr.as_str().into()));
    let Some(Value::Object(record)) = turned.get_mut("results") else {
        panic!("a row holds its results")
    };
    let mut failure = Object::new();
    failure.insert("case", Value::String(name.into()));
    failure.insert("reason", Value::String(reason.into()));
    record.insert("results", Value::Array(Vec::new()));
    record.insert("complete", Value::Bool(false));
    record.insert("failure", Value::Object(failure));
    turned
}

/// Plays each row of `document`, which holds this project's own expectation of the native tool for `family`
/// and no recording of the frozen runner. The file says whose expectation its rows are and names neither the
/// frozen commit nor a recording's sources; each of its `count` rows is run and its end compared whole, as a
/// recorded row's is.
pub(crate) fn check_own(family: &str, count: usize, document: &str) {
    let top = tree();
    let parsed = json::parse_unique(document).expect("the file has unique JSON keys");
    assert!(
        !names_worker_path(&parsed),
        "{family}: the file contains a worker path"
    );
    let record = object(&parsed);
    assert_eq!(text(member(record, "family")), family);
    assert!(
        record.get("recorded").is_none() && !document.contains(FROZEN),
        "{family}: the file claims the frozen runner"
    );
    assert!(
        text(member(record, "expectation")).contains("this project's own expectation"),
        "{family}: the file says whose expectation its rows are"
    );
    let completed = array(member(record, "rows")).iter().map(|value| {
        let row = object(value);
        let selected = names(row);
        assert_eq!(selected.len(), 1);
        (Cow::Borrowed(row), run(&top, record, row, &selected))
    });
    verify_executions(family, count, cargo_script(record).is_some(), completed)
        .unwrap_or_else(|reason| panic!("{reason}"));
}

fn check_at(
    top: &Path,
    family: &str,
    count: usize,
    sources: Sources<'_>,
    refusals: &[Refusal<'_>],
    document: &str,
    turned: &[(&str, &str)],
) {
    assert!(source_path(sources.module_path, "py"));
    assert!(source_path(sources.model_path, "qnt"));
    let ids: BTreeSet<_> = refusals.iter().map(|rule| rule.id).collect();
    assert!(!ids.is_empty() && ids.len() == refusals.len());
    assert!(refusals.iter().all(|rule| !rule.id.is_empty()
        && !rule.id.starts_with("run-")
        && matches!(rule.exit, 1 | 124)
        && rule.python_exception.is_none_or(|name| !name.is_empty())
        && (rule.exit != 124 || rule.python_exception.is_none())));
    let parsed = json::parse_unique(document).expect("the family corpus has unique JSON keys");
    assert!(
        !names_worker_path(&parsed),
        "{family}: the recording contains a worker path"
    );
    let record = object(&parsed);
    assert_eq!(text(member(record, "family")), family);
    assert!(
        authority(record, sources),
        "the corpus names the frozen sources"
    );
    assert!(
        required_rows(record, refusals),
        "every named CLI outcome is recorded"
    );
    let complete = names(record);
    for name in &complete {
        cargo_for(record, name).unwrap_or_else(|reason| panic!("{name}: {reason}"));
    }
    let pins = json::parse_unique(include_str!("quint_family_refusals.json")).unwrap();
    let expected = text(member(object(&pins), family));
    assert_eq!(
        refusal_stimuli(record),
        expected,
        "{family}: refusal stimuli differ"
    );
    let mut missing = record.clone();
    let Some(Value::Array(rows)) = missing.get_mut("rows") else {
        unreachable!()
    };
    assert!(rows.pop().is_some());
    assert!(!required_rows(&missing, refusals));
    let mut wrong = record.clone();
    let Some(Value::Object(info)) = wrong.get_mut("recorded") else {
        unreachable!()
    };
    info.insert("commit", Value::String("another commit".into()));
    assert!(!authority(&wrong, sources));
    let rows = array(member(record, "rows"));
    let distinct: BTreeSet<_> = complete.iter().copied().collect();
    let actual: BTreeSet<_> = object(member(record, "logs"))
        .iter()
        .map(|(key, _)| key.to_str().unwrap())
        .collect();
    assert_eq!(complete.len(), count);
    assert_eq!(distinct.len(), count);
    assert_eq!(actual, distinct);
    assert!(complete.iter().all(|name| {
        (family == "session" || name.starts_with(&format!("{family}-")))
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    }));
    if family == "session" {
        let cases = kestrike_tools::quint_check::DISPATCH
            .cases(&top.join("quint"))
            .unwrap();
        let declared = cases
            .iter()
            .map(|case| case.fields())
            .filter(|case| case.family == family)
            .map(|case| case.name.as_str());
        assert!(
            complete.iter().copied().eq(declared),
            "session roster differs"
        );
    }
    let short = departed(top, family, record).unwrap_or_else(|reason| panic!("{reason}"));
    let note = record.get("note").map(text);
    note_names(note, &short).unwrap_or_else(|reason| panic!("{family}: {reason}"));
    assert!(
        turned
            .iter()
            .all(|(name, _)| distinct.contains(name) && !short.contains_key(*name)),
        "{family}: each case that today's declaration turns away has its recorded run row"
    );
    let cargo = cargo_script(record).is_some();
    let completed = rows.iter().map(|value| {
        let row = object(value);
        let id = text(member(row, "id"));
        let selected = names(row);
        assert!(selected.iter().all(|name| distinct.contains(name)));
        assert_eq!(selected.len(), 1);
        let results = array(member(object(member(row, "results")), "results"));
        if let Some(name) = id.strip_prefix("run-") {
            assert_eq!(selected, [name]);
            if let Some(reason) = short.get(name) {
                assert!(
                    short_trace_refused(row, name, reason),
                    "{id}: the row holds another end than the refusal of its short trace"
                );
            } else {
                assert_eq!(code(member(row, "code")), 0);
                assert_eq!(results.len(), 1);
                assert_eq!(text(member(object(&results[0]), "case")), name);
            }
        } else {
            assert!(results.is_empty());
            let expected = refusals
                .iter()
                .find(|rule| rule.id == id)
                .expect("a pinned refusal ID");
            assert!(
                refusal_matches(row, expected),
                "{id}: recorded exit, stderr or exception differs from the pinned refusal"
            );
        }
        let found = run(top, record, row, &selected);
        let turned = id
            .strip_prefix("run-")
            .and_then(|name| turned.iter().find(|(case, _)| *case == name));
        let Some((name, reason)) = turned else {
            return (Cow::Borrowed(row), found);
        };
        // The recorded end no longer stands: the tool's exit differs from the row's.
        assert_eq!(
            comparison(row, &found, cargo),
            Err("exit"),
            "{id}: today's declaration gives the recorded end"
        );
        (Cow::Owned(turned_away(row, name, reason)), found)
    });
    let expected = count
        .checked_add(refusals.len())
        .expect("the row count fits");
    verify_executions(family, expected, cargo, completed)
        .unwrap_or_else(|reason| panic!("{reason}"));
}

fn verify_executions<'a>(
    family: &str,
    expected: usize,
    cargo: bool,
    completed: impl Iterator<Item = (Cow<'a, Object>, Outcome)>,
) -> Result<(), String> {
    let mut checked = 0usize;
    for (row, found) in completed {
        let row: &Object = &row;
        let id = text(member(row, "id"));
        comparison(row, &found, cargo)
            .map_err(|reason| format!("{family} {id}: {reason}, stderr {:?}", found.err))?;
        let mut changed = row.clone();
        let Some(Value::Object(result)) = changed.get_mut("results") else {
            unreachable!()
        };
        let complete = member(result, "complete") == &Value::Bool(true);
        result.insert("complete", Value::Bool(!complete));
        assert_eq!(comparison(&changed, &found, cargo), Err("results.json"));
        checked = checked.checked_add(1).expect("the executed count fits");
    }
    if checked == 0 || checked != expected {
        return Err(format!(
            "{family}: executed {checked} of {expected} CLI replay rows"
        ));
    }
    Ok(())
}

#[test]
fn a_family_replay_reads_its_supplied_checkout() {
    let checkout = tree();
    let scratch = scratch("#!/bin/sh\nexit 99\n");
    let selected = scratch.0.join("checkout");
    fs::create_dir_all(selected.join("quint")).unwrap();
    crate::quint_check::pinned(&selected);
    for entry in fs::read_dir(checkout.join("quint")).unwrap() {
        let entry = entry.unwrap();
        if entry.path().extension().is_some_and(|ext| ext == "qnt") {
            fs::copy(entry.path(), selected.join("quint").join(entry.file_name())).unwrap();
        }
    }
    let mut model = fs::read(checkout.join("quint/fill.qnt")).unwrap();
    model.extend_from_slice(b"\n// supplied checkout\n");
    fs::write(selected.join("quint/fill.qnt"), &model).unwrap();
    let error = std::panic::catch_unwind(|| {
        check_at(
            &selected,
            "fill",
            24,
            Sources {
                module_path: "quint/fill_check.py",
                module_blob: "e705e6baaf41f2e6004aa75fce3b9218d76b4e93",
                model_path: "quint/fill.qnt",
                model_blob: "c34dfe2c2d9c2d000fbf6f27a7b180e40bf96a70",
            },
            REFUSALS,
            include_str!("quint_fill_cli_recorded.json"),
            &[],
        );
    })
    .expect_err("the supplied model differs from its recording");
    assert_eq!(
        error.downcast_ref::<String>().map(String::as_str),
        Some("fill run-fill-typecheck: results.json, stderr \"\"")
    );
}

#[test]
fn a_refusal_with_the_same_id_cannot_change_its_child_status_or_log() {
    let frozen = r#"{"quint":"relay","rows":[{"id":"typecheck-error","names":["probe"],"override":[0,"error\n"]},{"id":"child-nonzero","names":["probe"],"override":[8,""]}]}"#;
    let hash = |body: &str| refusal_stimuli(object(&json::parse_unique(body).unwrap()));
    let expected = hash(frozen);
    for (original, replacement) in [
        ("[0,", "[1,"),
        ("\"error\\n\"", "\"failed\\n\""),
        ("probe", "different"),
        ("relay", "changed"),
    ] {
        let changed = frozen.replacen(original, replacement, 1);
        assert_ne!(hash(&changed), expected, "{original}");
    }
    let swapped = frozen.replacen(r#"[0,"error\n"]"#, r#"[8,""]"#, 1);
    assert_ne!(hash(&swapped), expected, "another refusal's stimulus");
}

#[test]
fn the_starter_refuses_zero_executed_rows() {
    assert_eq!(
        verify_executions("stand-in", 1, false, std::iter::empty()),
        Err("stand-in: executed 0 of 1 CLI replay rows".into())
    );
}

#[test]
fn stand_in_family_requires_the_recorded_exit_streams_and_files() {
    let dir = scratch("#!/bin/sh\nexit 2\n");
    let body = "set -eu; mkdir -p out/probe; printf '%s' sample > out/probe/case.qnt; \
                printf '%s\n' '{\"date\":\"today\",\"complete\":true,\"results\":[{\"seconds\":0,\"port\":null}]}' > out/results.json; \
                printf '%s\n' 'PASS probe (0.25s)' 'PASS probe (context)' 'stand-in complete'; \
                printf '%s\n' 'stand-in diagnostic' >&2";
    waitable().unwrap();
    let child = std::process::Command::new("/bin/sh")
        .args(["-c", body])
        .current_dir(&dir.0)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut found = ended(child, &dir.0);
    let fixture = json::parse_unique(&format!(
        r#"{{
        "id":"run-stand-in","code":0,"stdout":"PASS probe\nPASS probe (context)\nstand-in complete\n","stderr":"stand-in diagnostic\n",
        "results":{{"complete":true,"results":[{{"port":null}}]}},
        "files":{{"probe/":"","probe/case.qnt":"{}"}}
    }}"#,
        hexdigest(b"sample")
    ))
    .unwrap();
    assert_eq!(comparison(object(&fixture), &found, false), Ok(()));
    let kept = found.files.remove("out/probe/case.qnt").unwrap();
    assert_eq!(
        comparison(object(&fixture), &found, false),
        Err("output entries or bytes")
    );
    found.files.insert("out/probe/case.qnt".into(), kept);
    assert_eq!(
        verify_executions(
            "stand-in",
            1,
            false,
            std::iter::once((Cow::Borrowed(object(&fixture)), found))
        ),
        Ok(())
    );
}

#[test]
fn a_pinned_incomplete_row_requires_exit_124_and_empty_diagnostics() {
    let expected = Refusal {
        id: "incomplete",
        exit: 124,
        python_exception: None,
    };
    let fixture = json::parse_unique(
        r#"{
        "names":["join-replay"],
        "rows":[{"id":"run-join-replay"},
                {"id":"incomplete","code":124,"stderr":"","python_exception":null}]
    }"#,
    )
    .unwrap();
    let fixture = object(&fixture);
    assert!(required_rows(fixture, &[expected]));
    assert!(!required_rows(fixture, &[runtime_error("another refusal")]));
    let mut row = object(&array(member(fixture, "rows"))[1]).clone();
    assert!(refusal_matches(&row, &expected));
    assert!(!refusal_matches(&row, &runtime_error(expected.id)));
    row.insert("stderr", Value::String("an unexpected diagnostic".into()));
    assert!(!refusal_matches(&row, &expected));
    row.insert("stderr", Value::String("".into()));
    row.insert("python_exception", Value::String("RuntimeError".into()));
    assert!(!refusal_matches(&row, &expected));
    let other =
        json::parse_unique(r#"{"code":1,"stderr":"error","python_exception":"ValueError"}"#)
            .unwrap();
    assert!(refusal_matches(
        object(&other),
        &Refusal {
            id: "value",
            exit: 1,
            python_exception: Some("ValueError")
        }
    ));
}

#[test]
fn recorded_sources_use_the_declared_module_and_model_names() {
    for (module, model) in [
        ("quint/join_check.py", "quint/joins.qnt"),
        ("quint/detect_route_check.py", "quint/detect.qnt"),
    ] {
        let fixture = json::parse_unique(&format!(
            r#"{{"recorded":{{
            "commit":"{FROZEN}","python":"3.9.25","blobs":{{
              "quint/check.py":"{RUNNER}","{module}":"fixture","{model}":"model"
            }}
        }}}}"#
        ))
        .unwrap();
        let sources = Sources {
            module_path: module,
            module_blob: "fixture",
            model_path: model,
            model_blob: "model",
        };
        assert!(authority(object(&fixture), sources));
        assert!(!authority(
            object(&fixture),
            Sources {
                model_path: "quint/join.qnt",
                ..sources
            }
        ));
        assert!(!authority(
            object(&fixture),
            Sources {
                module_path: "quint/detect_check.py",
                ..sources
            }
        ));
    }
}

#[test]
fn provenance_refusal_reaches_the_frozen_commit_check() {
    let sources = Sources {
        module_path: "quint/stand-in_check.py",
        module_blob: "fixture",
        model_path: "quint/stand-in.qnt",
        model_blob: "model",
    };
    let valid = format!(
        r#"{{"family":"stand-in","recorded":{{
        "commit":"{FROZEN}","python":"3.9.25","blobs":{{
            "quint/check.py":"{RUNNER}","quint/stand-in_check.py":"fixture","quint/stand-in.qnt":"model"
        }}
    }},"names":["stand-in-probe"],"rows":[{{"id":"run-stand-in-probe"}},{{"id":"typecheck-error"}},
        {{"id":"child-nonzero"}},{{"id":"unordered-violation"}},{{"id":"short-search"}}]}}"#
    );
    let parsed = json::parse_unique(&valid).unwrap();
    assert!(authority(object(&parsed), sources));
    assert!(required_rows(object(&parsed), REFUSALS));
    let wrong = valid.replacen(FROZEN, "another commit", 1);
    let panic = std::panic::catch_unwind(|| check("stand-in", 1, "fixture", "model", &wrong))
        .expect_err("a different frozen revision is refused");
    assert_eq!(
        panic.downcast_ref::<&str>(),
        Some(&"the corpus names the frozen sources")
    );
}

#[test]
fn a_worker_path_is_refused_where_it_starts_a_path() {
    let sources = Sources {
        module_path: "quint/stand-in_check.py",
        module_blob: "fixture",
        model_path: "quint/stand-in.qnt",
        model_blob: "model",
    };
    // Each document names another commit, so one that passes the path guard stops at the
    // provenance check.
    let refusal = |member: &str| {
        let document = format!(
            r#"{{"family":"stand-in",{member},"recorded":{{
                "commit":"another commit","python":"3.9.25","blobs":{{}}
            }}}}"#
        );
        let panic = std::panic::catch_unwind(|| {
            check_with("stand-in", 1, sources, REFUSALS, &document);
        })
        .expect_err("a document with another commit is refused");
        panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
            .expect("the refusal is text")
    };
    let log = |text: &str| format!(r#""logs":{{"stand-in-probe":[0,"{text}"]}}"#);
    for member in [
        log("/home/u/x"),
        log("Output directory: /data/u/x"),
        log(r"first line\n/home/u/x"),
        log("jar:file:/data/u/x"),
        log("file:///home/u/x"),
        r#""files":{"/home/u/x":""}"#.to_owned(),
    ] {
        assert_eq!(
            refusal(&member),
            "stand-in: the recording contains a worker path",
            "{member}"
        );
    }
    for member in [
        log("jar:file:/opt/quint/home/x"),
        log("arg={dir}/home/x"),
        log("{dir}/out/data/x"),
        r#""files":{"out/home/":""}"#.to_owned(),
    ] {
        assert_eq!(
            refusal(&member),
            "the corpus names the frozen sources",
            "{member}"
        );
    }
}

#[test]
fn a_logged_tlc_port_must_equal_the_result_port_before_masking() {
    let fixture = json::parse_unique(r#"{
        "code":0,"stdout":"","stderr":"",
        "results":{"results":[{"case":"probe","command":["verify","--server-endpoint","127.0.0.1:{port}"],"port":"{port}"}]},
        "files":{"probe/quint.log":"arg=--server-endpoint\narg=127.0.0.1:{port}\n"}
    }"#).unwrap();
    let log_path = "out/probe/quint.log";
    let mut found = Outcome {
        code: Some(0),
        out: String::new(),
        err: String::new(),
        made: true,
        files: BTreeMap::from([
            ("out/results.json".into(), r#"{"results":[{"case":"probe","command":["verify","--server-endpoint","127.0.0.1:4321"],"port":4321}]}"#.into()),
            (log_path.into(), "arg=--server-endpoint\narg=127.0.0.1:4321\n".into()),
        ]),
    };
    assert_eq!(comparison(object(&fixture), &found, false), Ok(()));
    found.files.insert(
        log_path.into(),
        "arg=--server-endpoint\narg=127.0.0.1:4322\n".into(),
    );
    assert_eq!(
        comparison(object(&fixture), &found, false),
        Err("logged TLC endpoint differs from result port")
    );
}

#[test]
fn cargo_replay_requires_the_locked_insertion_and_preserves_declared_argv() {
    let fixture = json::parse_unique(
        r#"{
        "code":0,"stdout":"","stderr":"",
        "results":{"results":[{"command":["test","-p","keyops"],"port":null}]},
        "files":{"probe/quint.log":"arg=test\narg=-p\narg=keyops\nreport\n"}
    }"#,
    )
    .unwrap();
    let row = object(&fixture);
    let result_path = "out/results.json";
    let log_path = "out/probe/quint.log";
    let locked = "arg=test\narg=--locked\narg=-p\narg=keyops\nreport\n";
    let mut found = Outcome {
        code: Some(0),
        out: String::new(),
        err: String::new(),
        made: true,
        files: BTreeMap::from([
            (
                result_path.into(),
                json::text_sorted(member(row, "results")),
            ),
            (log_path.into(), locked.into()),
        ]),
    };
    assert_eq!(comparison(row, &found, true), Ok(()));
    assert_eq!(
        comparison(row, &found, false),
        Err("output entries or bytes")
    );
    for without_lock in [
        "arg=test\narg=-p\narg=keyops\nreport\n",
        "arg=test\narg=-p\narg=keyops\narg=--locked\nreport\n",
    ] {
        found.files.insert(log_path.into(), without_lock.into());
        assert_eq!(
            comparison(row, &found, true),
            Err("Cargo --locked immediately after test")
        );
    }
    for changed in [
        "arg=test\narg=--locked\narg=--locked\narg=-p\narg=keyops\nreport\n",
        "arg=test\narg=--locked\narg=-p\narg=keyops\na different report\n",
        "arg=test\narg=--locked\narg=-p\narg=keyops\n",
    ] {
        found.files.insert(log_path.into(), changed.into());
        assert_eq!(
            comparison(row, &found, true),
            Err("output entries or bytes")
        );
    }
    found.files.insert(log_path.into(), locked.into());
    found.files.insert(
        result_path.into(),
        r#"{"results":[{"command":["test","--locked","-p","keyops"],"port":null}]}"#.into(),
    );
    assert_eq!(comparison(row, &found, true), Err("results.json"));
}

#[test]
fn cargo_replay_requires_its_relay_and_other_cases_get_a_tripwire() {
    let recorded = r#"{"rows":[{"id":"run-probe","results":{"results":[{"command":["test"]}]}}]}"#;
    let record = json::parse_unique(recorded).unwrap();
    let mut fixture = object(&record).clone();
    assert_eq!(
        cargo_for(&fixture, "probe"),
        Err("Cargo replay has no recorded relay")
    );
    fixture.insert("cargo", Value::Null);
    assert_eq!(
        cargo_for(&fixture, "probe"),
        Err("Cargo replay has no recorded relay")
    );
    fixture.insert("cargo", Value::String("relay".into()));
    assert_eq!(cargo_for(&fixture, "probe"), Ok(Some("relay")));
    let scratch = scratch("#!/bin/sh\nexit 2\n");
    cargo_tripwire(&scratch.0);
    let mut command = Command::new("cargo");
    command.env_clear().env("PATH", scratch.0.join("bin"));
    let output = bounded(command, WITHIN);
    assert_eq!(output.status.code(), Some(99));
    assert_eq!(output.stderr, b"unexpected Cargo start\n");
}

#[test]
fn the_cargo_stand_in_reads_the_selected_report_from_another_working_directory() {
    let dir = scratch("#!/bin/sh\nexit 2\n");
    let root = &dir.0;
    fs::create_dir(root.join("logs")).unwrap();
    fs::create_dir(root.join("cwd")).unwrap();
    exclusive(
        &root.join("logs/keyops-replay.log"),
        b"selected Cargo report\n",
    );
    exclusive(&root.join("logs/keyops-replay.exit"), b"3\n");
    let script = "#!/bin/sh\nset -eu\nprintf 'arg=%s\\n' \"$@\"\nat=$QUINT_REPLAY_ROOT/logs/$QUINT_REPLAY_CASE\ncat \"$at.log\" >&2\nIFS= read -r result < \"$at.exit\"\nexit \"$result\"\n";
    let mut cmd = Command::new("cargo");
    let mut path = root.join("bin").into_os_string();
    path.push(":/usr/bin:/bin");
    cmd.args(["test", "--lib"])
        .env_clear()
        .env("PATH", path)
        .current_dir(root.join("cwd"))
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    install_cargo(root, "keyops-replay", script, &mut cmd);
    waitable().unwrap();
    let found = ended(cmd.spawn().unwrap(), root);
    assert_eq!(found.code, Some(3));
    assert_eq!(found.out, "arg=test\narg=--lib\n");
    assert_eq!(found.err, "selected Cargo report\n");
}

const CREATION: &str = include_str!("quint_creation_cli_recorded.json");
const ATTACH_ONCE: &str = "creation-run-attach-once-reached";

fn recording(document: &str) -> Object {
    object(&json::parse_unique(document).unwrap()).clone()
}

/// A violation log with the runner's marker, outcome and search summary, and `states` states labelled in
/// order.
fn violation_log(states: usize) -> String {
    let trace: String = (1..=states)
        .map(|at| format!("State {at}: <action>\n/\\ count = {at}\n"))
        .collect();
    format!(
        "[violation] Found an issue\nError: Invariant q_inv is violated.\n{states} states generated, \
         {states} distinct states found, 0 states left on queue\n{trace}"
    )
}

fn relogged(record: &Object, name: &str, log: &str) -> Object {
    let mut record = record.clone();
    let Some(Value::Object(logs)) = record.get_mut("logs") else {
        panic!("the recording holds its logs")
    };
    let Some(Value::Array(pair)) = logs.get_mut(name) else {
        panic!("the recording holds the log of {name}")
    };
    pair[1] = Value::String(log.into());
    record
}

#[test]
fn a_log_of_one_state_maps_to_the_initial_state_refusal_and_a_longer_one_to_the_count_s() {
    let record = recording(CREATION);
    let top = tree();
    let with = |log: &str| {
        short_traces(&top, "creation", &relogged(&record, ATTACH_ONCE, log)).remove(ATTACH_ONCE)
    };
    let initial = format!("{ATTACH_ONCE}: the violation holds in the initial state");
    let counted = |held: usize| {
        format!(
            "{ATTACH_ONCE}: the violation's trace holds {held} states, not states 1 to 13 in order"
        )
    };
    assert_eq!(with(&violation_log(1)), Some(initial.clone()));
    assert_eq!(with(&violation_log(0)), Some(initial));
    assert_eq!(with(&violation_log(2)), Some(counted(2)));
    assert_eq!(with(&violation_log(14)), Some(counted(14)));
    assert_eq!(with(&violation_log(13)), None);
    let noted = format!("State graph ready\n{}", violation_log(13));
    assert_eq!(with(&noted), None);
}

fn counted(name: &str, held: usize, declared: usize) -> String {
    format!(
        "{name}: the violation's trace holds {held} states, not states 1 to {declared} in order"
    )
}

#[test]
fn the_run_rows_with_a_short_trace_are_the_three_pinned_creation_rows_and_no_other() {
    let top = tree();
    let creation = recording(CREATION);
    let pinned: BTreeMap<String, String> = [
        ("creation-run-attach-once-reached", 13),
        ("creation-run-create-then-replay-reached", 10),
        ("creation-run-racing-creations-reached", 14),
    ]
    .into_iter()
    .map(|(name, declared)| (name.to_owned(), counted(name, 2, declared)))
    .collect();
    assert_eq!(departed(&top, "creation", &creation), Ok(pinned));
    let whole = relogged(&creation, ATTACH_ONCE, &violation_log(13));
    let refused = departed(&top, "creation", &whole).unwrap_err();
    let (found, _) = refused
        .split_once(", not the pinned ")
        .expect("the refusal lists the rows found, then the pinned ones");
    assert!(
        found.starts_with("creation: the run rows with a short trace are {")
            && !found.contains(ATTACH_ONCE),
        "{refused}"
    );
    let one = relogged(&creation, ATTACH_ONCE, &violation_log(1));
    assert!(departed(&top, "creation", &one).is_err());
    let fill = recording(include_str!("quint_fill_cli_recorded.json"));
    assert_eq!(departed(&top, "fill", &fill), Ok(BTreeMap::new()));
    let twin = "fill-run-replacement-reached";
    let short = relogged(&fill, twin, &violation_log(2));
    let refused = departed(&top, "fill", &short).unwrap_err();
    let named = format!("{:?}", counted(twin, 2, 8));
    assert!(
        refused.contains(&named) && refused.ends_with("not the pinned {}"),
        "{refused}"
    );
}

#[test]
fn the_stimuli_digest_covers_the_log_of_a_pinned_run_row_and_of_no_other_run_row() {
    let creation = recording(CREATION);
    let frozen = refusal_stimuli(&creation);
    let pinned = relogged(&creation, ATTACH_ONCE, &violation_log(13));
    assert_ne!(refusal_stimuli(&pinned), frozen);
    let other = relogged(&creation, "creation-run-attach-once", "another log\n");
    assert_eq!(refusal_stimuli(&other), frozen);
}

fn run_row<'a>(record: &'a Object, name: &str) -> &'a Object {
    let id = format!("run-{name}");
    array(member(record, "rows"))
        .iter()
        .map(object)
        .find(|row| text(member(row, "id")) == id)
        .expect("the recording holds the run row")
}

#[test]
fn a_short_trace_row_holds_each_member_of_the_runner_s_refusal() {
    let creation = recording(CREATION);
    let row = run_row(&creation, ATTACH_ONCE);
    let reason = counted(ATTACH_ONCE, 2, 13);
    assert!(short_trace_refused(row, ATTACH_ONCE, &reason));
    let results = |row: &mut Object, key: &str, value: Value| {
        let Some(Value::Object(record)) = row.get_mut("results") else {
            panic!("a row holds its result record")
        };
        record.insert(key, value);
    };
    let failure = |row: &mut Object, key: &str| {
        let Some(Value::Object(record)) = row.get_mut("results") else {
            panic!("a row holds its result record")
        };
        let Some(Value::Object(failure)) = record.get_mut("failure") else {
            panic!("a refused row holds its failure")
        };
        failure.insert(key, Value::String("another".into()));
    };
    let passed = run_row(&creation, "creation-run-attach-once");
    let credited = member(object(member(passed, "results")), "results").clone();
    let differs = |member: &str, change: &dyn Fn(&mut Object)| {
        let mut other = row.clone();
        change(&mut other);
        assert!(
            !short_trace_refused(&other, ATTACH_ONCE, &reason),
            "{member}"
        );
    };
    differs("code", &|row| {
        row.insert("code", member(passed, "code").clone())
    });
    differs("stdout", &|row| {
        row.insert(
            "stdout",
            Value::String(format!("RUN  {ATTACH_ONCE}\n").into()),
        )
    });
    differs("stderr", &|row| {
        row.insert("stderr", Value::String("".into()))
    });
    differs("results", &|row| results(row, "results", credited.clone()));
    differs("complete", &|row| {
        results(row, "complete", Value::Bool(true))
    });
    differs("failure case", &|row| failure(row, "case"));
    differs("failure reason", &|row| failure(row, "reason"));
    assert!(!short_trace_refused(
        row,
        ATTACH_ONCE,
        &counted(ATTACH_ONCE, 3, 13)
    ));
    assert!(!short_trace_refused(
        passed,
        "creation-run-attach-once",
        &reason
    ));
}

#[test]
fn a_note_names_the_frozen_commit_and_each_departing_row_and_no_commit_without_one() {
    let short: BTreeMap<String, String> =
        [("f-run-a-reached".to_owned(), "refused".to_owned())].into();
    let none = BTreeMap::new();
    let row = "The row `run-f-run-a-reached` holds the runner's refusal";
    let whole = format!("{row} of the log frozen at {FROZEN}.");
    let frozen = Err(
        "a note names the frozen commit where a row holds the runner's refusal of a short trace"
            .to_owned(),
    );
    assert_eq!(note_names(Some(&whole), &short), Ok(()));
    assert_eq!(note_names(None, &none), Ok(()));
    assert_eq!(note_names(Some(row), &none), Ok(()));
    assert_eq!(note_names(Some(row), &short), frozen);
    assert_eq!(note_names(None, &short), frozen);
    assert_eq!(note_names(Some(&whole), &none), frozen);
    assert_eq!(
        note_names(Some(&format!("A row departs from {FROZEN}.")), &short),
        Err("run-f-run-a-reached: the note names no such row".to_owned())
    );
}

#[test]
fn a_refused_run_row_takes_no_cargo_relay_and_a_pass_needs_its_one_result() {
    let record = |code: u8| {
        recording(&format!(
            r#"{{"cargo":"relay","rows":[{{"id":"run-probe","code":{code},"results":{{"results":[]}}}}]}}"#
        ))
    };
    assert_eq!(cargo_for(&record(1), "probe"), Ok(None));
    assert_eq!(
        cargo_for(&record(0), "probe"),
        Err("the passing recording has no single result")
    );
}
