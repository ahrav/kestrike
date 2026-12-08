#![cfg(target_os = "linux")]
//! The tools binary's `quint-check` and `python3 quint/check.py` each run the case `typecheck` under
//! `sh` stand-ins for Quint and Java, in a scratch directory of their own; each case that runs both holds
//! the two runs' exits, standard streams and output trees equal, with the scratch path written `{dir}`, the
//! seconds of a `PASS` line and of each result left out, and `date` of `results.json` left out.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{ErrorKind, Read};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Value};
use kestrike_tools::temp_dir::make_temp_dir;

use crate::restart::{executable, waitable};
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
        executable(&dir.0.join(name), text);
    }
    dir
}

fn tool(top: &Path) -> Command {
    let mut command = Command::new(BINARY);
    command.arg(top).arg("quint-check");
    command
}

/// `start` runs `command` in `dir` with `dir/bin` prepended to the inherited `PATH`.
fn start(command: Command, dir: &Path, workers: &str) -> Child {
    let mut searched = dir.join("bin").into_os_string();
    searched.push(":");
    searched.push(std::env::var_os("PATH").unwrap_or_default());
    started(command, dir, workers, &searched, &["typecheck"])
}

fn started(mut command: Command, dir: &Path, workers: &str, path: &OsStr, cases: &[&str]) -> Child {
    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
    command
        .arg("--quint")
        .arg(dir.join("quint"))
        .args(["--workers", workers, "--output"])
        .arg(dir.join("out"))
        .args(cases.iter().flat_map(|name| ["--case", *name]))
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
struct Outcome {
    code: Option<i32>,
    out: String,
    err: String,
    made: bool,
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
        .lines()
        .map(|line| match line.split_once(" (") {
            Some((head, _)) if line.starts_with("PASS ") => format!("{head}\n"),
            _ => format!("{line}\n"),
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
fn both(quint: &str, workers: &str, stop: impl Fn(&mut Child, &Path)) -> (Outcome, Outcome) {
    let mut script = Command::new("python3");
    script.arg(tree().join("quint/check.py"));
    let [tool, script] = [tool(&tree()), script].map(|command| {
        let dir = scratch(quint);
        let mut child = start(command, &dir.0, workers);
        stop(&mut child, &dir.0);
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
    for run in [tool, script] {
        assert_eq!(run.code, Some(2));
        assert!(run.err.starts_with("usage: "), "{run:?}");
        assert!(
            run.err.ends_with("error: --workers must be positive\n"),
            "{run:?}"
        );
        assert!(
            run.out.is_empty() && run.files.is_empty() && !run.made,
            "{run:?}"
        );
    }
}

/// The child's `PATH` contains only the Java stand-in, so starting `python3` fails.
#[test]
fn a_start_with_no_python3_ends_2_with_one_line_and_no_output() {
    let dir = scratch(PASSES);
    let child = started(
        tool(&tree()),
        &dir.0,
        "1",
        dir.0.join("bin").as_os_str(),
        &["overlap-typecheck"],
    );
    let tool = ended(child, &dir.0);
    assert_eq!(tool.code, Some(2), "{tool:?}");
    assert_eq!(tool.out, "");
    assert_eq!(tool.err.lines().count(), 1, "{tool:?}");
    assert!(
        tool.err
            .starts_with("quint-check: error: python3 cannot be started: "),
        "{tool:?}"
    );
    assert!(!tool.made, "{tool:?}");
}

#[test]
fn the_runner_takes_the_tool_s_process_directory_and_words() {
    let dir = scratch(PASSES);
    let recorder =
        "#!/bin/sh\nprintf '%s\\n' \"$PWD\" \"$1\" \"$2\" \"$3\" \"$5\" \"$#\" > ran\nexit 7\n";
    executable(&dir.0.join("bin/python3"), recorder);
    std::os::unix::fs::symlink(tree(), dir.0.join("-top")).expect("the link is made");
    let child = started(
        tool(Path::new("-top")),
        &dir.0,
        "1",
        dir.0.join("bin").as_os_str(),
        &["overlap-typecheck"],
    );
    let tool = ended(child, &dir.0);
    assert_eq!(tool.code, Some(2), "{tool:?}");
    assert!(!tool.made && tool.out.is_empty());
    assert_eq!(
        tool.err,
        "quint-check: error: the script's cases end with exit 7\n"
    );
    let words = format!("{}\n-I\n-B\n-c\n-top/quint/check.py\n5\n", dir.0.display());
    let ran = fs::read_to_string(dir.0.join("ran")).expect("the stand-in ran");
    assert_eq!(ran, words);
}

#[test]
fn a_run_stopped_by_sigterm_ends_143_with_the_record_of_the_running_case() {
    let (tool, script) = both(HANGS, "1", |child, dir| {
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
        let script = tree().join("quint/check.py");
        let mut words = line.split(|byte| *byte == 0);
        let executable = words.next();
        let top_or_script = words.next();
        assert!(
            if executable == Some(BINARY.as_bytes()) {
                top_or_script == Some(tree().as_os_str().as_encoded_bytes())
                    && words.next() == Some(b"quint-check")
            } else {
                top_or_script == Some(script.as_os_str().as_encoded_bytes())
            },
            "{}",
            String::from_utf8_lossy(&line)
        );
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

#[test]
fn a_registered_case_starts_with_no_python() {
    let dir = scratch("#!/bin/sh\n[ \"$1\" != --version ] || echo 0.33.0\nexit 0\n");
    std::os::unix::fs::symlink("/usr/bin/git", dir.0.join("bin/git")).unwrap();
    let child = started(
        tool(&tree()),
        &dir.0,
        "1",
        dir.0.join("bin").as_os_str(),
        &["read-typecheck"],
    );
    let run = ended(child, &dir.0);
    assert_eq!(run.code, Some(0), "{run:?}");
    assert!(run.err.is_empty(), "{run:?}");
    assert!(
        run.out
            .contains("RUN  read-typecheck\nPASS read-typecheck\n"),
        "{run:?}"
    );
    assert!(run.files.contains_key("out/read-typecheck/quint.log"));
    assert!(run.files["out/results.json"].contains(r#""complete": true"#));
}

#[test]
fn a_mixed_selection_runs_the_native_and_bridge_cases_in_roster_order() {
    let dir = scratch(PASSES);
    executable(
        &dir.0.join("bin/python3"),
        r#"#!/bin/sh
if [ "$#" -gt 5 ]; then printf '%s\n' "$9" >> bridged; fi
PATH="$ORIGINAL_PATH" exec python3 "$@"
"#,
    );
    let original = std::env::var_os("PATH").unwrap_or_default();
    let mut path = dir.0.join("bin").into_os_string();
    path.push(":");
    path.push(&original);
    let mut command = tool(&tree());
    command.env("ORIGINAL_PATH", original);
    let child = started(
        command,
        &dir.0,
        "1",
        &path,
        &["overlap-typecheck", "read-typecheck"],
    );
    let run = ended(child, &dir.0);
    assert_eq!(run.code, Some(0), "{run:?}");
    assert!(run.err.is_empty(), "{run:?}");
    assert!(run.out.contains("RUN  read-typecheck\nPASS read-typecheck\nRUN  overlap-typecheck\nPASS overlap-typecheck\n"), "{run:?}");
    assert_eq!(
        fs::read_to_string(dir.0.join("bridged")).unwrap(),
        "overlap-typecheck\n"
    );
    for name in ["read-typecheck", "overlap-typecheck"] {
        assert!(
            run.files.contains_key(&format!("out/{name}/quint.log")),
            "{run:?}"
        );
        assert!(run.files["out/results.json"].contains(&format!(r#""case": "{name}""#)));
    }
    assert!(
        run.files
            .keys()
            .all(|path| !path.contains(".quint-bridge-"))
    );
}
