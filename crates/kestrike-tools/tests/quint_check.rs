#![cfg(target_os = "linux")]
//! The tools binary's `quint-check` runs the case `typecheck` under `sh` stand-ins for Quint, Java and
//! `python3`, in a scratch directory of its own. `quint_check_recorded.json` holds the runs of
//! `quint/check.py` on the same arrangements; each case holds the tool's exit, standard streams and
//! output tree to a recorded run's, with the scratch path written `{dir}`, the seconds of a `PASS` line
//! and of each result left out, `date`, `revision` and `dirty` of `results.json` left out, and each
//! `.qnt` file by its SHA-256.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{ErrorKind, Read};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::temp_dir::make_temp_dir;

use crate::restart::{executable, waitable};
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `WITHIN` bounds one run and the wait for the stand-in's marker.
const WITHIN: Duration = Duration::from_secs(120);
/// The Quint stand-in that ends the case at once; `typecheck` passes on its empty log.
const PASSES: &str = "#!/bin/sh\n[ \"$1\" != --version ] || exec echo 0.33.0\nexit 0\n";
/// The Quint stand-in that makes `started` beside itself and then sleeps, so the case can stop the
/// run during `typecheck`.
const HANGS: &str = "#!/bin/sh\n[ \"$1\" != --version ] || exec echo 0.33.0\n: > \"${0%/*}/started\"\nexec sleep 30\n";

pub(super) fn tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

/// `Scratch` owns a directory made under the scratch root and removes its tree on drop.
pub(super) struct Scratch(pub(super) PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `scratch` makes a directory that holds `quint` with the text `quint`, and `bin/java`, which prints
/// `stub`, each at mode 0755.
pub(super) fn scratch(quint: &str) -> Scratch {
    let root = scratch_root()
        .canonicalize()
        .expect("the scratch root resolves");
    let dir = Scratch(make_temp_dir("quint-check-", &root).expect("the scratch directory is made"));
    fs::create_dir(dir.0.join("bin")).expect("bin is made");
    for (name, text) in [("quint", quint), ("bin/java", "#!/bin/sh\necho stub\n")] {
        executable(&dir.0.join(name), text);
    }
    dir
}

pub(super) fn tool(top: &Path) -> Command {
    let mut command = Command::new(BINARY);
    command.arg(top).arg("quint-check");
    command
}

/// `start` runs `command` in `dir` with `dir/bin` prepended to the inherited `PATH`.
fn start(command: Command, dir: &Path, workers: &str) -> Child {
    let mut searched = dir.join("bin").into_os_string();
    searched.push(":");
    searched.push(std::env::var_os("PATH").unwrap_or_default());
    started(command, dir, workers, &searched)
}

/// `started` runs `command` in `dir` with `PATH` set to `path`, as the leader of a new process group,
/// with `--workers` set to `workers` and `--case` set to `typecheck`.
fn started(mut command: Command, dir: &Path, workers: &str, path: &OsStr) -> Child {
    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
    command
        .arg("--quint")
        .arg(dir.join("quint"))
        .args(["--workers", workers, "--case", "typecheck", "--output"])
        .arg(dir.join("out"))
        .current_dir(dir)
        .env("PATH", path)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command.spawn().expect("the run starts")
}

/// What one run leaves: its exit code, its standard output and error, and each entry under `out` by
/// its path relative to the scratch directory, including the `out/` prefix: a file with its text and a
/// directory, named with a trailing `/`, with no text. `made` is whether `out` exists.
#[derive(Debug, PartialEq)]
pub(super) struct Outcome {
    pub(super) code: Option<i32>,
    pub(super) out: String,
    pub(super) err: String,
    pub(super) made: bool,
    pub(super) files: BTreeMap<String, String>,
}

/// `ended` waits for `child` up to [`WITHIN`], killing its process group and failing the case past it,
/// and returns what the run left in `dir`.
pub(super) fn ended(mut child: Child, dir: &Path) -> Outcome {
    let deadline = Instant::now() + WITHIN;
    let status = loop {
        if let Some(status) = child.try_wait().expect("the run is waited on") {
            break status;
        }
        if Instant::now() >= deadline {
            let pid = libc::pid_t::try_from(child.id()).expect("a process id");
            // SAFETY: `kill` takes two integers; `child` stands unreaped with this thread its one
            // waiter, so `-pid` names the group it leads.
            let killed = unsafe { libc::kill(-pid, libc::SIGKILL) };
            let error = std::io::Error::last_os_error();
            let _ = child.wait();
            assert_eq!(killed, 0, "the run's group takes SIGKILL: {error}");
            panic!("the run ends within {WITHIN:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(status.signal(), None, "a signal ended the run: {status}");
    let place = dir.to_str().expect("the scratch path is text");
    let read = |stream: Option<&mut dyn Read>| {
        let mut text = String::new();
        stream
            .expect("the stream is piped")
            .read_to_string(&mut text)
            .expect("the stream reads");
        text.replace(place, "{dir}")
    };
    let out = read(child.stdout.as_mut().map(|s| s as &mut dyn Read));
    let out = out
        .split_inclusive('\n')
        .map(|line| {
            if let Some((head, duration)) = line.split_once(" (")
                && head.starts_with("PASS ")
                && let Some(duration) = duration.strip_suffix("s)\n")
                && duration
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || byte == b'.')
                && duration.parse::<f64>().is_ok_and(f64::is_finite)
            {
                format!("{head}\n")
            } else {
                line.to_owned()
            }
        })
        .collect();
    let err = read(child.stderr.as_mut().map(|s| s as &mut dyn Read));
    let made = match fs::symlink_metadata(dir.join("out")) {
        Ok(_) => true,
        Err(error) if error.kind() == ErrorKind::NotFound => false,
        Err(error) => panic!("out cannot be read: {error}"),
    };
    let mut files = BTreeMap::new();
    let mut directories = if made {
        vec![dir.join("out")]
    } else {
        Vec::new()
    };
    while let Some(directory) = directories.pop() {
        let entries = fs::read_dir(&directory).expect("the directory reads");
        for entry in entries {
            let entry = entry.expect("the entry reads");
            let path = entry.path();
            let name = path.strip_prefix(dir).expect("below the scratch directory");
            let name = name.to_str().expect("the name is text").to_owned();
            let kind = entry.file_type().expect("the entry's type reads");
            if kind.is_dir() {
                files.insert(format!("{name}/"), String::new());
                directories.push(path);
                continue;
            }
            assert!(kind.is_file(), "{name} is a file or a directory");
            let text = fs::read_to_string(&path).expect("the file reads");
            let text = if name == "out/results.json" {
                timeless(&text)
            } else {
                text
            };
            files.insert(name, text.replace(place, "{dir}"));
        }
    }
    Outcome {
        code: status.code(),
        out,
        err,
        made,
        files,
    }
}

/// `timeless` is the record `text` with `date` and each result's `seconds` removed, as one line.
fn timeless(text: &str) -> String {
    let Value::Object(mut record) = json::parse_unique(text).expect("the record parses") else {
        panic!("the record is an object");
    };
    assert!(
        matches!(record.remove("date"), Some(Value::String(_))),
        "the record holds a date string"
    );
    let Some(Value::Array(results)) = record.get_mut("results") else {
        panic!("the record holds a result array");
    };
    for result in results {
        let Value::Object(result) = result else {
            panic!("a result is an object");
        };
        assert!(
            matches!(
                result.remove("seconds"),
                Some(Value::Integer(_) | Value::Float(_))
            ),
            "a result holds numeric seconds"
        );
    }
    json::line(&Value::Object(record))
}

/// The labels of the rows of `quint_check_recorded.json`, in their order.
const LABELS: [&str; 3] = ["passed", "refused", "stopped"];
/// The blob of `quint/check.py` that every row was recorded from.
const RUNNER: &str = "8747df080ea10438b2836b802fe1524cc37038d0";
/// The `python3` stand-in creates `python-started` in the scratch directory when started.
const PYTHON3: &str = "#!/bin/sh\n: > \"${0%/*}/../python-started\"\nexit 97\n";

fn text<'a>(row: &'a json::Object, key: &str) -> &'a str {
    match row.get(key) {
        Some(Value::String(text)) => text.to_str().unwrap_or(""),
        _ => "",
    }
}

/// `rows` requires `recorded.blob` to equal [`RUNNER`], `recorded.python` to equal `3.9.25`, and the
/// rows' labels to equal [`LABELS`].
fn rows(document: &str) -> Result<Vec<json::Object>, String> {
    let Ok(Value::Object(document)) = json::parse_unique(document) else {
        return Err("the recording is no JSON object".into());
    };
    let Some(Value::Object(head)) = document.get("recorded") else {
        return Err("the recording holds no head".into());
    };
    if text(head, "blob") != RUNNER || text(head, "python") != "3.9.25" {
        return Err("the head names another runner blob or interpreter".into());
    }
    let Some(Value::Array(rows)) = document.get("rows") else {
        return Err("the recording holds no rows".into());
    };
    let rows = rows
        .iter()
        .map(|row| match row {
            Value::Object(row) => Ok(row.clone()),
            _ => Err("a row is no object".to_owned()),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let labels: Vec<_> = rows.iter().map(|row| text(row, "label")).collect();
    if labels != LABELS {
        return Err(format!("the rows are {labels:?}"));
    }
    Ok(rows)
}

fn recorded() -> Vec<json::Object> {
    rows(include_str!("quint_check_recorded.json")).expect("the recording holds its rows")
}

/// `run` starts the tool with `top`, the Quint stand-in `row.quint` and the workers `row.workers`,
/// with [`PYTHON3`] on the search path, and calls `stop` on the child ahead of the wait. It returns
/// the [`Outcome`] and whether `python-started` exists.
fn run(row: &json::Object, top: &Path, stop: impl Fn(&mut Child, &Path)) -> (Outcome, bool) {
    let quint = match text(row, "quint") {
        "passes" => PASSES,
        "hangs" => HANGS,
        other => panic!("the row names the stand-in {other:?}"),
    };
    let dir = scratch(quint);
    executable(&dir.0.join("bin/python3"), PYTHON3);
    if top.is_relative() {
        std::os::unix::fs::symlink(tree(), dir.0.join(top)).expect("the link is made");
    }
    let mut child = start(tool(top), &dir.0, text(row, "workers"));
    stop(&mut child, &dir.0);
    let outcome = ended(child, &dir.0);
    let started = match fs::symlink_metadata(dir.0.join("python-started")) {
        Ok(_) => true,
        Err(error) if error.kind() == ErrorKind::NotFound => false,
        Err(error) => panic!("the marker cannot be read: {error}"),
    };
    (outcome, started)
}

/// `files` normalizes `found.files` for comparison with a row: it removes `revision` and `dirty` from
/// `out/results.json` and replaces each `.qnt` file's text by its SHA-256.
fn files(found: &Outcome) -> Result<BTreeMap<String, String>, String> {
    let mut files = BTreeMap::new();
    for (name, body) in &found.files {
        let body = if name == "out/results.json" {
            let Ok(Value::Object(mut record)) = json::parse_unique(body) else {
                return Err("results.json is no JSON object".into());
            };
            let revision = record.remove("revision");
            let dirty = record.remove("dirty");
            if !matches!(
                (revision, dirty),
                (Some(Value::String(_)), Some(Value::Array(_)))
            ) {
                return Err("results.json holds no revision text and no dirty array".into());
            }
            json::line(&Value::Object(record))
        } else if name.ends_with(".qnt") {
            hexdigest(body.as_bytes())
        } else {
            body.clone()
        };
        files.insert(name.clone(), body);
    }
    Ok(files)
}

/// `compared` checks `found` against `row`: the exit code, both streams, whether `out` exists, and
/// every entry under `out`.
fn compared(row: &json::Object, found: &Outcome, started: bool) -> Result<(), String> {
    if started {
        return Err("python3 started".into());
    }
    let code = row.get("code").map(json::text);
    if code != Some(found.code.map_or("null".into(), |code| code.to_string())) {
        return Err(format!(
            "the exit {:?} is not the recorded {code:?}",
            found.code
        ));
    }
    if found.out != text(row, "out") {
        return Err(format!("the standard output differs: {:?}", found.out));
    }
    let err = text(row, "err");
    let reason = |err: &str| {
        let last = err.lines().last()?;
        last.split_once(": error: ")
            .map(|(_, reason)| reason.to_owned())
    };
    let same = if err.starts_with("usage: check.py ") {
        found.err.starts_with("usage: quint-check ") && reason(&found.err) == reason(err)
    } else {
        found.err == err
    };
    if !same {
        return Err(format!("the standard error differs: {:?}", found.err));
    }
    if row.get("made") != Some(&Value::Bool(found.made)) {
        return Err(format!("out is made: {}", found.made));
    }
    let Some(Value::Object(recorded)) = row.get("files") else {
        return Err("the row holds no files".into());
    };
    let written = files(found)?;
    for (name, _) in recorded.iter() {
        let name = name.to_str().unwrap_or_default();
        match written.get(name) {
            None => return Err(format!("{name} is not written")),
            Some(body) if body != text(recorded, name) => {
                return Err(format!("{name} differs: {body}"));
            }
            Some(_) => (),
        }
    }
    match written.keys().find(|name| recorded.get(name).is_none()) {
        Some(name) => Err(format!("{name} is not recorded")),
        None => Ok(()),
    }
}

/// `stopped` waits for `dir/started`, checks that the child's argument vector begins with [`BINARY`],
/// `tree()` and `quint-check`, and sends SIGTERM to the child.
fn stopped(child: &mut Child, dir: &Path) {
    let deadline = Instant::now() + WITHIN;
    while !dir.join("started").exists() {
        if let Some(status) = child.try_wait().expect("the run is waited on") {
            panic!("the run ended before the stand-in started: {status}");
        }
        assert!(
            Instant::now() < deadline,
            "the stand-in starts within {WITHIN:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let line = fs::read(format!("/proc/{}/cmdline", child.id())).expect("the line reads");
    let mut words = line.split(|byte| *byte == 0);
    assert_eq!(words.next(), Some(BINARY.as_bytes()));
    assert_eq!(words.next(), Some(tree().as_os_str().as_encoded_bytes()));
    assert_eq!(words.next(), Some(&b"quint-check"[..]));
    let pid = libc::pid_t::try_from(child.id()).expect("a process id");
    // SAFETY: `kill` takes two integers; `child` stands unreaped, so `pid` names it.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
}

#[test]
fn each_recorded_run_of_the_script_is_the_tool_s_run() {
    let rows = recorded();
    for row in &rows {
        let stop = if text(row, "label") == "stopped" {
            stopped
        } else {
            |_: &mut Child, _: &Path| ()
        };
        let (found, started) = run(row, &tree(), stop);
        let label = text(row, "label");
        assert_eq!(compared(row, &found, started), Ok(()), "{label}: {found:?}");
    }
}

/// The tool resolves a relative top below its working directory; `-top` reads as a file name.
#[test]
fn a_top_named_by_a_relative_path_runs_as_the_recorded_pass() {
    let rows = recorded();
    let (found, started) = run(&rows[0], Path::new("-top"), |_, _| ());
    assert_eq!(compared(&rows[0], &found, started), Ok(()), "{found:?}");
}

#[test]
fn an_altered_row_or_a_python3_start_fails_the_comparison() {
    let rows = recorded();
    let row = &rows[0];
    let (found, started) = run(row, &tree(), |_, _| ());
    assert_eq!(compared(row, &found, started), Ok(()));
    assert_eq!(compared(row, &found, true), Err("python3 started".into()));
    let altered = |key: &str, value: Value| {
        let mut row = row.clone();
        row.insert(key, value);
        compared(&row, &found, false).expect_err(key)
    };
    assert!(altered("code", Value::Integer(1u64.into())).starts_with("the exit "));
    assert!(altered("out", Value::String("".into())).starts_with("the standard output "));
    assert!(altered("err", Value::String("x\n".into())).starts_with("the standard error "));
    assert_eq!(altered("made", Value::Bool(false)), "out is made: true");
    let Some(Value::Object(files)) = row.get("files") else {
        panic!("the row holds files");
    };
    let results =
        text(files, "out/results.json").replace("\"complete\": true", "\"complete\": false");
    let mut changed = files.clone();
    changed.insert("out/results.json", Value::String(results.as_str().into()));
    assert!(altered("files", Value::Object(changed)).starts_with("out/results.json differs: "));
    let mut extra = files.clone();
    extra.insert("out/extra", Value::String("".into()));
    assert_eq!(
        altered("files", Value::Object(extra)),
        "out/extra is not written"
    );
    let mut fewer = files.clone();
    fewer.remove("out/typecheck/quint.log");
    assert_eq!(
        altered("files", Value::Object(fewer)),
        "out/typecheck/quint.log is not recorded"
    );
}

/// A start of `python3` through the run's search path reaches [`PYTHON3`], which makes the marker
/// that [`run`] reads.
#[test]
fn the_python3_of_the_search_path_makes_the_marker() {
    let dir = scratch(PASSES);
    executable(&dir.0.join("bin/python3"), PYTHON3);
    let mut searched = dir.0.join("bin").into_os_string();
    searched.push(":/usr/bin:/bin");
    let status = Command::new("/bin/sh")
        .args(["-c", "python3"])
        .env("PATH", searched)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("sh runs");
    assert_eq!(status.code(), Some(97));
    assert!(dir.0.join("python-started").is_file());
}

#[test]
fn a_recording_of_another_runner_or_with_a_missing_row_is_refused() {
    let document = include_str!("quint_check_recorded.json");
    let other = document.replace(RUNNER, "0000000000000000000000000000000000000000");
    assert_eq!(
        rows(&other),
        Err("the head names another runner blob or interpreter".into())
    );
    let older = document.replace("\"3.9.25\"", "\"3.12.0\"");
    assert_eq!(
        rows(&older),
        Err("the head names another runner blob or interpreter".into())
    );
    let missing = document.replace("\"label\": \"refused\"", "\"label\": \"passed\"");
    assert_eq!(
        rows(&missing),
        Err(r#"the rows are ["passed", "passed", "stopped"]"#.into())
    );
}
