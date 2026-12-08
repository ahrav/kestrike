//! The replay starts the tool through `bash scripts/tool.sh peak-rss`, as the workspace lane does, for
//! each recorded case and compares the tool's stdout, stderr, exit status, refusal and case directory
//! entries with the script's recorded results. The library replay compares `peak_rss::verdict` with
//! the script's `check` on the same bytes. A row's named difference changes the script's text before
//! comparison. An intentional change to a recorded script rule retires the rows that depend on the rule
//! and records their names and the reason for retirement; the corpus stays in Git history.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::text::Text;

use super::Scratch;
use super::corpus::{self, Case, DIFFERENCES, Entry, Verdict};
use super::hold::landlock_refusal;
use crate::rust_lane::tool::{homes, host};
use crate::weaken_orderings::top;

pub(super) const SCRIPT: &str = "scripts/peak-rss.py";
pub(super) const BLOB: &str = "2996a86f52d5a633f18d922d0fe9296f51184f4c";
const LIMIT: Duration = Duration::from_secs(60);
const WORKERS: usize = 8;

pub(super) const DOCUMENTS: [(&str, &str); 4] = [
    ("library", "replay_recorded.json"),
    ("run", "replay_run_recorded.json"),
    ("check", "replay_check_recorded.json"),
    ("holds", "replay_holds_recorded.json"),
];

pub(super) fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

pub(super) fn bytes(value: &[u8]) -> Value {
    match str::from_utf8(value) {
        Ok(spelled) => text(spelled),
        Err(_) => {
            let mut hex = Object::new();
            let spelled: String = value.iter().map(|byte| format!("{byte:02x}")).collect();
            hex.insert("hex", text(&spelled));
            Value::Object(hex)
        }
    }
}

pub(super) fn texts<'a>(values: impl IntoIterator<Item = &'a str>) -> Value {
    Value::Array(values.into_iter().map(text).collect())
}

pub(super) fn spelled(value: Option<&Value>) -> Result<String, String> {
    match value {
        Some(Value::String(held)) => held
            .to_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("{held:?} is no UTF-8 text")),
        other => Err(format!("a text, not {other:?}")),
    }
}

pub(super) fn object(value: Option<&Value>) -> Result<&Object, String> {
    match value {
        Some(Value::Object(held)) => Ok(held),
        other => Err(format!("an object, not {other:?}")),
    }
}

fn items(value: Option<&Value>) -> Result<&[Value], String> {
    match value {
        Some(Value::Array(held)) => Ok(held),
        other => Err(format!("a list, not {other:?}")),
    }
}

fn decoded(value: Option<&Value>) -> Result<Vec<u8>, String> {
    if let Some(Value::Object(hex)) = value {
        let digits = spelled(hex.get("hex"))?;
        return (0..digits.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(digits.get(at..at + 2).unwrap_or("?"), 16))
            .collect::<Result<_, _>>()
            .map_err(|error| format!("{digits}: {error}"));
    }
    spelled(value).map(String::into_bytes)
}

pub(super) const STREAMS: [&str; 4] = ["stdout", "stderr", "exit", "refusal"];

pub(super) fn case_inputs(case: &Case) -> Object {
    let setup = case.setup.iter().map(|entry| match entry {
        Entry::Dir(path) => texts(["dir", path]),
        Entry::File(path, mode, data) => Value::Array(vec![
            text("file"),
            text(path),
            Value::Integer(Integer::from(u64::from(*mode))),
            bytes(data),
        ]),
        Entry::Link(path, target) => texts(["link", path, target]),
    });
    let env = case
        .env
        .iter()
        .map(|(name, value)| texts([name.as_str(), value.as_str()]));
    let mut held = Object::new();
    held.insert("name", text(&case.name));
    held.insert("source", text(case.source));
    held.insert("words", texts(case.words.iter().map(String::as_str)));
    held.insert("stdin", bytes(&case.stdin));
    held.insert("setup", Value::Array(setup.collect()));
    held.insert("env", Value::Array(env.collect()));
    held.insert("peaks", texts(case.peaks.iter().map(String::as_str)));
    held.insert("landlock", Value::Bool(case.landlock));
    held.insert("differences", texts(case.differences.iter().copied()));
    held
}

pub(super) fn verdict_inputs(row: &Verdict) -> Object {
    let mut held = Object::new();
    held.insert("name", text(&row.name));
    held.insert("source", text(row.source));
    held.insert("data", bytes(&row.data));
    held.insert("pattern", text(&row.pattern));
    held.insert("bound", Value::Integer(Integer::from(row.bound)));
    held.insert("what", row.what.as_deref().map_or(Value::Null, text));
    held.insert("differences", texts(row.differences.iter().copied()));
    held
}

pub(super) fn differences() -> Object {
    let mut held = Object::new();
    for difference in DIFFERENCES {
        let mut stated = Object::new();
        stated.insert("why", text(difference.why));
        stated.insert("stream", text(difference.stream));
        stated.insert("script", text(difference.script));
        stated.insert("tool", text(difference.tool));
        held.insert(difference.id, Value::Object(stated));
    }
    held
}

fn replaced(data: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    if from.is_empty() {
        return data.to_vec();
    }
    let mut out = Vec::with_capacity(data.len());
    let mut at = 0;
    while let Some(found) = data[at..]
        .windows(from.len())
        .position(|window| window == from)
    {
        out.extend_from_slice(&data[at..at + found]);
        out.extend_from_slice(to);
        at += found + from.len();
    }
    out.extend_from_slice(&data[at..]);
    out
}

/// `refusal` returns `Value::Null` where `exit` is `exit 0`, and otherwise the last nonempty line of
/// `stderr`, or of `stdout` where `stderr` holds none.
pub(super) fn refusal(exit: &str, stdout: &[u8], stderr: &[u8]) -> Value {
    if exit == "exit 0" {
        return Value::Null;
    }
    let last = |stream: &[u8]| -> Option<Vec<u8>> {
        let mut lines = stream.split(|byte| *byte == b'\n');
        lines.rfind(|line| !line.is_empty()).map(<[u8]>::to_vec)
    };
    last(stderr)
        .or_else(|| last(stdout))
        .map_or(Value::Null, |line| bytes(&line))
}

pub(super) enum Arm<'a> {
    Script(&'a Path),
    Tool,
}

fn made(path: &Path, mode: u32, data: &[u8]) -> File {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file.write_all(data).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    file
}

fn listed(
    dir: &Path,
    below: &str,
    peaks: &[String],
    marked: &dyn Fn(&[u8]) -> Vec<u8>,
    out: &mut Vec<Value>,
) {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    for name in names {
        let path = dir.join(&name);
        let relative = format!(
            "{below}{}",
            name.to_str().expect("a case's names are UTF-8")
        );
        let kind = fs::symlink_metadata(&path).unwrap().file_type();
        if kind.is_symlink() {
            let target = fs::read_link(&path).unwrap();
            out.push(Value::Array(vec![
                text(&relative),
                text("link"),
                bytes(&marked(target.as_os_str().as_bytes())),
            ]));
        } else if kind.is_dir() {
            out.push(texts([relative.as_str(), "dir"]));
            listed(&path, &format!("{relative}/"), peaks, marked, out);
        } else if kind.is_file() {
            let mut data = marked(&fs::read(&path).unwrap());
            if peaks.contains(&relative) {
                data = peaked(&data);
            }
            out.push(Value::Array(vec![
                text(&relative),
                text("file"),
                bytes(&data),
            ]));
        } else {
            out.push(texts([relative.as_str(), "other"]));
        }
    }
}

fn peaked(data: &[u8]) -> Vec<u8> {
    let row =
        regex::bytes::Regex::new(r"(?m)^([^\n]*\t(?:exit|signal) [0-9]+\t)[0-9]{1,19}$").unwrap();
    row.replace_all(data, &b"${1}{peak}"[..]).into_owned()
}

fn waited(mut child: std::process::Child, shown: &str) -> std::process::ExitStatus {
    let deadline = Instant::now() + LIMIT;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{shown} did not end in {LIMIT:?}");
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// `outcome` runs `case` in a directory of its own and returns its standard streams, its end, its
/// refusal and the entries of that directory, with the directory's path as `{dir}`, the script's
/// directory as `{script}` and each measured peak of a `peaks` file as `{peak}`.
pub(super) fn outcome(case: &Case, arm: &Arm) -> Object {
    let scratch = Scratch::new("replay");
    let (dir, io) = (scratch.0.join("case"), scratch.0.join("io"));
    for directory in [&dir, &io] {
        DirBuilder::new().mode(0o700).create(directory).unwrap();
    }
    let shown = dir.to_str().expect("the scratch path is UTF-8").to_owned();
    let at = |value: &str| value.replace(corpus::DIR, &shown);
    for entry in &case.setup {
        match entry {
            Entry::Dir(path) => DirBuilder::new()
                .mode(0o755)
                .create(dir.join(path))
                .unwrap(),
            Entry::File(path, mode, data) => drop(made(&dir.join(path), *mode, data)),
            Entry::Link(path, target) => symlink(at(target), dir.join(path)).unwrap(),
        }
    }
    drop(made(&io.join("stdin"), 0o600, &case.stdin));
    let (stdout, stderr) = (
        made(&io.join("stdout"), 0o600, b""),
        made(&io.join("stderr"), 0o600, b""),
    );
    let (mut command, script) = match arm {
        Arm::Tool => {
            let mut command = Command::new("bash");
            command
                .arg(top().join("scripts/tool.sh"))
                .arg(kestrike_tools::tools::peak_rss::NAME);
            (command, None)
        }
        Arm::Script(path) => {
            let mut command = Command::new("python3");
            command.arg("-B").arg(path);
            (command, path.parent())
        }
    };
    command
        .args(case.words.iter().map(|word| at(word)))
        .current_dir(&dir)
        .env_clear();
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
    command
        .envs(homes())
        .env("RUSTUP_AUTO_INSTALL", "0")
        .env("PYTHONDONTWRITEBYTECODE", "1");
    for (name, value) in &case.env {
        command.env(name, at(value));
    }
    command
        .stdin(Stdio::from(File::open(io.join("stdin")).unwrap()))
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr));
    let shown_command = format!("{command:?}");
    let status = waited(command.spawn().unwrap(), &shown_command);
    let exit = match (status.code(), status.signal()) {
        (Some(code), _) => format!("exit {code}"),
        (_, Some(number)) => format!("signal {number}"),
        _ => panic!("{shown_command} ended as {status:?}"),
    };
    let marked = |data: &[u8]| -> Vec<u8> {
        let data = replaced(data, shown.as_bytes(), corpus::DIR.as_bytes());
        let probe = regex::bytes::Regex::new(r"(peak-rss(?:\.py)?\.holds\.)[0-9a-f]{32}").unwrap();
        let data = probe.replace_all(&data, &b"${1}{random}"[..]).into_owned();
        match script {
            Some(place) => replaced(&data, place.as_os_str().as_bytes(), b"{script}"),
            None => data,
        }
    };
    let (out, err) = (
        marked(&fs::read(io.join("stdout")).unwrap()),
        marked(&fs::read(io.join("stderr")).unwrap()),
    );
    let mut files = Vec::new();
    listed(&dir, "", &case.peaks, &marked, &mut files);
    let mut held = Object::new();
    held.insert("refusal", refusal(&exit, &out, &err));
    held.insert("stdout", bytes(&out));
    held.insert("stderr", bytes(&err));
    held.insert("exit", text(&exit));
    held.insert("files", Value::Array(files));
    held
}

pub(super) fn outcomes(cases: &[Case], arm: &Arm) -> Vec<Object> {
    let next = AtomicUsize::new(0);
    let mut slots: Vec<Option<Object>> = vec![None; cases.len()];
    thread::scope(|scope| {
        let workers: Vec<_> = (0..WORKERS)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        let Some(case) = cases.get(at) else {
                            break done;
                        };
                        done.push((at, outcome(case, arm)));
                    }
                })
            })
            .collect();
        for worker in workers {
            for (at, held) in worker.join().expect("a replay worker ends") {
                slots[at] = Some(held);
            }
        }
    });
    slots
        .into_iter()
        .map(|slot| slot.expect("each case ran"))
        .collect()
}

pub(super) fn path_of(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/peak_rss")
        .join(file)
}

pub(super) fn loaded(file: &str) -> Value {
    let read = fs::read_to_string(path_of(file)).unwrap_or_else(|error| panic!("{file}: {error}"));
    json::parse(&read).unwrap_or_else(|error| panic!("{file}: {error:?}"))
}

pub(super) fn git(args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    command
        .arg("--no-replace-objects")
        .arg("-C")
        .arg(top())
        .args(args)
        .stdin(Stdio::null());
    for (name, _) in std::env::vars_os() {
        if name.as_bytes().starts_with(b"GIT_") {
            command.env_remove(name);
        }
    }
    let ran = command
        .output()
        .map_err(|error| format!("git {args:?}: {error}"))?;
    if !ran.status.success() {
        return Err(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&ran.stderr).trim_end()
        ));
    }
    String::from_utf8(ran.stdout)
        .map(|out| out.trim_end().to_owned())
        .map_err(|error| format!("git {args:?}: {error}"))
}

/// `provenance` requires `script == SCRIPT`, `blob == BLOB`, `base:SCRIPT` to resolve to `BLOB`,
/// and `base` to be an ancestor of `HEAD`.
pub(super) fn provenance(recorded: &Object) -> Result<(), String> {
    let script = spelled(recorded.get("script"))?;
    let blob = spelled(recorded.get("blob"))?;
    let base = spelled(recorded.get("base"))?;
    if script != SCRIPT || blob != BLOB {
        return Err(format!(
            "the document names {script} at {blob}, not {SCRIPT} at {BLOB}"
        ));
    }
    let held = git(&[
        "rev-parse",
        "--verify",
        "--end-of-options",
        &format!("{base}:{SCRIPT}"),
    ])?;
    if held != blob {
        return Err(format!(
            "the base {base} holds {SCRIPT} at {held}, not {blob}"
        ));
    }
    git(&["merge-base", "--is-ancestor", &base, "HEAD"])
        .map_err(|error| format!("the base {base} is no ancestor of HEAD: {error}"))?;
    Ok(())
}

/// `rows` returns, for each of `inputs`, the row of its name, which matches every field of that
/// input and holds every key of `outputs`. The document must pass `provenance`, its recorded
/// differences must match the corpus, and `cases` must be nonempty and as long as `inputs`.
pub(super) fn rows<'a>(
    document: &'a Value,
    inputs: &[Object],
    outputs: &[&str],
) -> Result<Vec<&'a Object>, String> {
    let held = object(Some(document))?;
    let recorded = object(held.get("recorded"))?;
    provenance(recorded)?;
    if object(recorded.get("differences"))? != &differences() {
        return Err("the recorded differences are not the corpus's".into());
    }
    let cases = items(held.get("cases"))?;
    if cases.is_empty() {
        return Err("the document holds no case".into());
    }
    let mut found = Vec::new();
    for wanted in inputs {
        let name = spelled(wanted.get("name"))?;
        let row = cases
            .iter()
            .filter_map(|row| object(Some(row)).ok())
            .find(|row| spelled(row.get("name")).is_ok_and(|held| held == name))
            .ok_or_else(|| format!("no row for the case {name}"))?;
        for (key, value) in wanted.iter() {
            if row.get(&key.to_string()) != Some(value) {
                return Err(format!("{name}: the row's {key} is not the corpus's"));
            }
        }
        if let Some(member) = outputs.iter().find(|member| row.get(member).is_none()) {
            return Err(format!("{name}: no {member} recorded"));
        }
        found.push(row);
    }
    if cases.len() != inputs.len() {
        return Err(format!("{} rows for {} cases", cases.len(), inputs.len()));
    }
    Ok(found)
}

/// `expected` applies each difference the row names to the script's recorded streams and exit, and
/// returns them with their refusal, copying `files` where `row` holds that key.
pub(super) fn expected(row: &Object, stated: &Object) -> Result<Object, String> {
    let name = spelled(row.get("name"))?;
    let mut streams: BTreeMap<&str, Vec<u8>> = BTreeMap::new();
    for stream in ["stdout", "stderr"] {
        streams.insert(stream, decoded(row.get(stream))?);
    }
    streams.insert("exit", spelled(row.get("exit"))?.into_bytes());
    let recorded = refusal(
        &String::from_utf8_lossy(&streams["exit"]),
        &streams["stdout"],
        &streams["stderr"],
    );
    if row.get("refusal") != Some(&recorded) {
        return Err(format!("{name}: the recorded refusal is not its streams'"));
    }
    let mut files = match row.get("files") {
        Some(listed) => items(Some(listed))?.to_vec(),
        None => Vec::new(),
    };
    for id in items(row.get("differences"))? {
        let id = spelled(Some(id))?;
        let difference =
            object(stated.get(&id)).map_err(|error| format!("{name}: {id}: {error}"))?;
        let stream = spelled(difference.get("stream"))?;
        let (script, tool) = (
            spelled(difference.get("script"))?,
            spelled(difference.get("tool"))?,
        );
        if stream == "files" {
            let before = files.len();
            files.retain(|entry| {
                !matches!(entry, Value::Array(entry) if entry.first() == Some(&text(&script)))
            });
            if files.len() == before {
                return Err(format!(
                    "{name}: the recorded files hold no {script} of {id}"
                ));
            }
            continue;
        }
        let held = streams
            .get_mut(stream.as_str())
            .ok_or_else(|| format!("{name}: {id} names the stream {stream}"))?;
        if script.is_empty() {
            *held = tool.into_bytes();
        } else if held
            .windows(script.len())
            .any(|window| window == script.as_bytes())
        {
            *held = replaced(held, script.as_bytes(), tool.as_bytes());
        } else {
            return Err(format!(
                "{name}: the recorded {stream} holds no {script:?} of {id}"
            ));
        }
    }
    let exit = String::from_utf8(streams["exit"].clone()).map_err(|error| error.to_string())?;
    let mut held = Object::new();
    held.insert(
        "refusal",
        refusal(&exit, &streams["stdout"], &streams["stderr"]),
    );
    held.insert("stdout", bytes(&streams["stdout"]));
    held.insert("stderr", bytes(&streams["stderr"]));
    held.insert("exit", text(&exit));
    if row.get("files").is_some() {
        held.insert("files", Value::Array(files));
    }
    Ok(held)
}

pub(super) fn mismatches(row: &Object, stated: &Object, got: &Object) -> Vec<String> {
    let name = spelled(row.get("name")).unwrap_or_default();
    let wanted = match expected(row, stated) {
        Ok(wanted) => wanted,
        Err(reason) => return vec![reason],
    };
    let shown = |value: Option<&Value>| value.map_or_else(|| "nothing".to_owned(), json::text);
    wanted
        .iter()
        .filter(|(key, value)| got.get(&key.to_string()) != Some(value))
        .map(|(key, value)| {
            let tool = shown(got.get(&key.to_string()));
            format!(
                "{name}: {key}: the script's {} against the tool's {tool}",
                json::text(value)
            )
        })
        .collect()
}

pub(super) fn verdict_outcome(row: &Verdict) -> Object {
    let what = row.what.as_deref().map(OsStr::new);
    let bound = Integer::from(row.bound);
    let (code, line) = kestrike_tools::peak_rss::verdict(
        &row.data,
        OsStr::new("peak-rss.txt"),
        OsStr::new(&row.pattern),
        &bound,
        what,
    );
    let mut stdout = line
        .to_os()
        .expect("a verdict's line is an OS string")
        .into_vec();
    stdout.push(b'\n');
    let exit = format!("exit {code}");
    let mut held = Object::new();
    held.insert("refusal", refusal(&exit, &stdout, b""));
    held.insert("stdout", bytes(&stdout));
    held.insert("stderr", text(""));
    held.insert("exit", text(&exit));
    held
}

pub(super) fn library_mismatches(document: &Value) -> Result<(usize, Vec<String>), String> {
    let corpus = corpus::library();
    let inputs: Vec<Object> = corpus.iter().map(verdict_inputs).collect();
    let found = rows(document, &inputs, &STREAMS)?;
    let stated = differences();
    let mut failed = Vec::new();
    for (row, case) in found.iter().zip(&corpus) {
        failed.extend(mismatches(row, &stated, &verdict_outcome(case)));
    }
    Ok((found.len(), failed))
}

/// `command_mismatches` returns the count of cases it ran through the launcher and each mismatch;
/// where `landlock_refusal` gives a reason, it skips the cases that set `landlock`.
pub(super) fn command_mismatches(
    document: &Value,
    cases: &[Case],
) -> Result<(usize, Vec<String>), String> {
    let inputs: Vec<Object> = cases.iter().map(case_inputs).collect();
    let mut outputs = STREAMS.to_vec();
    outputs.push("files");
    let found = rows(document, &inputs, &outputs)?;
    if host().is_none() {
        return Err("the launcher found no pinned toolchain, so no case ran".into());
    }
    let refused = landlock_refusal();
    let (run, skipped): (Vec<_>, Vec<_>) = found
        .into_iter()
        .zip(cases)
        .partition(|(_, case)| !case.landlock || refused.is_none());
    if let Some(reason) = refused.filter(|_| !skipped.is_empty()) {
        println!(
            "skipped: {} cases need a Landlock domain: {reason}",
            skipped.len()
        );
    }
    let started: Vec<Case> = run.iter().map(|(_, case)| (*case).clone()).collect();
    let got = outcomes(&started, &Arm::Tool);
    let stated = differences();
    let mut failed = Vec::new();
    for ((row, _), held) in run.iter().zip(&got) {
        failed.extend(mismatches(row, &stated, held));
    }
    Ok((run.len(), failed))
}

fn replayed(result: Result<(usize, Vec<String>), String>) {
    let (ran, failed) = result.unwrap_or_else(|reason| panic!("the replay is refused: {reason}"));
    assert!(ran > 0, "the replay ran no case");
    println!("replayed {ran} cases");
    assert!(
        failed.is_empty(),
        "{} of {ran} cases differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

#[test]
fn the_library_s_verdict_replays_the_script_s_check_on_each_recorded_record() {
    replayed(library_mismatches(&loaded(DOCUMENTS[0].1)));
}

#[test]
fn each_run_case_replays_through_the_launcher() {
    replayed(command_mismatches(&loaded(DOCUMENTS[1].1), &corpus::run()));
}

#[test]
fn each_check_case_replays_through_the_launcher() {
    replayed(command_mismatches(
        &loaded(DOCUMENTS[2].1),
        &corpus::check(),
    ));
}

#[test]
fn each_holds_case_replays_through_the_launcher() {
    replayed(command_mismatches(
        &loaded(DOCUMENTS[3].1),
        &corpus::holds(),
    ));
}

fn members(document: &mut Value) -> &mut Object {
    match document {
        Value::Object(held) => held,
        other => panic!("a document is an object, not {other:?}"),
    }
}

fn cases_of(document: &mut Value) -> &mut Vec<Value> {
    match members(document).get_mut("cases") {
        Some(Value::Array(cases)) => cases,
        other => panic!("a document's cases are a list, not {other:?}"),
    }
}

fn row_named<'a>(document: &'a mut Value, name: &str) -> &'a mut Object {
    cases_of(document)
        .iter_mut()
        .find_map(|row| match row {
            Value::Object(row) if spelled(row.get("name")).is_ok_and(|held| held == name) => {
                Some(row)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("the document holds the row {name}"))
}

fn recorded_of(document: &mut Value) -> &mut Object {
    match members(document).get_mut("recorded") {
        Some(Value::Object(recorded)) => recorded,
        other => panic!("a document's head is an object, not {other:?}"),
    }
}

fn alone(document: &Value, cases: &[Case], name: &str) -> (Value, Case) {
    let mut held = document.clone();
    let row = row_named(&mut held, name).clone();
    *cases_of(&mut held) = vec![Value::Object(row)];
    let case = cases
        .iter()
        .find(|case| case.name == name)
        .expect("the corpus holds the case")
        .clone();
    (held, case)
}

#[test]
fn the_replay_refuses_a_missing_row_a_missing_output_another_provenance_and_no_case() {
    let document = loaded(DOCUMENTS[0].1);
    let (ran, failed) = library_mismatches(&document).expect("the recorded document replays");
    assert_eq!((ran > 0, failed.len()), (true, 0), "{failed:?}");
    let named = "lane bound: the bound, kestrike-[0-9a-f]+";
    let refused = |change: &dyn Fn(&mut Value)| {
        let mut changed = document.clone();
        change(&mut changed);
        library_mismatches(&changed).expect_err("the changed document is refused")
    };
    let missing = refused(&|held| cases_of(held).retain(|row| !json::text(row).contains(named)));
    assert_eq!(missing, format!("no row for the case {named}"));
    let unrecorded = refused(&|held| drop(row_named(held, named).remove("stdout")));
    assert_eq!(unrecorded, format!("{named}: no stdout recorded"));
    let blob = refused(&|held| recorded_of(held).insert("blob", text(&"0".repeat(40))));
    assert!(
        blob.starts_with(&format!("the document names {SCRIPT} at 0000")),
        "{blob}"
    );
    let base = refused(&|held| recorded_of(held).insert("base", text(&"1".repeat(40))));
    assert!(base.contains("git "), "{base}");
    let empty = refused(&|held| cases_of(held).clear());
    assert_eq!(empty, "the document holds no case");
}

#[test]
fn a_changed_verdict_a_dropped_difference_or_a_changed_file_fails_the_replay() {
    let document = loaded(DOCUMENTS[0].1);
    let named = "lane bound: the bound, kestrike-[0-9a-f]+";
    let mut flipped = document.clone();
    let row = row_named(&mut flipped, named);
    row.insert("exit", text("exit 1"));
    let stdout = decoded(row.get("stdout")).unwrap();
    row.insert("refusal", refusal("exit 1", &stdout, b""));
    let (_, failed) = library_mismatches(&flipped).expect("the changed document's rows stand");
    assert_eq!(failed.len(), 2, "{failed:?}");
    assert!(
        failed[0].starts_with(&format!("{named}: refusal: ")),
        "{failed:?}"
    );
    assert!(
        failed[1].starts_with(&format!("{named}: exit: ")),
        "{failed:?}"
    );
    let utf8 = "lane bound: bytes that are no UTF-8, kestrike-[0-9a-f]+";
    let row = row_named(&mut flipped, utf8);
    row.insert("differences", texts([]));
    let stated = differences();
    let row = row.clone();
    let case = corpus::library()
        .into_iter()
        .find(|case| case.name == utf8)
        .unwrap();
    assert!(
        mismatches(&row, &stated, &verdict_outcome(&case))
            .iter()
            .any(|line| line.starts_with(&format!("{utf8}: stdout: ")))
    );

    let runs = loaded(DOCUMENTS[1].1);
    let corpus = corpus::run();
    for name in [
        "an exit of 3 with both streams",
        "no words",
        "a record with earlier rows",
    ] {
        let (held, case) = alone(&runs, &corpus, name);
        let (ran, failed) = command_mismatches(&held, std::slice::from_ref(&case)).unwrap();
        assert_eq!((ran, failed.len()), (1, 0), "{failed:?}");
    }
    let (mut held, case) = alone(&runs, &corpus, "an exit of 3 with both streams");
    let row = row_named(&mut held, &case.name);
    row.insert("exit", text("exit 0"));
    row.insert("refusal", Value::Null);
    let (_, failed) = command_mismatches(&held, std::slice::from_ref(&case)).unwrap();
    assert!(
        failed.iter().any(|line| line.contains(": exit: ")),
        "{failed:?}"
    );
    let (mut held, mut case) = alone(&runs, &corpus, "no words");
    case.differences.clear();
    row_named(&mut held, &case.name).insert("differences", texts([]));
    let (_, failed) = command_mismatches(&held, std::slice::from_ref(&case)).unwrap();
    assert!(
        failed.iter().any(|line| line.contains(": stderr: ")),
        "{failed:?}"
    );
    let (mut held, case) = alone(&runs, &corpus, "a record with earlier rows");
    let row = row_named(&mut held, &case.name);
    let recorded = json::text(row.get("files").unwrap());
    let listed = recorded.replace("earlier\\texit 0\\t{peak}\\n", "");
    assert_ne!(
        listed, recorded,
        "the recorded record holds the earlier row"
    );
    row.insert("files", json::parse(&listed).unwrap());
    let (_, failed) = command_mismatches(&held, std::slice::from_ref(&case)).unwrap();
    assert!(
        failed.iter().any(|line| line.contains(": files: ")),
        "{failed:?}"
    );
}
