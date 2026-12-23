#![cfg(target_os = "linux")]
//! The built validator, started as `kestrike-tools <top> chaos-validate-contract`, writes through
//! its standard streams as the frozen script does. Each row of `recorded.json` holds the standard
//! output, the standard error and the exit status of `chaos/tools/validate_contract.py` at the
//! commit the file names, under Python 3.9.25, started as `python3 -I -B` from a copy named
//! `chaos-validate-contract` in a directory that holds `ledger.json` and `project.yaml` of this
//! directory, `empty.json` (`{}`) and, for a row with `wide`, `wide.json`. The modes: `plain`, two
//! pipes; `closed-out`, `closed-err` and `closed-both` start with stdout, stderr or both closed,
//! respectively; `full`, `/dev/full` on standard output; `pipe`, a pipe with no reader there;
//! `limit`, a file there under a file size limit of 8,192 bytes, whose bytes the row holds as its
//! output.
//!
//! The interpreter's buffer on standard output has the block size of the descriptor's status, so
//! the rows of `full`, `pipe` and `limit` hold for a block size of `block` bytes, which the replay
//! checks on its own sink.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _};
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::tools::chaos_validate_contract::NAME;

use crate::model_links::runs::{UNREAD_WITHIN, unread};
use crate::paths::tests::Scratch;
use crate::pre_push_checks::push::executable;
use crate::scratch_support::scratch_root;

mod documents;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const RECORDED: &str = include_str!("recorded.json");
const LEDGER: &str = include_str!("ledger.json");
const PROJECT: &str = include_str!("project.yaml");

/// `MODES` lists the mode names used in `recorded.json`.
const MODES: [&str; 7] = [
    "plain",
    "closed-out",
    "closed-err",
    "closed-both",
    "full",
    "pipe",
    "limit",
];
const ROWS_OF_A_MODE: usize = 13;

/// The variables the recorder started the script with.
const ENVIRONMENT: [(&str, &str); 2] = [("LC_ALL", "C.UTF-8"), ("PATH", "/usr/bin:/bin")];

/// The file size limit of the mode `limit`.
const FILE_LIMIT: libc::rlim_t = 8192;

/// The replay treats a tool still running after 60 seconds as hung.
const LIMIT: Duration = Duration::from_secs(60);

fn member<'a>(row: &'a Object, name: &str) -> &'a Value {
    row.get(name)
        .unwrap_or_else(|| panic!("a row holds {name}"))
}

fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("{other:?} is no text"),
    }
}

fn count(value: &Value) -> usize {
    match value {
        Value::Integer(count) => count.to_string().parse().expect("a count"),
        other => panic!("{other:?} is no count"),
    }
}

/// Every recorded file in this directory names `COMMIT` as the frozen script's commit. `PYTHON`
/// identifies the required Python release.
const COMMIT: &str = "7592e8ab22ec6810fe3fce64e2ad1d23224842c1";
const PYTHON: &str = "3.9.25";

/// `checked` reads a recorded file whose members and whose rows' ids are each named once, and
/// panics unless it names [`COMMIT`] and [`PYTHON`].
fn checked(name: &str, recorded: &str) -> Object {
    let recorded = match json::parse_unique(recorded) {
        Ok(Value::Object(recorded)) => recorded,
        other => panic!("{name} is no object with each member named once: {other:?}"),
    };
    assert_eq!(text(member(&recorded, "commit")), COMMIT, "{name}");
    assert_eq!(text(member(&recorded, "python")), PYTHON, "{name}");
    let Value::Array(rows) = member(&recorded, "rows") else {
        panic!("{name}: rows is no array");
    };
    let mut ids = std::collections::HashSet::new();
    for row in rows {
        let Value::Object(row) = row else {
            panic!("{name}: {row:?} is no row");
        };
        let id = text(member(row, "id"));
        assert!(ids.insert(id), "{name}: the id {id} names two rows");
    }
    recorded
}

fn recorded() -> Object {
    checked("recorded.json", RECORDED)
}

/// `rows` gives the rows of `mode` and panics unless the file holds [`ROWS_OF_A_MODE`] of them.
fn rows(recorded: &Object, mode: &str) -> Vec<Object> {
    let Value::Array(all) = member(recorded, "rows") else {
        panic!("rows is no array");
    };
    let of_mode: Vec<Object> = all
        .iter()
        .filter_map(|row| match row {
            Value::Object(row) if text(member(row, "mode")) == mode => Some(row.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(of_mode.len(), ROWS_OF_A_MODE, "the rows of {mode}");
    of_mode
}

/// The scratch directory of one mode's rows, or of one case of this suite that replays no row.
/// The checked helper makes it and gives its path up, so the drop is its one removal.
struct Inputs(PathBuf);

impl Inputs {
    fn path(&self) -> &Path {
        &self.0
    }

    fn new() -> Self {
        let made = Scratch::within(scratch_root(), "chaos-contract-streams");
        let scratch = Self(made.released());
        scratch.write("ledger.json", LEDGER);
        scratch.write("project.yaml", PROJECT);
        scratch.write("empty.json", "{}\n");
        scratch
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.path().join(name), text).expect("an input is written");
    }
}

impl Drop for Inputs {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(self.path());
        if !std::thread::panicking() {
            removed.expect("the scratch directory is removed");
        }
    }
}

/// `wide` gives the ledger of a row's `wide` member: one top-level member for each length, named
/// `k` followed by the zero-based index padded to at least three digits and `length - 4` copies
/// of `x`.
fn wide(lengths: &[Value]) -> String {
    let members: Vec<String> = lengths
        .iter()
        .enumerate()
        .map(|(at, length)| format!("\"k{at:03}{}\": 1", "x".repeat(count(length) - 4)))
        .collect();
    format!("{{{}}}", members.join(", "))
}

fn block_of(sink: impl AsFd) -> u64 {
    let copy = sink
        .as_fd()
        .try_clone_to_owned()
        .expect("the sink is duplicated");
    File::from(copy)
        .metadata()
        .expect("the sink has a status")
        .blksize()
}

/// `started` launches the tool in `scratch` and returns the child and an optional path to the file
/// that took its standard output under `limit`. `block` is the block size the rows of `full`,
/// `pipe` and `limit` were recorded under.
fn started(
    mode: &str,
    args: &[&str],
    scratch: &Path,
    block: u64,
    label: &str,
) -> (std::process::Child, Option<PathBuf>) {
    let mut command = Command::new(BINARY);
    command
        .arg(scratch)
        .arg(NAME)
        .args(args)
        .current_dir(scratch)
        .env_clear()
        .envs(ENVIRONMENT)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut kept = None;
    let mut closed: &'static [libc::c_int] = &[];
    let mut limit = None;
    match mode {
        "plain" => {}
        "closed-out" => closed = &[1],
        "closed-err" => closed = &[2],
        "closed-both" => closed = &[1, 2],
        "full" => {
            let full = OpenOptions::new()
                .write(true)
                .open("/dev/full")
                .expect("/dev/full opens");
            assert_eq!(
                block_of(&full),
                block,
                "{label}: the block size of /dev/full"
            );
            command.stdout(full);
        }
        "pipe" => {
            let writer = unread(io::pipe().expect("the pipe is made"), label, UNREAD_WITHIN);
            assert_eq!(
                block_of(&writer),
                block,
                "{label}: the block size of a pipe"
            );
            command.stdout(writer);
        }
        "limit" => {
            let path = scratch.join("out");
            let file = File::create(&path).expect("the output file is made");
            assert_eq!(
                block_of(&file),
                block,
                "{label}: the block size of the output file"
            );
            command.stdout(file);
            kept = Some(path);
            limit = Some(FILE_LIMIT);
        }
        other => panic!("{label}: {other} is no mode"),
    }
    // SAFETY: between fork and `execve`, the closure calls the async-signal-safe `close` and
    // `setrlimit` with descriptors from a static slice and a stack-local `rlimit`; on failure, the
    // closure returns `io::Error::last_os_error()`.
    unsafe {
        command.pre_exec(move || {
            for fd in closed {
                if libc::close(*fd) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if let Some(bytes) = limit {
                let limit = libc::rlimit {
                    rlim_cur: bytes,
                    rlim_max: bytes,
                };
                if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let child = command
        .spawn()
        .unwrap_or_else(|error| panic!("{label}: the tool starts: {error}"));
    (child, kept)
}

/// `finished` polls `child` for exit, then reads each available output pipe to EOF, stdout before
/// stderr. If `try_wait` fails or reports a running child at or after [`LIMIT`], `finished`
/// attempts to kill and reap `child`, then panics.
fn finished(mut child: std::process::Child, label: &str) -> (Vec<u8>, Vec<u8>, Option<i32>) {
    let begun = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if begun.elapsed() < LIMIT => std::thread::sleep(Duration::from_millis(5)),
            other => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{label}: the tool has not ended within {LIMIT:?}: {other:?}");
            }
        }
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    if let Some(mut pipe) = child.stdout.take() {
        pipe.read_to_end(&mut out).expect("standard output is read");
    }
    if let Some(mut pipe) = child.stderr.take() {
        pipe.read_to_end(&mut err).expect("standard error is read");
    }
    (out, err, status.code())
}

/// `differences` names each of the output, the error and the exit of the run that differs from
/// what `row` holds; `stdout` stores either literal text or the SHA-256 digest and byte length of
/// the output.
fn differences(row: &Object, out: &[u8], err: &[u8], code: Option<i32>) -> Vec<String> {
    let mut differences = Vec::new();
    let same = match member(row, "stdout") {
        Value::Object(digest) => {
            text(member(digest, "sha256")) == hexdigest(out)
                && count(member(digest, "length")) == out.len()
        }
        whole => text(whole).as_bytes() == out,
    };
    if !same {
        differences.push(format!(
            "standard output: {:?}",
            String::from_utf8_lossy(out)
        ));
    }
    if text(member(row, "stderr")).as_bytes() != err {
        differences.push(format!(
            "standard error: {:?}",
            String::from_utf8_lossy(err)
        ));
    }
    if i32::try_from(count(member(row, "exit"))).ok() != code {
        differences.push(format!("the exit: {code:?}"));
    }
    differences
}

/// `ran` starts the tool on `row` in `scratch` and gives what it wrote and its exit. Under `limit`
/// the output is the bytes of the file on standard output.
fn ran(row: &Object, scratch: &Inputs, block: u64) -> (Vec<u8>, Vec<u8>, Option<i32>) {
    let label = text(member(row, "id"));
    if let Value::Array(lengths) = member(row, "wide") {
        scratch.write("wide.json", &wide(lengths));
    }
    let Value::Array(args) = member(row, "args") else {
        panic!("{label}: args is no array");
    };
    let args: Vec<&str> = args.iter().map(text).collect();
    let mode = text(member(row, "mode"));
    let (child, kept) = started(mode, &args, scratch.path(), block, label);
    let (mut out, err, code) = finished(child, label);
    if let Some(kept) = kept {
        out = fs::read(&kept).expect("the output file is read");
        fs::remove_file(&kept).expect("the output file is removed");
    }
    (out, err, code)
}

fn replayed(mode: &str) {
    let recorded = recorded();
    let block = u64::try_from(count(member(&recorded, "block"))).expect("a block size");
    let scratch = Inputs::new();
    let mut failures = Vec::new();
    for row in rows(&recorded, mode) {
        let (out, err, code) = ran(&row, &scratch, block);
        let differences = differences(&row, &out, &err, code);
        if !differences.is_empty() {
            failures.push(format!(
                "{}: {}",
                text(member(&row, "id")),
                differences.join("; ")
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_recorded_file_holds_each_mode_and_no_other() {
    let recorded = recorded();
    let Value::Array(all) = member(&recorded, "rows") else {
        panic!("rows is no array");
    };
    assert_eq!(all.len(), MODES.len() * ROWS_OF_A_MODE);
    for mode in MODES {
        rows(&recorded, mode);
    }
}

#[test]
fn a_run_that_differs_from_its_row_is_named() {
    let recorded = recorded();
    let row = rows(&recorded, "plain")
        .into_iter()
        .find(|row| text(member(row, "id")) == "small-plain")
        .expect("the row small-plain");
    let out = text(member(&row, "stdout")).as_bytes();
    assert_eq!(differences(&row, out, b"", Some(1)), Vec::<String>::new());
    assert_eq!(differences(&row, &out[1..], b"", Some(1)).len(), 1);
    assert_eq!(differences(&row, out, b"x", Some(1)).len(), 1);
    assert_eq!(differences(&row, out, b"", Some(0)), ["the exit: Some(0)"]);
    assert_eq!(differences(&row, out, b"", None), ["the exit: None"]);
}

#[test]
fn two_pipes_take_what_the_script_wrote() {
    replayed("plain");
}

#[test]
fn a_closed_standard_output_sends_the_help_to_standard_error_and_refuses_a_write() {
    replayed("closed-out");
}

#[test]
fn a_closed_standard_error_sends_each_refusal_to_standard_output() {
    replayed("closed-err");
}

#[test]
fn two_closed_streams_leave_the_exit_status_alone() {
    replayed("closed-both");
}

#[test]
fn a_full_device_fails_the_flush_at_the_exit_or_the_write_by_the_size_of_the_text() {
    replayed("full");
}

#[test]
fn a_pipe_with_no_reader_fails_the_flush_at_the_exit_or_the_write_by_the_size_of_the_text() {
    replayed("pipe");
}

#[test]
fn a_file_size_limit_keeps_the_bytes_below_it_and_fails_the_rest() {
    replayed("limit");
}

/// With the frozen script (Python 3.9.25, `python3 -I -B`), the stand-in `git` reads
/// `the caller wrote this\n` from standard input. The script reports `git gave no reason` on
/// standard error and exits 2.
#[test]
fn the_git_child_reads_the_standard_input_the_tool_was_given() {
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let scratch = Inputs::new();
    let bin = scratch.path().join("bin");
    fs::create_dir(&bin).expect("the stand-in's directory is made");
    executable(&bin.join("git"), "#!/bin/sh\ncat > \"$0.stdin\"\nexit 1\n");
    scratch.write("input", "the caller wrote this\n");
    let mut command = Command::new(BINARY);
    command
        .arg(scratch.path())
        .arg(NAME)
        .args(["ledger.json", "--root", ".", "--project", "project.yaml"])
        .args(["--freeze-commit", commit])
        .current_dir(scratch.path())
        .env_clear()
        .env("LC_ALL", "C.UTF-8")
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .stdin(File::open(scratch.path().join("input")).expect("the input opens"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = command.spawn().expect("the tool starts");
    let (out, err, code) = finished(child, "git-stdin");
    let line = format!(
        "validate_contract: {commit} is no commit of this repository: git gave no reason\n"
    );
    assert_eq!(
        (
            String::from_utf8_lossy(&out).as_ref(),
            String::from_utf8_lossy(&err).as_ref(),
            code
        ),
        ("", line.as_str(), Some(2))
    );
    let read = fs::read(bin.join("git.stdin")).expect("the stand-in recorded its input");
    assert_eq!(String::from_utf8_lossy(&read), "the caller wrote this\n");
}

/// With the frozen script (Python 3.9.25, `python3 -I -B`), the stand-in `git` starts without
/// descriptor 0 where the script started without it, and with the null device where the script
/// was given it: the script's line ends `closed` and `open`, exit 2.
#[test]
fn the_git_child_starts_without_a_standard_input_the_tool_started_without() {
    assert!(
        Path::new("/proc/self/fd").is_dir(),
        "the stand-in's probe needs /proc mounted"
    );
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let scratch = Inputs::new();
    let bin = scratch.path().join("bin");
    fs::create_dir(&bin).expect("the stand-in's directory is made");
    let probe = "#!/bin/sh\nif [ -e /proc/self/fd/0 ]; then echo open >&2; else echo closed >&2; fi\n\
                 exit 1\n";
    executable(&bin.join("git"), probe);
    for (closed, word) in [(true, "closed"), (false, "open")] {
        let mut command = Command::new(BINARY);
        command
            .arg(scratch.path())
            .arg(NAME)
            .args(["ledger.json", "--root", ".", "--project", "project.yaml"])
            .args(["--freeze-commit", commit])
            .current_dir(scratch.path())
            .env_clear()
            .env("LC_ALL", "C.UTF-8")
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if closed {
            // SAFETY: between fork and `execve`, the closure calls the async-signal-safe `close`
            // on descriptor 0; on failure, it returns `io::Error::last_os_error()`.
            unsafe {
                command.pre_exec(|| {
                    if libc::close(0) != 0 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        let child = command.spawn().expect("the tool starts");
        let (out, err, code) = finished(child, "git-stdin-closed");
        let line = format!("validate_contract: {commit} is no commit of this repository: {word}\n");
        assert_eq!(
            (
                String::from_utf8_lossy(&out).as_ref(),
                String::from_utf8_lossy(&err).as_ref(),
                code
            ),
            ("", line.as_str(), Some(2)),
            "{word}"
        );
    }
}

/// With standard error open for reading alone, the frozen script's refusal cannot be written and
/// the script exits 120 (Python 3.9.25, `ledger.json --freeze-commit abc`).
#[test]
fn a_refusal_that_standard_error_cannot_take_ends_120() {
    let scratch = Inputs::new();
    let child = Command::new(BINARY)
        .arg(scratch.path())
        .arg(NAME)
        .args(["ledger.json", "--freeze-commit", "abc"])
        .current_dir(scratch.path())
        .env_clear()
        .envs(ENVIRONMENT)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(File::open("/dev/null").expect("the null device opens"))
        .spawn()
        .expect("the tool starts");
    let (out, _, code) = finished(child, "stderr-read-only");
    assert_eq!(
        (String::from_utf8_lossy(&out).as_ref(), code),
        ("", Some(120))
    );
}
