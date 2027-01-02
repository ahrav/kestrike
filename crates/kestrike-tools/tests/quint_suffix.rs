#![cfg(target_os = "linux")]
//! These tests compare native suffix CLI runs with recorded Python results for the lane roster and refusals.
//! The row `reach-short-trace` holds the native refusal of a reach twin's two-state trace.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use kestrike_tools::host_stop::{read_bytes, read_json};
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::quint_check::forms::opening_end;
use kestrike_tools::quint_check::{DISPATCH, RUN_TABLE};
use kestrike_tools::red_green::tree::blob_id;
use regex::Regex;

use crate::paths::tests::Scratch;
use crate::process_support::{Pinned, Stat, records};
use crate::quint_check::head_read;
use crate::restart::{bounded, executable};
use crate::scratch_support::scratch_root;

const DOCUMENT: &str = include_str!("../src/quint_check/suffix_run_recorded.json");
const PROVENANCE: &str = r#"{
    "commit":"89124748728a9a149164b043544583082d89f2f3",
    "over":{
        "commit":"0bfaba22bc25f1423b80b7ae1a0d2228402707c0",
        "paths":[
            "quint/join_check.py",
            "quint/joins.qnt",
            "quint/preserve.qnt",
            "quint/preserve_check.py",
            "quint/suffix.qnt",
            "quint/suffix_check.py",
            "quint/watermark.qnt",
            "quint/watermark_check.py"
        ]
    },
    "python":"3.9.25",
    "command":"LC_ALL=C.UTF-8 python3 -I -B record_suffix_runs.py <overlay tree> <the document it replaces> --roster",
    "blobs":{
        "quint/check.py":"8747df080ea10438b2836b802fe1524cc37038d0",
        "quint/suffix_check.py":"470c4c1ec6b82bcc86154e779538364ed708b53b",
        "quint/tenure_check.py":"58142041de519358e8daf0b15e22077888bfc561",
        "quint/suffix.qnt":"9c6f074004b0b1ade73274583c518df08c0962f4"
    },
    "again":{
        "commit":"4b9b0aa2ca03c8739d8f1f53b005ce4b980b40dc",
        "paths":["quint/suffix.qnt"],
        "rows":"the digest of the suffix.qnt copy in each row's results and files; and in the roster row the probe, the bound, the depth or the trace length and the digests of case.qnt and of quint.log of suffix-run-damagedTombReused, suffix-run-removedAgain, the reach twin of each and suffix-mutant-forgets-damaged-tombstone and of suffix-mutant-frontier-before-hole; the digest of case.qnt of suffix-run-frontierBehindHole and of its reach twin; the bound of suffix-safety, and the digest of its case.qnt in each row that starts it; the same parts and the property of suffix-mutant-transfer-before-publish, the absence of suffix-mutant-transfer-on-earlier-publish and the count of outcomes",
        "command":"the digests of the input texts that the tool's `quint-check cases` lists for each case at commit, where the suffix model holds the closed end, the three roads of a planned transfer, the steps of a tenure whose ring turns and keeps its room behind a bad end, a journal command of up to two blocks whose blocks name it, and the record at the stop of all mutations as a ghost, and blobs names the blob of the model's first module there; the probes of the seven cases whose probe is named print the depth or the count of states that the case's recipe there gives, one more than its actions, and every other part of each row stands as recorded; the digest of each row's copy of the model moved once more with the model at this commit, where one terminal ends a journal command of two blocks under the scheduler of the ring: each is the SHA-256 of the first module there, with the replacements that the row's recorded case states, and no runner gave it; the digest of each row's copy moved again with the model at this commit, where ClosedEndExact asks for a block that stands damaged at the load, by the same computation; the digest of each row's copy moved again with the model at this commit, where the free scheduler offers a load each set of the outstanding command's blocks, by the same computation; the digest of each row's copy moved again with the model at this commit, where a command of two blocks that ends with no posted completion strays each block under the scheduler of the ring, by the same computation Taken again over commit, the merge that brings the account of a host loss inside the drain under the model of a command of two blocks and of its late and its failed form: each row takes the digests that the tool's `quint-check cases` lists for it at commit, and every other part of each row stands. Taken again over commit, where a planned exit waits for the answer to a sent Publish, damage below the cut excuses no loss, the property on drained entries asks what the successor serves, and the stored certified end stands at or above its suffix's start, by the same listing: each digest of the model's copy moved, and every other part of each row stands. Taken again over commit, where a load that is not refused serves exactly the entries that its replay gives, by the same listing: each digest of the model's copy moved, and every other part of each row stands."
    }
}"#;
const ROSTER_LEN: usize = 119;
const MAX_FILE: u64 = 1 << 20;
const SHORT_REACH_PROBE: &str = "3d5af1fefb770ca0f200258f4b47a053f237363bc7401c3df4078a35c8891be0";
const SHORT_REACH_CASE: &str = "suffix-run-tombLost-reached";
const SHORT_REACH_REFUSAL: &str =
    "suffix-run-tombLost-reached: the violation's trace holds 2 states, not states 1 to 9 in order";
const REFUSAL_PROBES: &str = "584b7766a823b389e6c080ebe1d4c74c31e9c801d114003f1d33ef0af2f11e7e";
const QUINT_STAND_IN: &str = "f4629d9cc53fe8334d243437e0f8a5464b7d5903d9350d9726cd20d97d404362";
const LABELS: &[&str] = &[
    "roster",
    "reach-short-trace",
    "typecheck-nonzero",
    "typecheck-error-word",
    "ok-nonzero",
    "ok-marker-missing",
    "ok-terminal-missing",
    "ok-extra-terminal",
    "violation-zero-exit",
    "violation-marker-missing",
    "violation-wrong-property",
    "violation-extra-terminal",
    "violation-census-missing",
    "violation-census-zero-distinct",
    "state-summary-missing",
    "state-summary-zero-distinct",
    "nonempty-queue",
    "recipe-stops-early",
    "declared-depth-missed",
    "violation-initial-state",
    "violation-nonconsecutive",
    "violation-reordered",
    "violation-foreign-label",
    "violation-non-ascii-label",
    "violation-at-prefix",
    "violation-past-bound",
    "violation-short-trace",
    "violation-long-trace",
    "incomplete-124",
    "incomplete-130",
    "incomplete-137",
    "incomplete-143",
    "incomplete-child-signal",
];
const EXECUTIONS: usize = ROSTER_LEN + LABELS.len() - 1;
static PASS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(PASS (suffix-\S+)) \(([0-9]+\.[0-9]{1,2})s\)$").unwrap());
static UTC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]{6})?\+00:00$")
        .unwrap()
});

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn object(value: &Value) -> &Object {
    let Value::Object(object) = value else {
        panic!("expected an object")
    };
    object
}

fn array(value: &Value) -> &[Value] {
    let Value::Array(array) = value else {
        panic!("expected an array")
    };
    array
}

fn text(value: &Value) -> &str {
    let Value::String(text) = value else {
        panic!("expected a string")
    };
    text.to_str().expect("expected UTF-8")
}

fn number(value: &Value) -> u16 {
    let Value::Integer(number) = value else {
        panic!("expected a count")
    };
    number.to_string().parse().expect("expected a u16")
}

fn field<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or_else(|| panic!("missing {key}"))
}

fn probe_names(row: &Object) -> impl Iterator<Item = &str> {
    array(field(row, "probes"))
        .iter()
        .map(|p| text(field(object(p), "name")))
}

fn check_provenance(document: &Object, root: &Path) -> Result<(), String> {
    let header = json::parse_unique(PROVENANCE).unwrap();
    if document.get("recorded") != Some(&header) {
        return Err("wrong suffix recording provenance".into());
    }
    check_source_blobs(object(field(object(&header), "blobs")), root)
}

fn check_source_blobs(blobs: &Object, root: &Path) -> Result<(), String> {
    let retired = match fs::symlink_metadata(root.join("quint/check.py")) {
        Ok(_) => false,
        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
        Err(error) => return Err(format!("quint/check.py: {error}")),
    };
    for (path, digest) in blobs.iter() {
        let path = path.to_str().unwrap();
        let entry = root.join(path);
        match fs::symlink_metadata(&entry) {
            Ok(_) => (),
            Err(error)
                if retired && error.kind() == io::ErrorKind::NotFound && path.ends_with(".py") =>
            {
                continue;
            }
            Err(error) => return Err(format!("{path}: {error}")),
        }
        let bytes = regular(&entry)?;
        if blob_id::<sha1::Sha1>(&bytes[..opening_end(&bytes)]) != text(digest) {
            return Err(format!("{path}: suffix source blob differs"));
        }
    }
    Ok(())
}

/// `added` returns the names of the rows of `../src/quint_check/added_cases.json` in the document's order.
fn added() -> Vec<String> {
    let document = json::parse_unique(include_str!("../src/quint_check/added_cases.json")).unwrap();
    array(field(object(&document), "cases"))
        .iter()
        .map(|row| text(field(object(row), "name")).to_owned())
        .collect()
}

fn checked_rows(document: &Object) -> Result<&[Value], String> {
    check_provenance(document, &top())?;
    if hexdigest(text(field(document, "quint")).as_bytes()) != QUINT_STAND_IN {
        return Err("suffix Quint stand-in differs from the recording".into());
    }
    let rows = array(field(document, "rows"));
    let labels: Vec<_> = rows
        .iter()
        .map(|r| text(field(object(r), "label")))
        .collect();
    if labels != LABELS {
        return Err("suffix row roster differs".into());
    }
    let loaded = DISPATCH
        .load_cases(&top().join("quint"))
        .map_err(|e| e.to_string())?;
    let added = added();
    let names: Vec<_> = loaded
        .cases()
        .iter()
        .map(|c| c.fields())
        .filter(|f| f.family == "suffix")
        .map(|f| f.name.as_str())
        .filter(|name| !added.iter().any(|case| case == name))
        .collect();
    if names.len() != ROSTER_LEN || !probe_names(object(&rows[0])).eq(names.iter().copied()) {
        return Err("suffix lane case roster differs".into());
    }
    let short_reach = object(&rows[1]);
    if !probe_names(short_reach).eq([SHORT_REACH_CASE]) {
        return Err("short-reach case differs".into());
    }
    let probe = &array(field(short_reach, "probes"))[0];
    if hexdigest(json::text(probe).as_bytes()) != SHORT_REACH_PROBE {
        return Err("short-reach probe differs from the recording".into());
    }
    check_short_reach_refusal(document, short_reach)?;
    for row in rows.iter().map(object) {
        let label = text(field(row, "label"));
        let native = row.get("stderr").is_some();
        if native != (label == LABELS[1]) || native == row.get("python_stderr_tail").is_some() {
            return Err(format!("{label}: the row's diagnostic has another source"));
        }
    }
    let mut primary = Vec::new();
    for row in &rows[2..] {
        let row = object(row);
        let probes: Vec<_> = probe_names(row).collect();
        if probes.len() != 2
            || probes[0] == probes[1]
            || probes[1] != names[ROSTER_LEN - 1]
            || !names.contains(&probes[0])
        {
            return Err(format!(
                "{}: refusing probe or its follow-up is missing",
                text(field(row, "label"))
            ));
        }
        primary.push(array(field(row, "probes"))[0].clone());
    }
    if hexdigest(json::text(&Value::Array(primary)).as_bytes()) != REFUSAL_PROBES {
        return Err("suffix refusal stimuli differ from the recording".into());
    }
    Ok(rows)
}

fn check_short_reach_refusal(document: &Object, row: &Object) -> Result<(), String> {
    let record = object(field(row, "record"));
    if !array(field(record, "results")).is_empty() {
        return Err("short-reach row credits a result".into());
    }
    if number(field(row, "status")) != 1 {
        return Err("short-reach row exits with another status than 1".into());
    }
    if field(record, "complete") != &Value::Bool(false) {
        return Err("short-reach row records a complete run".into());
    }
    let mut failure = Object::new();
    failure.insert("case", Value::String(SHORT_REACH_CASE.into()));
    failure.insert("reason", Value::String(SHORT_REACH_REFUSAL.into()));
    if field(record, "failure") != &Value::Object(failure) {
        return Err("short-reach row holds another failure than the two-state refusal".into());
    }
    let line = format!("quint-check: {SHORT_REACH_REFUSAL}\n");
    if row.get("stderr") != Some(&Value::String(line.into())) {
        return Err("short-reach row holds another diagnostic than the two-state refusal".into());
    }
    let commit = text(field(object(field(document, "recorded")), "commit"));
    let named = |note: &str| note.contains(&format!("`{}`", LABELS[1])) && note.contains(commit);
    if !matches!(document.get("note"), Some(note @ Value::String(_)) if named(text(note))) {
        return Err("the note names another row or commit than the short-reach row's".into());
    }
    Ok(())
}

fn check_pass_seconds(stdout: &str, record: &Value) -> Result<(), String> {
    let Some(Value::Array(results)) = object(record).get("results") else {
        return Err("results.json is missing its results array".into());
    };
    let mut passes = stdout.lines().filter(|line| line.starts_with("PASS "));
    for result in results {
        let result = object(result);
        let case = text(field(result, "case"));
        let pass = passes
            .next()
            .and_then(|line| PASS.captures(line))
            .ok_or_else(|| format!("{case}: missing or invalid PASS line"))?;
        if &pass[2] != case {
            return Err(format!("{case}: PASS line names {}", &pass[2]));
        }
        let seconds = pass[3].parse::<f64>().map_err(|error| error.to_string())?;
        if !matches!(result.get("seconds"), Some(Value::Float(recorded)) if *recorded == seconds) {
            return Err(format!("{case}: PASS duration differs from results.json"));
        }
    }
    if passes.next().is_some() {
        return Err("PASS line has no result".into());
    }
    Ok(())
}

fn normalize_stdout(stdout: &str, out: &Path, record: &Value) -> Result<String, String> {
    let banner = format!("Evidence: {}\n", out.display());
    let rest = stdout
        .strip_prefix(&banner)
        .ok_or_else(|| format!("wrong evidence banner: {stdout:?}"))?;
    check_pass_seconds(rest, record)?;
    Ok(format!(
        "Evidence: {{out}}\n{}",
        PASS.replace_all(rest, "${1} ({seconds}s)")
    ))
}

// Normalize clock and loopback allocation only after checking their shape and use.
fn normalize_record(value: Value, out: &Path) -> Result<Value, String> {
    let Value::Object(mut record) = value else {
        return Err("results.json is not an object".into());
    };
    let date = record
        .remove("date")
        .ok_or("results.json is missing date")?;
    if !UTC.is_match(text(&date)) {
        return Err("results.json has no UTC date".into());
    }
    let Some(Value::Array(results)) = record.get_mut("results") else {
        return Err("results.json is missing its results array".into());
    };
    for result in results {
        let Value::Object(result) = result else {
            return Err("result is not an object".into());
        };
        if !matches!(result.remove("seconds"), Some(Value::Float(seconds)) if seconds.is_finite() && seconds >= 0.0 && (seconds * 100.0 - (seconds * 100.0).round()).abs() < 1e-8)
        {
            return Err("result has no finite nonnegative seconds".into());
        }
        let name = text(field(result, "case")).to_owned();
        if *field(result, "port") == Value::Null {
            continue;
        }
        let port = number(field(result, "port"));
        if port == 0 {
            return Err("result has a zero loopback port".into());
        }
        result.insert("port", Value::String("{port}".into()));
        let Some(Value::Array(command)) = result.get_mut("command") else {
            return Err("result is missing its command".into());
        };
        for (flag, expected, masked) in [
            (
                "--server-endpoint",
                format!("127.0.0.1:{port}"),
                "127.0.0.1:{port}".into(),
            ),
            (
                "--tlc-config",
                out.join(&name).join("tlc.json").to_str().unwrap().into(),
                format!("{{out}}/{name}/tlc.json"),
            ),
        ] {
            let at = command
                .iter()
                .position(|word| text(word) == flag)
                .ok_or_else(|| format!("result command is missing {flag}"))?;
            let value = command
                .get_mut(at + 1)
                .ok_or_else(|| format!("{flag} is missing its value"))?;
            if text(value) != expected {
                return Err(format!("{flag} differs from the result's case or port"));
            }
            *value = Value::String(masked.into());
        }
    }
    Ok(Value::Object(record))
}

fn new_file(path: &Path, value: &str) {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(value.as_bytes()))
        .unwrap();
}

fn regular(path: &Path) -> Result<Vec<u8>, String> {
    read_bytes(path, &path.display().to_string().into(), MAX_FILE).map_err(|e| e.to_string())
}

fn tree(out: &Path, expected: &Object) -> Result<BTreeMap<String, Value>, String> {
    let mut files = BTreeMap::new();
    let mut pending = vec![out.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let relative = path.strip_prefix(out).unwrap();
            let suffix = relative
                .to_str()
                .ok_or_else(|| format!("non-UTF-8 output name: {relative:?}"))?;
            if suffix == "results.json" {
                continue;
            }
            if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                let key = format!("{suffix}/");
                if expected.get(&key) != Some(&Value::Null) {
                    return Err(format!("unexpected output directory {key}"));
                }
                files.insert(key, Value::Null);
                pending.push(path);
            } else {
                if !matches!(expected.get(suffix), Some(Value::String(_))) {
                    return Err(format!("unexpected output file {suffix}"));
                }
                let bytes = regular(&path)?;
                files.insert(suffix.into(), Value::String(hexdigest(&bytes).into()));
            }
        }
    }
    Ok(files)
}

struct Observation {
    status: Option<i32>,
    stdout: String,
    stderr: String,
    record: Value,
    files: BTreeMap<String, Value>,
    started: usize,
}

fn argv_words(path: &Path) -> Result<Vec<String>, String> {
    let bytes = regular(path)?;
    let body = bytes
        .strip_suffix(&[0])
        .ok_or("argument ledger has no terminal NUL")?;
    body.split(|byte| *byte == 0)
        .map(|arg| String::from_utf8(arg.to_vec()).map_err(|e| e.to_string()))
        .collect()
}

fn check_git_args(words: &[String], top: &Path) -> Result<(), String> {
    let source = top.to_str().unwrap();
    if words
        != [
            "6",
            "-C",
            source,
            "show-ref",
            "--verify",
            "--hash",
            "HEAD",
            "5",
            "-C",
            source,
            "status",
            "--porcelain",
            "--untracked-files=no",
        ]
    {
        return Err(format!("Git probe argv differs: {words:?}"));
    }
    Ok(())
}

fn check_case_args(actual: &[String], expected: &[Value], directory: &Path) -> Result<(), String> {
    let port = |word: &str| {
        word.strip_prefix("127.0.0.1:").is_some_and(|value| {
            matches!(value.as_bytes(), [b'1'..=b'9', rest @ ..] if rest.iter().all(u8::is_ascii_digit))
                && value.parse::<u16>().is_ok()
        })
    };
    if actual.len() != expected.len()
        || !actual
            .iter()
            .zip(expected)
            .all(|(word, expected)| match text(expected) {
                "127.0.0.1:{port}" => port(word),
                expected if expected.starts_with("{out}/") => {
                    directory.join("tlc.json").to_str() == Some(word.as_str())
                }
                expected => word == expected,
            })
    {
        return Err(format!(
            "launched argv differs for {}: {actual:?}",
            directory.display()
        ));
    }
    Ok(())
}

fn check_starts(
    document: &Object,
    row: &Object,
    record: &Value,
    probes: &Path,
    out: &Path,
) -> Result<usize, String> {
    let roster = object(&array(field(document, "rows"))[0]);
    let commands = array(field(object(field(roster, "record")), "results"));
    let results = array(field(object(record), "results"));
    let called =
        String::from_utf8(regular(&probes.join("quint-starts"))?).map_err(|e| e.to_string())?;
    let chosen = probe_names(row);
    let count = if number(field(row, "status")) == 0 {
        probe_names(row).count()
    } else {
        1
    };
    if !called.lines().eq(chosen.take(count)) {
        return Err(format!("Quint start count or order differs: {called:?}"));
    }
    let mut started = 0;
    for (at, name) in probe_names(row).enumerate() {
        let trace = probes.join(name).join("argv");
        if at != 0 && number(field(row, "status")) != 0 {
            require_absent(&trace, "a case started after refusal")?;
            continue;
        }
        let launched = argv_words(&trace)?;
        let result = |rows: &[Value]| {
            rows.iter()
                .position(|entry| text(field(object(entry), "case")) == name)
        };
        let expected = object(&commands[result(commands).expect("every probe is a roster case")]);
        check_case_args(
            &launched,
            array(field(expected, "command")),
            &out.join(name),
        )?;
        if let Some(at) = result(results) {
            let reported = array(field(object(&results[at]), "command"));
            if !launched
                .iter()
                .map(String::as_str)
                .eq(reported.iter().map(text))
            {
                return Err(format!("{name}: reported argv differs from launched argv"));
            }
        }
        started += 1;
    }
    Ok(started)
}

fn require_absent(path: &Path, message: &str) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(message.into()),
    }
}

// A start of python3 leaves a marker even if its caller drops the child's output.
fn observe(document: &Object, row: &Object) -> Result<Observation, String> {
    let scratch = Scratch::within(scratch_root(), "suffix-replay");
    let base = &scratch.0;
    let probes = base.join("probes");
    fs::create_dir(&probes).unwrap();
    executable(&base.join("java"), text(field(document, "java")));
    executable(&base.join("quint-reply"), text(field(document, "quint")));
    executable(
        &base.join("quint"),
        "#!/bin/sh\nset -eu\nif [ \"$1\" != --version ]; then printf '%s\\n' \"${PWD##*/}\" >> \"$SUFFIX_PROBES/quint-starts\"; fi\nexec \"${0%/*}/quint-reply\" \"$@\"\n",
    );
    executable(
        &base.join("git-reply"),
        &head_read(text(field(document, "git"))),
    );
    executable(
        &base.join("git"),
        "#!/bin/sh\nset -eu\nprintf '%s\\0' \"$#\" \"$@\" >> \"$SUFFIX_PROBES/git-argv\"\nexec \"${0%/*}/git-reply\" \"$@\"\n",
    );
    executable(
        &base.join("python3"),
        "#!/bin/sh\n: > \"${SUFFIX_PROBES%/*}/python-started\"\nexit 73\n",
    );
    for value in array(field(row, "probes")) {
        let probe = object(value);
        let at = probes.join(text(field(probe, "name")));
        fs::create_dir(&at).unwrap();
        let code = json::text(field(probe, "code"));
        if !matches!(code.parse::<i16>(), Ok(-9 | 0..=255)) {
            return Err(format!("invalid child status {code}"));
        }
        new_file(&at.join("code"), &code);
        for stream in ["stdout", "stderr"] {
            new_file(&at.join(stream), text(field(probe, stream)));
        }
    }
    let out = base.join("out");
    let top = top();
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-tools"));
    command
        .arg(&top)
        .args(["quint-check", "--quint"])
        .arg(base.join("quint"))
        .args(["--workers", "2", "--output"])
        .arg(&out)
        .args(probe_names(row).flat_map(|name| ["--case", name]))
        .current_dir(base)
        .env_clear()
        .env("PATH", base)
        .env("LC_ALL", "C.UTF-8")
        .env("QUINT_HOME", base)
        .env("SUFFIX_PROBES", &probes);
    let child = bounded(command, Duration::from_secs(45));
    require_absent(
        &base.join("python-started"),
        "the native selection tried to start Python",
    )?;
    check_git_args(&argv_words(&probes.join("git-argv"))?, &top)?;
    let stdout = String::from_utf8(child.stdout).map_err(|e| e.to_string())?;
    let stderr = String::from_utf8(child.stderr).map_err(|e| e.to_string())?;
    let record = read_json(&out.join("results.json"), &"results.json".into(), MAX_FILE)
        .map_err(|e| e.to_string())?;
    let stdout = normalize_stdout(&stdout, &out, &record)?;
    let started = check_starts(document, row, &record, &probes, &out)?;
    Ok(Observation {
        status: child.status.code(),
        stdout,
        stderr,
        record: normalize_record(record, &out)?,
        files: tree(&out, object(field(row, "files")))?,
        started,
    })
}

fn compare(expected: &Object, actual: &Observation) -> Result<usize, String> {
    let status = number(field(expected, "status"));
    if actual.status != Some(i32::from(status)) {
        return Err(format!(
            "exit differs: expected {status}, got {:?} ({})",
            actual.status, actual.stderr
        ));
    }
    if actual.stdout != text(field(expected, "stdout")) {
        return Err("stdout differs".into());
    }
    // Python prints exception frames and a class tag. The Rust CLI emits the failure reason.
    let stderr = if let Some(native) = expected.get("stderr") {
        text(native).to_owned()
    } else {
        let tail = text(field(expected, "python_stderr_tail"));
        if status == 1 {
            let reason = tail
                .strip_prefix("RuntimeError: ")
                .ok_or("unknown Python refusal class")?;
            format!("quint-check: {reason}\n")
        } else if tail.is_empty() {
            String::new()
        } else {
            return Err("unexpected Python stderr".into());
        }
    };
    if actual.stderr != stderr {
        return Err(format!(
            "stderr differs: expected {stderr:?}, got {:?}",
            actual.stderr
        ));
    }
    let record = field(expected, "record");
    if object(record).get("failure") != object(&actual.record).get("failure") {
        return Err("refusal identity differs".into());
    }
    if *record != actual.record {
        return Err("results.json differs".into());
    }
    let files = object(field(expected, "files"));
    for (name, contents) in files.iter() {
        let name = name.to_str().unwrap();
        match actual.files.get(name) {
            None => return Err(format!("output {name} missing")),
            Some(actual) if actual != contents => return Err(format!("output {name} differs")),
            Some(_) => (),
        }
    }
    if actual.files.len() != files.len() {
        return Err("unexpected output entries".into());
    }
    Ok(actual.started)
}
fn compare_named(row: &Object, actual: &Observation) -> Result<usize, String> {
    compare(row, actual).map_err(|error| format!("{}: {error}", text(field(row, "label"))))
}

fn replay(
    document: &Object,
    mut run: impl FnMut(&Object) -> Result<Option<Observation>, String>,
) -> Result<usize, String> {
    let mut executed = 0;
    for value in checked_rows(document)? {
        let row = object(value);
        let label = text(field(row, "label"));
        let seen = run(row).map_err(|error| format!("{label}: {error}"))?;
        let count = seen.map_or(Ok(0), |seen| compare_named(row, &seen))?;
        executed += count;
    }
    if executed != EXECUTIONS {
        return Err(format!(
            "executed {executed} suffix cases, expected {EXECUTIONS}"
        ));
    }
    Ok(executed)
}

#[test]
fn native_suffix_matches_each_recorded_run() {
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let document = object(&parsed);
    assert_eq!(
        replay(document, |row| observe(document, row).map(Some)),
        Ok(EXECUTIONS)
    );
}

#[test]
fn refuses_well_formed_but_unequal_pass_and_result_durations() {
    let record =
        json::parse_unique(r#"{"results":[{"case":"suffix-safety","seconds":1.23}]}"#).unwrap();
    assert_eq!(
        check_pass_seconds("PASS suffix-safety (1.23s)\n", &record),
        Ok(())
    );
    assert_eq!(
        check_pass_seconds("PASS suffix-safety (1.24s)\n", &record),
        Err("suffix-safety: PASS duration differs from results.json".into())
    );
}

#[test]
fn refuses_a_raw_pass_line_that_already_contains_the_duration_placeholder() {
    let record =
        json::parse_unique(r#"{"results":[{"case":"suffix-typecheck","seconds":0.01}]}"#).unwrap();
    assert_eq!(
        normalize_stdout(
            "Evidence: out\nPASS suffix-typecheck ({seconds}s)\n",
            Path::new("out"),
            &record,
        ),
        Err("suffix-typecheck: missing or invalid PASS line".into())
    );
}

#[test]
fn rejects_wrong_provenance_missing_row_and_zero_executions() {
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let original = object(&parsed);
    let mut changed = original.clone();
    let Some(Value::Object(header)) = changed.get_mut("recorded") else {
        panic!("recording header")
    };
    header.insert(
        "commit",
        Value::String("1111111111111111111111111111111111111111".into()),
    );
    assert_eq!(
        replay(&changed, |_| panic!("wrong provenance must not run")),
        Err("wrong suffix recording provenance".into())
    );
    let mut changed = original.clone();
    let Some(Value::Array(rows)) = changed.get_mut("rows") else {
        panic!("recording rows")
    };
    assert!(rows.pop().is_some());
    assert_eq!(
        replay(&changed, |_| panic!("missing row must not run")),
        Err("suffix row roster differs".into())
    );
    assert_eq!(
        replay(original, |_| Ok(None)),
        Err("executed 0 suffix cases, expected 151".into())
    );
}

fn error_word_row(document: &Object) -> &Object {
    checked_rows(document)
        .unwrap()
        .iter()
        .map(object)
        .find(|row| text(field(row, "label")) == "typecheck-error-word")
        .unwrap()
}

fn replay_one_observation(
    document: &Object,
    label: &str,
    actual: Observation,
) -> Result<usize, String> {
    let mut actual = Some(actual);
    replay(document, |row| {
        if text(field(row, "label")) == label {
            Ok(actual.take())
        } else {
            Ok(None)
        }
    })
}

#[test]
fn rejects_a_missing_observed_output() {
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let document = object(&parsed);
    let row = error_word_row(document);
    let mut actual = observe(document, row).unwrap();
    assert_eq!(compare_named(row, &actual), Ok(1));
    assert!(actual.files.remove("suffix-typecheck/quint.log").is_some());
    assert_eq!(
        replay_one_observation(document, "typecheck-error-word", actual),
        Err("typecheck-error-word: output suffix-typecheck/quint.log missing".into())
    );
}

#[test]
fn replay_rejects_a_removed_expected_refusal() {
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let document = object(&parsed);
    let row = error_word_row(document);
    let actual = observe(document, row).unwrap();
    assert_eq!(compare_named(row, &actual), Ok(1));
    let mut changed = document.clone();
    let Some(Value::Array(rows)) = changed.get_mut("rows") else {
        panic!("recording rows");
    };
    let Value::Object(row) = rows
        .iter_mut()
        .find(|value| text(field(object(value), "label")) == "typecheck-error-word")
        .unwrap()
    else {
        panic!("refusal row");
    };
    let Some(Value::Object(record)) = row.get_mut("record") else {
        panic!("recording verdict");
    };
    record.insert("failure", Value::Null);
    assert_eq!(
        replay_one_observation(&changed, "typecheck-error-word", actual),
        Err("typecheck-error-word: refusal identity differs".into())
    );
}

#[test]
fn refuses_a_quint_stand_in_with_a_replacement_exit_before_starting_the_cli() {
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let mut changed = object(&parsed).clone();
    changed.insert("quint", Value::String("#!/bin/sh\nexit 73\n".into()));
    assert_eq!(
        replay(&changed, |_| panic!("changed Quint stand-in must not run")),
        Err("suffix Quint stand-in differs from the recording".into())
    );
}

#[test]
fn refuses_a_substituted_stimulus_before_starting_the_cli() {
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let mut changed = object(&parsed).clone();
    let Some(Value::Array(rows)) = changed.get_mut("rows") else {
        panic!("recording rows")
    };
    let earlier = field(object(&rows[2]), "probes").clone();
    let Value::Object(row) = &mut rows[3] else {
        panic!("recording row")
    };
    assert_eq!(text(field(row, "label")), "typecheck-error-word");
    row.insert("probes", earlier);
    assert_eq!(
        replay(&changed, |_| panic!("substituted stimulus must not run")),
        Err("suffix refusal stimuli differ from the recording".into())
    );
}

#[test]
fn refuses_the_roster_probe_as_the_short_reach_probe() {
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let mut changed = object(&parsed).clone();
    let Some(Value::Array(rows)) = changed.get_mut("rows") else {
        panic!("recording rows")
    };
    let probe = array(field(object(&rows[0]), "probes"))
        .iter()
        .find(|probe| text(field(object(probe), "name")) == SHORT_REACH_CASE)
        .unwrap()
        .clone();
    let Value::Object(row) = &mut rows[1] else {
        panic!("recording row")
    };
    assert_eq!(text(field(row, "label")), "reach-short-trace");
    row.insert("probes", Value::Array(vec![probe]));
    assert_eq!(
        replay(&changed, |_| panic!(
            "substituted short-reach probe must not run"
        )),
        Err("short-reach probe differs from the recording".into())
    );
}

#[test]
fn refuses_each_changed_short_reach_verdict_field() {
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let original = object(&parsed);
    checked_rows(original).unwrap();
    let controls = [
        (
            "record",
            "results",
            json::parse_unique(r#"[{"case":"suffix-run-tombLost-reached","trace":2}]"#).unwrap(),
            "short-reach row credits a result",
        ),
        (
            "row",
            "status",
            Value::Integer(0u64.into()),
            "short-reach row exits with another status than 1",
        ),
        (
            "record",
            "complete",
            Value::Bool(true),
            "short-reach row records a complete run",
        ),
        (
            "record",
            "failure",
            Value::Null,
            "short-reach row holds another failure than the two-state refusal",
        ),
        (
            "record",
            "failure",
            json::parse_unique(r#"{"case":"suffix-run-tombLost-reached","reason":"refused"}"#)
                .unwrap(),
            "short-reach row holds another failure than the two-state refusal",
        ),
        (
            "row",
            "stderr",
            Value::String("quint-check: refused\n".into()),
            "short-reach row holds another diagnostic than the two-state refusal",
        ),
        (
            "document",
            "note",
            Value::String("Every row is the frozen record.".into()),
            "the note names another row or commit than the short-reach row's",
        ),
        (
            "row",
            "python_stderr_tail",
            Value::String("".into()),
            "reach-short-trace: the row's diagnostic has another source",
        ),
    ];
    for (scope, key, replacement, reason) in controls {
        let mut changed = original.clone();
        if scope == "document" {
            changed.insert(key, replacement);
        } else {
            let Some(Value::Array(rows)) = changed.get_mut("rows") else {
                panic!("recording rows");
            };
            let Value::Object(row) = &mut rows[1] else {
                panic!("short-reach row");
            };
            let target = if scope == "row" {
                row
            } else {
                let Some(Value::Object(record)) = row.get_mut("record") else {
                    panic!("short-reach record");
                };
                record
            };
            target.insert(key, replacement);
        }
        assert_eq!(
            replay(&changed, |_| panic!(
                "a changed verdict must not launch the CLI"
            )),
            Err(reason.into()),
            "{scope}.{key}"
        );
    }
    let mut changed = original.clone();
    let Some(Value::Array(rows)) = changed.get_mut("rows") else {
        panic!("recording rows");
    };
    let Value::Object(frozen) = &mut rows[2] else {
        panic!("a frozen refusal row");
    };
    frozen.insert("stderr", Value::String("quint-check: refused\n".into()));
    assert_eq!(
        replay(&changed, |_| panic!(
            "a changed row must not launch the CLI"
        )),
        Err("typecheck-nonzero: the row's diagnostic has another source".into())
    );
}

#[test]
fn refuses_a_changed_model_even_after_the_sweep_removes_the_scripts() {
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let scratch = Scratch::within(scratch_root(), "suffix-provenance");
    fs::create_dir(scratch.0.join("quint")).unwrap();
    new_file(&scratch.0.join("quint/suffix.qnt"), "module suffix {}\n");
    assert_eq!(
        check_provenance(object(&parsed), &scratch.0),
        Err("quint/suffix.qnt: suffix source blob differs".into())
    );
}

#[test]
fn refuses_a_missing_suffix_source_while_the_python_runner_stands() {
    let header = json::parse_unique(PROVENANCE).unwrap();
    let mut blobs = object(field(object(&header), "blobs")).clone();
    let scratch = Scratch::within(scratch_root(), "suffix-source-missing");
    fs::create_dir(scratch.0.join("quint")).unwrap();
    let runner = "# frozen runner\n";
    new_file(&scratch.0.join("quint/check.py"), runner);
    blobs.insert(
        "quint/check.py",
        Value::String(blob_id::<sha1::Sha1>(runner.as_bytes()).into()),
    );
    assert_eq!(
        check_source_blobs(&blobs, &scratch.0),
        Err(format!(
            "quint/suffix_check.py: {}",
            io::Error::from_raw_os_error(libc::ENOENT)
        ))
    );
}

#[test]
fn refuses_a_dangling_python_source_link_instead_of_treating_it_as_absent() {
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let scratch = Scratch::within(scratch_root(), "suffix-source-link");
    fs::create_dir(scratch.0.join("quint")).unwrap();
    let entry = scratch.0.join("quint/check.py");
    std::os::unix::fs::symlink("absent.py", &entry).unwrap();
    assert_eq!(
        check_provenance(object(&parsed), &scratch.0),
        Err(regular(&entry).unwrap_err())
    );
}

#[test]
fn refuses_a_git_status_that_omits_the_untracked_files_flag() {
    let words = [
        "6",
        "-C",
        "quint",
        "show-ref",
        "--verify",
        "--hash",
        "HEAD",
        "4",
        "-C",
        "quint",
        "status",
        "--porcelain",
    ];
    let words = words.map(str::to_owned);
    assert!(
        check_git_args(&words, Path::new("quint"))
            .unwrap_err()
            .starts_with("Git probe argv differs")
    );
}

#[test]
fn run_table_names_are_sorted_unique_and_registered() {
    let cases = DISPATCH.cases(&top().join("quint")).unwrap();
    assert!(RUN_TABLE.windows(2).all(|pair| pair[0] < pair[1]));
    for family in RUN_TABLE {
        assert!(
            cases.iter().any(|case| case.fields().family == *family),
            "unregistered family: {family}"
        );
    }
}

struct SuffixSignalRun<'a> {
    cli: Child,
    base: &'a Path,
    members: [Option<Pinned>; 2],
}

impl SuffixSignalRun<'_> {
    fn pin_members(&mut self) -> io::Result<[Stat; 2]> {
        let found = records(&self.base.join("started"))?;
        let [leader, worker] = found.as_slice() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "expected a Quint leader and worker record",
            ));
        };
        let mut failed = None;
        for (slot, stat) in self.members.iter_mut().zip([leader, worker]) {
            if slot.is_none() {
                match Pinned::carrying(stat.pid, "REPLAY_HOME", self.base.as_os_str()) {
                    Ok(member) => *slot = Some(member),
                    Err(error) => {
                        failed.get_or_insert(error);
                    }
                }
            }
        }
        failed.map_or(Ok([*leader, *worker]), Err)
    }

    fn terminate_cli(&mut self) -> io::Result<bool> {
        if self.cli.try_wait()?.is_some() {
            return Ok(false);
        }
        let pid = libc::pid_t::try_from(self.cli.id()).expect("a process id fits pid_t");
        // SAFETY: This guard is the only waiter and holds the unreaped direct child.
        if unsafe { libc::kill(pid, libc::SIGTERM) } == 0 {
            Ok(true)
        } else {
            Err(io::Error::last_os_error())
        }
    }

    fn wait_cli(&mut self, within: Duration) -> io::Result<Option<ExitStatus>> {
        let deadline = Instant::now() + within;
        loop {
            let status = self.cli.try_wait()?;
            if status.is_some() || Instant::now() >= deadline {
                return Ok(status);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for SuffixSignalRun<'_> {
    fn drop(&mut self) {
        let _ = self.pin_members();
        if let Some(worker) = &self.members[1] {
            let _ = worker.signal(libc::SIGKILL);
        }
        let _ = self.terminate_cli();
        if !matches!(self.wait_cli(Duration::from_secs(12)), Ok(Some(_))) {
            let _ = self.cli.kill();
            let _ = self.wait_cli(Duration::from_secs(3));
        }
        let _ = self.pin_members();
        // Stop the worker first so the stand-in can reap it before leaving.
        for member in self.members.iter().rev().flatten() {
            let _ = member.signal(libc::SIGKILL);
            let deadline = Instant::now() + Duration::from_secs(3);
            while matches!(member.signal(0), Ok(true))
                && !crate::chaos_receipt_replay::collected(member)
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

fn start_suffix_signal_run(base: &Path) -> (SuffixSignalRun<'_>, [Stat; 2]) {
    use std::os::fd::AsRawFd;
    use std::process::Stdio;
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let document = object(&parsed);
    executable(&base.join("git"), &head_read(text(field(document, "git"))));
    executable(&base.join("java"), text(field(document, "java")));
    executable(
        &base.join("python3"),
        "#!/bin/sh\n: > \"$REPLAY_HOME/python-started\"\nexit 73\n",
    );
    executable(
        &base.join("quint"),
        r#"#!/bin/sh
set -euC
if [ "$1" = --version ]; then printf '0.33.0\n'; exit 0; fi
[ "${PWD##*/}" = suffix-safety ]
exec 3<&0
(IFS= read -r release || :) <&3 &
worker=$!
trap 'wait "$worker"; exit 143' TERM
IFS= read -r leader_stat < /proc/$$/stat
IFS= read -r worker_stat < /proc/"$worker"/stat
printf '%s\n' "$leader_stat" "$worker_stat" > "$REPLAY_HOME/starting"
/bin/mv "$REPLAY_HOME/starting" "$REPLAY_HOME/started"
wait "$worker"
"#,
    );
    crate::restart::waitable().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_kestrike-tools"));
    child
        .arg(top())
        .args(["quint-check", "--quint"])
        .arg(base.join("quint"))
        .args(["--workers", "2", "--output"])
        .arg(base.join("out"))
        .args(["--case", "suffix-safety"])
        .env_clear()
        .env("PATH", base)
        .env("LC_ALL", "C.UTF-8")
        .env("QUINT_HOME", base)
        .env("REPLAY_HOME", base)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut run = SuffixSignalRun {
        cli: child.spawn().unwrap(),
        base,
        members: [None, None],
    };
    let ready = Instant::now() + Duration::from_secs(8);
    let [leader, worker] = loop {
        match run.pin_members() {
            Ok(stats) => break stats,
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => panic!("the Quint process marker reads: {error}"),
        }
        assert_eq!(
            run.cli.try_wait().unwrap(),
            None,
            "runner ended before suffix-safety started"
        );
        assert!(Instant::now() < ready, "suffix-safety did not start");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(
        leader.parent,
        libc::pid_t::try_from(run.cli.id()).unwrap(),
        "Quint is a direct child of the runner"
    );
    assert_eq!(leader.group, leader.pid, "Quint leads its process group");
    assert_ne!(worker.pid, leader.pid);
    assert_eq!(worker.parent, leader.pid);
    assert_eq!(worker.group, leader.group);
    // The guard's CLI handle retains the write end through the reap checks.
    let writer = run.cli.stdin.as_ref().unwrap().as_raw_fd();
    let pipe = fs::read_link(format!("/proc/self/fd/{writer}")).unwrap();
    let reader = format!("/proc/{}/fd/0", worker.pid);
    while fs::read_link(&reader).unwrap() != pipe {
        assert!(Instant::now() < ready, "the worker reads the test's pipe");
        std::thread::sleep(Duration::from_millis(10));
    }
    for (member, stat) in run.members.iter().zip([leader, worker]) {
        let member = member.as_ref().expect("the Quint process is pinned");
        assert!(
            member.wrote(&stat).unwrap(),
            "the named Quint process is running: {stat:?}"
        );
    }
    (run, [leader, worker])
}

#[test]
fn a_signal_to_the_cli_stops_and_reaps_the_native_suffix_group() {
    const ROLE: &str = "KESTRIKE_TOOLS_SUFFIX_SIGNAL_SUBREAPER";
    if std::env::var_os(ROLE).is_none() {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .arg("--exact")
            .arg(crate::case_id(
                module_path!(),
                stringify!(a_signal_to_the_cli_stops_and_reaps_the_native_suffix_group),
            ))
            .arg("--nocapture")
            .env(ROLE, "1");
        let output = bounded(command, Duration::from_secs(60));
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("test result: ok. 1 passed;"),
            "isolated suffix signal case exited with {}\n{stdout}{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    crate::pre_push_checks::push::subreaper();
    let scratch = Scratch::within(scratch_root(), "suffix-signal");
    let base = &scratch.0;
    let out = base.join("out");
    let (mut run, stats) = start_suffix_signal_run(base);
    assert!(run.terminate_cli().unwrap(), "runner takes SIGTERM");
    let status = run
        .wait_cli(Duration::from_secs(15))
        .unwrap()
        .expect("runner exits after SIGTERM");
    assert_eq!(status.code(), Some(143));
    require_absent(&base.join("python-started"), "native case started Python").unwrap();
    let record = read_json(&out.join("results.json"), &"results.json".into(), MAX_FILE).unwrap();
    let record = object(&record);
    assert_eq!(field(record, "complete"), &Value::Bool(false));
    assert!(array(field(record, "results")).is_empty());
    let failure = object(field(record, "failure"));
    assert_eq!(text(field(failure, "case")), "suffix-safety");
    assert_eq!(
        text(field(failure, "reason")),
        "suffix-safety: the runner stopped on a signal (exit 143)"
    );

    // The CLI is already reaped. Any remaining child of this isolated process is an adopted
    // descendant, and waitpid detects it whether it is still running or has exited.
    // SAFETY: With a null status pointer and WNOHANG, waitpid touches no caller memory and
    // returns without blocking.
    let adopted = unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) };
    assert_eq!(
        adopted, -1,
        "the isolated test adopted a Quint descendant (waitpid returned {adopted})"
    );
    let error = io::Error::last_os_error();
    assert_eq!(error.raw_os_error(), Some(libc::ECHILD), "waitpid: {error}");
    for (member, stat) in run.members.iter().flatten().zip(stats) {
        assert!(
            member.reaped(),
            "Quint process {} in group {} remained after the runner exited",
            stat.pid,
            stat.group
        );
    }
}

#[test]
fn an_unwind_before_signalling_reaps_the_cli_and_both_quint_processes() {
    let scratch = Scratch::within(scratch_root(), "suffix-unwind");
    let base = &scratch.0;
    let (run, stats) = start_suffix_signal_run(base);
    let cli = Pinned::child(&run.cli);
    let members =
        stats.map(|stat| Pinned::carrying(stat.pid, "REPLAY_HOME", base.as_os_str()).unwrap());
    let stopped = std::panic::catch_unwind(move || {
        let _running = run;
        panic!("unwind before sending SIGTERM");
    });
    assert!(stopped.is_err());
    assert!(cli.reaped(), "CLI {} remained after unwind", cli.pid);
    for member in members {
        assert!(
            member.reaped(),
            "Quint {} remained after unwind",
            member.pid
        );
        member.released();
    }
    cli.released();
}

#[test]
fn bounds_artifact_reads_and_rejects_underflow_before_normalization() {
    let scratch = Scratch::within(scratch_root(), "suffix-evidence");
    let record = scratch.0.join("results.json");
    new_file(&record, r#"{"results":[{"seconds":-1e-999}]}"#);
    assert!(read_json(&record, &"results.json".into(), MAX_FILE).is_err());
    let artifact = scratch.0.join("quint.log");
    new_file(&artifact, "");
    for path in [&record, &artifact] {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_len(MAX_FILE + 1)
            .unwrap();
        assert!(
            regular(path)
                .unwrap_err()
                .contains(path.file_name().unwrap().to_str().unwrap())
        );
    }
    assert!(
        read_json(&record, &"results.json".into(), MAX_FILE)
            .unwrap_err()
            .to_string()
            .contains("results.json")
    );
}
#[test]
fn refuses_noncanonical_launched_loopback_ports() {
    let expected = json::parse_unique(r#"["--server-endpoint","127.0.0.1:{port}"]"#).unwrap();
    let out = Path::new("suffix-safety");
    for (endpoint, valid) in [
        ("127.0.0.1:1", true),
        ("127.0.0.1:65535", true),
        ("127.0.0.1:+43117", false),
        ("127.0.0.1:043117", false),
        ("127.0.0.1:0", false),
        ("127.0.0.1:65536", false),
    ] {
        let actual = ["--server-endpoint", endpoint].map(str::to_owned);
        let result = check_case_args(&actual, array(&expected), out);
        if valid {
            assert_eq!(result, Ok(()));
        } else {
            assert_eq!(
                result,
                Err(format!(
                    "launched argv differs for suffix-safety: {actual:?}"
                ))
            );
        }
    }
}

#[test]
fn rejects_a_wrong_launched_step_and_a_bridge_marker() {
    let expected = json::parse_unique(r#"["verify","case.qnt","--step","recipe"]"#).unwrap();
    let launched = ["verify", "case.qnt", "--step", "prefixed"].map(str::to_owned);
    assert!(
        check_case_args(
            &launched,
            array(&expected),
            Path::new("suffix-run-tombLost")
        )
        .is_err()
    );
    let scratch = Scratch::within(scratch_root(), "suffix-bridge-marker");
    let marker = scratch.0.join("python-started");
    require_absent(&marker, "the native selection tried to start Python").unwrap();
    new_file(&marker, "");
    assert_eq!(
        require_absent(&marker, "the native selection tried to start Python"),
        Err("the native selection tried to start Python".into())
    );
    assert!(PASS.is_match("PASS suffix-safety (1.23s)"));
    assert!(!PASS.is_match("PASS suffix-safety (1.234s)"));
}
