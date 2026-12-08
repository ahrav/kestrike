#![cfg(target_os = "linux")]
//! The tools binary's `quint-check` and `python3 quint/check.py` each run the case `typecheck` under
//! `sh` stand-ins for Quint and Java, in a scratch directory of their own; each case holds the two
//! runs' exits, standard streams and output trees equal, with the scratch path written `{dir}`, the
//! seconds of a `PASS` line and of each result left out, and `date` of `results.json` left out.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Value};
use kestrike_tools::temp_dir::make_temp_dir;

use crate::restart::waitable;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `WITHIN` bounds one run and the wait for the stand-in's marker.
const WITHIN: Duration = Duration::from_secs(120);
/// The Quint stand-in that ends the case at once; `typecheck` passes on its empty log.
const PASSES: &str = "#!/bin/sh\n[ \"$1\" != --version ] || exec echo 0.33.0\nexit 0\n";
/// The Quint stand-in that makes `started` beside itself and then sleeps, so the case can stop the
/// run while the script runs `typecheck`.
const HANGS: &str = "#!/bin/sh\n[ \"$1\" != --version ] || exec echo 0.33.0\n: > \"${0%/*}/started\"\nexec sleep 30\n";

fn tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

/// `Scratch` owns a directory made under the scratch root and removes its tree on drop.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `scratch` makes a directory that holds `quint` with the text `quint`, and `bin/java`, which prints
/// `stub`, each at mode 0755.
fn scratch(quint: &str) -> Scratch {
    let root = scratch_root()
        .canonicalize()
        .expect("the scratch root resolves");
    let dir = Scratch(make_temp_dir("quint-check-", &root).expect("the scratch directory is made"));
    fs::create_dir(dir.0.join("bin")).expect("bin is made");
    for (name, text) in [("quint", quint), ("bin/java", "#!/bin/sh\necho stub\n")] {
        let path = dir.0.join(name);
        fs::write(&path, text).expect("the stand-in is written");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("the mode is set");
    }
    dir
}

/// `start` starts the tool where `tool` holds and the script otherwise, in `dir` with `dir/bin` ahead of
/// `PATH`, as the leader of a new process group, with `--workers` set to `workers` and `--case` set to
/// `typecheck`.
fn start(dir: &Path, tool: bool, workers: &str) -> Child {
    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
    let mut command = if tool {
        let mut command = Command::new(BINARY);
        command.arg(tree()).arg("quint-check");
        command
    } else {
        let mut command = Command::new("python3");
        command.arg(tree().join("quint/check.py"));
        command
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut searched = dir.join("bin").into_os_string();
    searched.push(":");
    searched.push(path);
    command
        .arg("--quint")
        .arg(dir.join("quint"))
        .args(["--workers", workers, "--case", "typecheck", "--output"])
        .arg(dir.join("out"))
        .current_dir(dir)
        .env("PATH", searched)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command.spawn().expect("the run starts")
}

/// What one run leaves: its exit code, its standard output and error, and each file under `out` by
/// its path relative to the scratch directory, including the `out/` prefix.
#[derive(Debug, PartialEq)]
struct Outcome {
    code: Option<i32>,
    out: String,
    err: String,
    files: BTreeMap<String, String>,
}

/// `ended` waits for `child` up to [`WITHIN`], killing its process group and failing the case past it,
/// and returns what the run left in `dir`.
fn ended(mut child: Child, dir: &Path) -> Outcome {
    let deadline = Instant::now() + WITHIN;
    let status = loop {
        if let Some(status) = child.try_wait().expect("the run is waited on") {
            break status;
        }
        if Instant::now() >= deadline {
            let pid = libc::pid_t::try_from(child.id()).expect("a process id");
            // SAFETY: `kill` takes two integers; `child` stands unreaped with this thread its one
            // waiter, so `-pid` names the group it leads.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
            let _ = child.wait();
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
        .lines()
        .map(|line| match line.split_once(" (") {
            Some((head, _)) if line.starts_with("PASS ") => format!("{head}\n"),
            _ => format!("{line}\n"),
        })
        .collect();
    let err = read(child.stderr.as_mut().map(|s| s as &mut dyn Read));
    let mut files = BTreeMap::new();
    let mut directories = vec![dir.join("out")];
    while let Some(directory) = directories.pop() {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries {
            let path = entry.expect("the entry reads").path();
            if path.is_dir() {
                directories.push(path);
                continue;
            }
            let text = fs::read_to_string(&path).expect("the file reads");
            let name = path.strip_prefix(dir).expect("below the scratch directory");
            let name = name.to_str().expect("the name is text").to_owned();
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
        files,
    }
}

/// `timeless` is the record `text` with `date` and each result's `seconds` removed, as one line.
fn timeless(text: &str) -> String {
    let Value::Object(mut record) = json::parse(text).expect("the record parses") else {
        panic!("the record is an object");
    };
    assert!(record.remove("date").is_some(), "the record holds date");
    if let Some(Value::Array(results)) = record.get_mut("results") {
        for result in results {
            let Value::Object(result) = result else {
                panic!("a result is an object");
            };
            assert!(result.remove("seconds").is_some(), "a result holds seconds");
        }
    }
    json::line(&Value::Object(record))
}

/// `both` runs the tool and the script on stand-ins of the text `quint` with `workers`, calling `stop`
/// on each child and its scratch directory before the wait, and returns the two outcomes.
fn both(quint: &str, workers: &str, stop: impl Fn(&Child, &Path)) -> (Outcome, Outcome) {
    let [tool, script] = [true, false].map(|tool| {
        let dir = scratch(quint);
        let child = start(&dir.0, tool, workers);
        stop(&child, &dir.0);
        ended(child, &dir.0)
    });
    (tool, script)
}

#[test]
fn a_passed_run_ends_0_with_the_script_s_streams_and_output() {
    let (tool, script) = both(PASSES, "1", |_, _| ());
    assert_eq!(tool, script);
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
    let (tool, script) = both(PASSES, "0", |_, _| ());
    assert_eq!(tool, script);
    assert_eq!(tool.code, Some(2));
    assert!(
        tool.err.ends_with("error: --workers must be positive\n"),
        "{tool:?}"
    );
    assert!(tool.files.is_empty(), "{tool:?}");
}

/// For each run, the test sends SIGTERM to its child once the stand-in's `started` marker shows that
/// the stand-in runs; the child stands unreaped until [`ended`] waits for it.
#[test]
fn a_run_stopped_by_sigterm_ends_143_with_the_record_of_the_running_case() {
    let (tool, script) = both(HANGS, "1", |child, dir| {
        let deadline = Instant::now() + WITHIN;
        while !dir.join("started").exists() {
            assert!(
                Instant::now() < deadline,
                "the stand-in starts within {WITHIN:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let pid = libc::pid_t::try_from(child.id()).expect("a process id");
        // SAFETY: `kill` takes two integers; `child` stands unreaped, so `pid` names it.
        assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
    });
    assert_eq!(tool, script);
    assert_eq!(tool.code, Some(143));
    let record = &tool.files["out/results.json"];
    let named = r#""failure": {"case": "typecheck", "reason": "typecheck: the runner stopped on a signal (exit 143)"}"#;
    assert!(record.contains(named), "{record}");
}
