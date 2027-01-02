#![cfg(target_os = "linux")]
//! The `typecheck` fixtures define compatibility with `quint/check.py` under Python 3.9.25.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::python::hexdigest;

use crate::paths::tests::Scratch;
use crate::restart::{bounded_started, executable, waitable};
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `WITHIN` bounds one run and the wait for the stand-in's marker.
pub(super) const WITHIN: Duration = Duration::from_secs(120);
/// The Quint stand-in that ends the case at once; `typecheck` passes on its empty log.
const PASSES: &str = "#!/bin/sh\n[ \"$1\" != --version ] || exec echo 0.33.0\nexit 0\n";
/// The Quint stand-in that makes `started` beside itself and then sleeps, so the case can stop the
/// run while the script runs `typecheck`.
const HANGS: &str = "#!/bin/sh\n[ \"$1\" != --version ] || exec echo 0.33.0\n: > \"${0%/*}/started\"\nexec sleep 30\n";

pub(super) fn tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

const HEAD_READ: &str = concat!(
    "if [ \"$#\" -eq 6 ] && [ \"$1 $3 $4 $5 $6\" = \"-C show-ref --verify --hash HEAD\" ]; then ",
    "set -- -C \"$2/quint\" rev-parse HEAD; ",
    "elif [ \"$#\" -eq 5 ] && [ \"$1 $3 $4 $5\" = \"-C status --porcelain --untracked-files=no\" ]; ",
    "then set -- -C \"$2/quint\" \"$3\" \"$4\" \"$5\"; fi",
);

/// Each recorded Git stand-in expects `git -C <source> rev-parse HEAD` and
/// `git -C <source> status --porcelain --untracked-files=no`. `head_read` sets `<source>` to
/// `$2/quint` for both calls and maps `show-ref --verify --hash HEAD` to `rev-parse HEAD`.
pub(super) fn head_read(standin: &str) -> String {
    let body = standin
        .strip_prefix("#!/bin/sh\n")
        .expect("a stand-in is a script of /bin/sh");
    format!("#!/bin/sh\n{HEAD_READ}\n{body}")
}

/// `scratch` makes a directory that holds `quint` with the text `quint` and `bin/java`, which prints
/// `stub`, each at mode 0755, and an empty `tla2tools.jar`.
pub(super) fn scratch(quint: &str) -> Scratch {
    let dir = Scratch::within(scratch_root(), "quint-check");
    fs::create_dir(dir.0.join("bin")).expect("bin is made");
    for (name, text) in [("quint", quint), ("bin/java", "#!/bin/sh\necho stub\n")] {
        executable(&dir.0.join(name), text);
    }
    fs::write(dir.0.join("tla2tools.jar"), "").expect("the jar is made");
    dir
}

pub(super) fn tool(top: &Path) -> Command {
    let mut command = Command::new(BINARY);
    command.arg(top).arg("quint-check");
    command
}

/// `start` runs `command` on `case` in `dir` with `dir/bin` prepended to the inherited `PATH`.
pub(super) fn start(command: Command, dir: &Path, workers: &str, case: &str) -> Child {
    let mut searched = dir.join("bin").into_os_string();
    searched.push(":");
    searched.push(std::env::var_os("PATH").unwrap_or_default());
    started(command, dir, workers, case, &searched)
}

/// `started` runs `command` in `dir` with `PATH` set to `path`, as the leader of a new process group,
/// with `--workers` set to `workers` and `--case` set to `case`.
fn started(mut command: Command, dir: &Path, workers: &str, case: &str, path: &OsStr) -> Child {
    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
    command
        .arg("--quint")
        .arg(dir.join("quint"))
        .args(["--workers", workers, "--case", case, "--output"])
        .arg(dir.join("out"))
        .current_dir(dir)
        .env("PATH", path)
        .env("QUINT_HOME", dir)
        .env("TLA_TOOLS_JAR", dir.join("tla2tools.jar"))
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
pub(super) fn ended(child: Child, dir: &Path) -> Outcome {
    observed(bounded_started(child, WITHIN), dir)
}

pub(super) fn observed(
    Output {
        status,
        stdout,
        stderr,
    }: Output,
    dir: &Path,
) -> Outcome {
    assert_eq!(status.signal(), None, "a signal ended the run: {status}");
    let place = dir.to_str().expect("the scratch path is text");
    let out = String::from_utf8(stdout)
        .expect("stdout is UTF-8")
        .replace(place, "{dir}");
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
    let err = String::from_utf8(stderr)
        .expect("stderr is UTF-8")
        .replace(place, "{dir}");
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

#[test]
fn a_finished_stream_reader_refuses_a_pipe_still_held_open() {
    waitable().unwrap();
    let child = Command::new("/bin/sh")
        .args(["-c", "sleep 5 & exit 0"])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let error = std::panic::catch_unwind(|| bounded_started(child, Duration::from_secs(1)))
        .expect_err("the surviving writer prevents EOF");
    assert!(
        error
            .downcast_ref::<String>()
            .is_some_and(|reason| reason.contains("ran past"))
    );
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
        let valid = match result.remove("seconds") {
            Some(Value::Integer(value)) => value >= 0u64.into(),
            Some(Value::Float(value)) => value.is_finite() && value >= 0.0,
            _ => false,
        };
        assert!(valid, "a result holds finite, nonnegative seconds");
    }
    json::line(&Value::Object(record))
}

#[test]
fn normalization_refuses_invalid_reported_durations() {
    let row = |seconds| format!(r#"{{"date":"today","results":[{{"seconds":{seconds}}}]}}"#);
    for value in ["0", "0.25"] {
        assert_eq!(timeless(&row(value)), r#"{"results": [{}]}"#);
    }
    for value in ["-1", "-0.25", "NaN", "Infinity", "-Infinity", r#""0.25""#] {
        assert!(
            std::panic::catch_unwind(|| timeless(&row(value))).is_err(),
            "{value}"
        );
    }
}

/// `run_typecheck` runs the tool with `top` on the stand-in `quint`; `alone` gives the child a `PATH`
/// of the scratch directory's `bin` alone, and a relative `top` names a link to the checkout in the
/// scratch directory.
fn run_typecheck(
    quint: &str,
    workers: &str,
    top: &Path,
    alone: bool,
    stop: impl FnOnce(&mut Child, &Path),
) -> Outcome {
    let dir = scratch(quint);
    executable(
        &dir.0.join("bin/git"),
        "#!/bin/sh\ncase \"$3\" in\nshow-ref) printf '%s\\n' 1111111111111111111111111111111111111111;;\nstatus) printf '%s\\n' ' M quint/model.qnt';;\n*) exit 9;;\nesac\n",
    );
    if top.is_relative() {
        std::os::unix::fs::symlink(tree(), dir.0.join(top)).expect("the link is made");
    }
    let mut command = tool(top);
    command
        .env("LC_ALL", "C.UTF-8")
        .env_remove("GITHUB_RUN_ID")
        .env_remove("GITHUB_RUN_ATTEMPT")
        .env_remove("QUINT_HOST_RUN");
    let mut child = if alone {
        std::os::unix::fs::symlink("/usr/bin/echo", dir.0.join("bin/echo"))
            .expect("the link is made");
        started(
            command,
            &dir.0,
            workers,
            "typecheck",
            dir.0.join("bin").as_os_str(),
        )
    } else {
        start(command, &dir.0, workers, "typecheck")
    };
    stop(&mut child, &dir.0);
    ended(child, &dir.0)
}

fn frozen(label: &str) -> Value {
    let Value::Object(document) = json::parse_unique(include_str!("quint_check_recorded.json"))
        .expect("the recording parses")
    else {
        panic!("the recording is an object");
    };
    let mut head = Object::new();
    head.insert(
        "commit",
        Value::String("7592e8ab22ec6810fe3fce64e2ad1d23224842c1".into()),
    );
    head.insert(
        "blob",
        Value::String("8747df080ea10438b2836b802fe1524cc37038d0".into()),
    );
    head.insert("python", Value::String("3.9.25".into()));
    assert_eq!(document.get("recorded"), Some(&Value::Object(head)));
    document
        .get(label)
        .expect("the recorded case exists")
        .clone()
}

fn recorded_outcome(run: &Outcome, stderr: &str) -> Value {
    let mut files = Object::new();
    for (name, text) in &run.files {
        let value = if name == "out/results.json" {
            json::parse_unique(text).expect("the normalized record parses")
        } else if name.ends_with('/') {
            Value::String(text.as_str().into())
        } else {
            Value::String(hexdigest(text.as_bytes()).into())
        };
        files.insert(name.as_str(), value);
    }
    let mut outcome = Object::new();
    let code = run.code.expect("the tool returned an exit code");
    let code = u64::try_from(code).expect("the tool exit code is nonnegative");
    outcome.insert("code", Value::Integer(Integer::from(code)));
    outcome.insert("stdout", Value::String(run.out.as_str().into()));
    outcome.insert("stderr", Value::String(stderr.into()));
    outcome.insert("made", Value::Bool(run.made));
    outcome.insert("files", Value::Object(files));
    Value::Object(outcome)
}

#[test]
fn a_passed_run_ends_0_with_the_script_s_streams_and_output() {
    let tool = run_typecheck(PASSES, "1", &tree(), false, |_, _| ());
    assert_eq!(
        json::line(&recorded_outcome(&tool, &tool.err)),
        json::line(&frozen("pass"))
    );
    assert_eq!(tool.code, Some(0));
    assert!(
        tool.out
            .ends_with("PASS typecheck\nAll 1 expected outcomes verified.\n"),
        "{tool:?}"
    );
    assert!(
        tool.files["out/results.json"].contains(r#""complete": true"#),
        "{tool:?}"
    );
}

#[test]
fn a_refused_argument_ends_2_with_the_script_s_usage_and_no_output() {
    let run = run_typecheck(PASSES, "0", &tree(), false, |_, _| ());
    let reference = frozen("refusal");
    let Value::Object(expected) = &reference else {
        panic!("the refusal row is an object");
    };
    let Some(Value::String(stderr)) = expected.get("stderr") else {
        panic!("the refusal row holds stderr");
    };
    let stderr = stderr.to_str().expect("recorded stderr is UTF-8");
    for err in [run.err.as_str(), stderr] {
        assert!(err.starts_with("usage: "), "{err}");
        assert!(
            err.ends_with("error: --workers must be positive\n"),
            "{err}"
        );
    }
    assert_eq!(recorded_outcome(&run, stderr), reference);
    assert_eq!(run.code, Some(2));
    assert!(
        run.out.is_empty() && run.files.is_empty() && !run.made,
        "{run:?}"
    );
}

#[test]
fn a_run_with_no_python3_on_its_path_ends_0_with_the_script_s_output() {
    let tool = run_typecheck(PASSES, "1", &tree(), true, |_, _| ());
    assert_eq!(
        json::line(&recorded_outcome(&tool, &tool.err)),
        json::line(&frozen("pass"))
    );
}

#[test]
fn a_top_named_by_a_relative_path_ends_0_with_the_script_s_output() {
    let tool = run_typecheck(PASSES, "1", Path::new("-top"), false, |_, _| ());
    assert_eq!(
        json::line(&recorded_outcome(&tool, &tool.err)),
        json::line(&frozen("pass"))
    );
}

fn pause(child: &mut Child, deadline: Instant, awaited: &str) {
    if let Some(status) = child.try_wait().expect("the run is waited on") {
        panic!("the run ended before {awaited}: {status}");
    }
    assert!(
        Instant::now() < deadline,
        "{awaited} comes within {WITHIN:?}"
    );
    std::thread::sleep(Duration::from_millis(10));
}

#[test]
fn a_run_stopped_by_sigterm_ends_143_with_the_record_of_the_running_case() {
    let tool = run_typecheck(HANGS, "1", &tree(), false, |child, dir| {
        let deadline = Instant::now() + WITHIN;
        while !dir.join("started").exists() {
            pause(child, deadline, "the stand-in's start");
        }
        let line = fs::read(format!("/proc/{}/cmdline", child.id())).expect("the line reads");
        let mut words = line.split(|byte| *byte == 0);
        assert_eq!(words.next(), Some(BINARY.as_bytes()));
        assert_eq!(words.next(), Some(tree().as_os_str().as_encoded_bytes()));
        assert_eq!(words.next(), Some(&b"quint-check"[..]));
        let pid = libc::pid_t::try_from(child.id()).expect("a process id");
        // SAFETY: `kill` takes two integers; `child` stands unreaped, so `pid` names it.
        assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
    });
    assert_eq!(
        json::line(&recorded_outcome(&tool, &tool.err)),
        json::line(&frozen("sigterm"))
    );
    assert_eq!(tool.code, Some(143));
    let record = &tool.files["out/results.json"];
    let named = r#""failure": {"case": "typecheck", "reason": "typecheck: the runner stopped on a signal (exit 143)"}"#;
    assert!(record.contains(named), "{record}");
}

/// Makes a checkout in `dir` that holds the tree's models and declares the jar that [`scratch`] makes.
pub(super) fn checkout(dir: &Path) -> PathBuf {
    let top = dir.join("checkout");
    pinned(&top);
    std::os::unix::fs::symlink(tree().join("quint"), top.join("quint")).expect("the link is made");
    fs::create_dir(top.join("verification/tlc")).expect("the TLC registry's directory is made");
    declares_jar(&top, b"");
    top
}

/// The TLC registry of the checkout `top` declares a jar of `bytes`.
pub(super) fn declares_jar(top: &Path, bytes: &[u8]) {
    let declared = format!(
        "{{\"jar\": {{\"sha256\": \"{}\", \"banner\": \"TLC2 Version\"}}}}\n",
        hexdigest(bytes)
    );
    let registry = top.join("verification/tlc/expected.json");
    fs::write(registry, declared).expect("the TLC registry is made");
}

const PINS: &str = "{\"quint\": {\"version\": \"0.33.0\"}, \"java\": {\"version\": \"21.0.12.1\"}, \"apalache\": {\"version\": \"0.62.1\"}}\n";

pub(super) fn pinned(top: &Path) {
    let directory = top.join("verification/quint");
    fs::create_dir_all(&directory).expect("the registry's directory is made");
    let mut registry =
        fs::File::create_new(directory.join("expected.json")).expect("the registry is made");
    std::io::Write::write_all(&mut registry, PINS.as_bytes()).expect("the registry is written");
}
