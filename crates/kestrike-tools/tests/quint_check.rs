#![cfg(target_os = "linux")]
//! The `typecheck` fixtures define compatibility with `quint/check.py` under Python 3.9.25.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind, Read};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::quint_check::RUN_TABLE;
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
    let out = read_finished(child.stdout.as_mut().expect("stdout is piped"))
        .expect("stdout closes with the run")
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
    let err = read_finished(child.stderr.as_mut().expect("stderr is piped"))
        .expect("stderr closes with the run")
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

fn read_finished(stream: &mut (impl Read + AsFd)) -> io::Result<String> {
    const LIMIT: u64 = 8 * 1024 * 1024;
    let fd = stream.as_fd().as_raw_fd();
    // SAFETY: the borrow keeps fd open for both calls, and the flag word uses F_SETFL's type.
    let configured = unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        flags != -1 && libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) != -1
    };
    if !configured {
        return Err(io::Error::last_os_error());
    }
    let mut text = String::new();
    stream.take(LIMIT + 1).read_to_string(&mut text)?;
    if text.len() as u64 > LIMIT {
        return Err(io::Error::other("the stream exceeds the capture limit"));
    }
    Ok(text)
}

#[test]
fn a_finished_stream_reader_refuses_a_pipe_still_held_open() {
    let (mut read, mut write) = io::pipe().unwrap();
    std::thread::scope(|scope| {
        let (sent, received) = std::sync::mpsc::sync_channel(1);
        let reader = scope.spawn(move || {
            sent.send(read_finished(&mut read)).unwrap();
            read
        });
        let observed = received.recv_timeout(Duration::from_secs(3));
        io::Write::write_all(&mut write, b"closed\n").unwrap();
        drop(write);
        let mut read = reader.join().unwrap();
        assert_eq!(
            observed
                .expect("the read ends while the pipe is open")
                .unwrap_err()
                .kind(),
            ErrorKind::WouldBlock
        );
        assert_eq!(read_finished(&mut read).unwrap(), "closed\n");
    });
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

fn run_typecheck(quint: &str, workers: &str, stop: impl FnOnce(&mut Child, &Path)) -> Outcome {
    let dir = scratch(quint);
    executable(
        &dir.0.join("bin/git"),
        "#!/bin/sh\ncase \"$3\" in\nrev-parse) printf '%s\\n' 1111111111111111111111111111111111111111;;\nstatus) printf '%s\\n' ' M quint/model.qnt';;\n*) exit 9;;\nesac\n",
    );
    let mut command = tool(&tree());
    command
        .env("LC_ALL", "C.UTF-8")
        .env_remove("GITHUB_RUN_ID")
        .env_remove("GITHUB_RUN_ATTEMPT")
        .env_remove("QUINT_HOST_RUN");
    let mut child = start(command, &dir.0, workers);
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
    let tool = run_typecheck(PASSES, "1", |_, _| ());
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
    let run = run_typecheck(PASSES, "0", |_, _| ());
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

/// The child's `PATH` contains only the Java stand-in, so starting `python3` fails.
#[test]
fn a_start_with_no_python3_ends_2_with_one_line_and_no_output() {
    let dir = scratch(PASSES);
    let child = started(tool(&tree()), &dir.0, "1", dir.0.join("bin").as_os_str());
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
    let recorder = if RUN_TABLE.is_empty() {
        "#!/bin/sh\nprintf '%s\\n' \"$$\" \"$PWD\" \"$@\" > ran\nexit 7\n"
    } else {
        "#!/bin/sh\nprintf '%s\\n' \"$PWD\" \"$1\" \"$2\" \"$3\" \"$5\" \"$#\" > ran\nexit 7\n"
    };
    executable(&dir.0.join("bin/python3"), recorder);
    std::os::unix::fs::symlink(tree(), dir.0.join("-top")).expect("the link is made");
    let child = start(tool(Path::new("-top")), &dir.0, "1");
    let pid = child.id();
    let tool = ended(child, &dir.0);
    let place = dir.0.display();
    let words = if RUN_TABLE.is_empty() {
        assert_eq!(tool.code, Some(7), "{tool:?}");
        format!(
            "{pid}\n{place}\n./-top/quint/check.py\n--quint\n{place}/quint\n--workers\n1\n--case\ntypecheck\n--output\n{place}/out\n"
        )
    } else {
        assert_eq!(tool.code, Some(2), "{tool:?}");
        assert_eq!(
            tool.err,
            "quint-check: error: the script's cases end with exit 7\n"
        );
        format!("{place}\n-I\n-B\n-c\n-top/quint/check.py\n5\n")
    };
    assert!(!tool.made && tool.out.is_empty());
    let ran = fs::read_to_string(dir.0.join("ran")).expect("the stand-in ran");
    assert_eq!(ran, words);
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

/// The `started` marker establishes that the stand-in has started, but the script may still be
/// entering its wait. For the script, the test checks `/proc/<pid>/wchan` before sending SIGTERM:
/// `do_wait` indicates that the script is waiting; `0` or a read error leaves its wait state unknown.
#[test]
fn a_run_stopped_by_sigterm_ends_143_with_the_record_of_the_running_case() {
    let tool = run_typecheck(HANGS, "1", |child, dir| {
        let deadline = Instant::now() + WITHIN;
        while !dir.join("started").exists() {
            pause(child, deadline, "the stand-in's start");
        }
        let line = fs::read(format!("/proc/{}/cmdline", child.id())).expect("the line reads");
        let script = tree().join("quint/check.py");
        let mut words = line.split(|byte| *byte == 0);
        let executable = words.next();
        let top_or_script = words.next();
        let runs_script = top_or_script == Some(script.as_os_str().as_encoded_bytes());
        assert!(
            if !RUN_TABLE.is_empty() && executable == Some(BINARY.as_bytes()) {
                top_or_script == Some(tree().as_os_str().as_encoded_bytes())
                    && words.next() == Some(b"quint-check")
            } else {
                runs_script
            },
            "{}",
            String::from_utf8_lossy(&line)
        );
        let waiting = format!("/proc/{}/wchan", child.id());
        while runs_script
            && fs::read_to_string(&waiting).is_ok_and(|place| place != "do_wait" && place != "0")
        {
            pause(child, deadline, "the script's wait for the case");
        }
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
