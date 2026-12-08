//! [`tool_output`] starts a tool of this crate through `bounded-start` from the checkout's
//! `scripts/tool.sh`. The checker readers use [`tool_output`] to ask the judges' tools what their
//! declarations expand to.

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;

use super::fault::Fault;
use crate::json::{self, Object, Text, Value};
use crate::python;

/// The seconds `bounded-start` gives each judge it starts.
pub(super) const REJUDGE_SECONDS: u64 = 300;

/// The bytes `bounded-start` takes from each judge's output.
pub(super) const RESULT_BYTES: u64 = 64 << 20;

/// The bytes of a failed start's standard error that its crash quotes, from the end.
const QUOTED: usize = 2000;

fn crash(reason: impl Into<Text>) -> Fault {
    Fault::new("Crash", reason)
}

fn drained(mut stream: impl Read + Send + 'static) -> thread::JoinHandle<std::io::Result<Vec<u8>>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).map(|_| bytes)
    })
}

/// `tool_output` returns the standard output of `words`, a tool of this crate and its
/// arguments, started as `bash scripts/tool.sh bounded-start --seconds REJUDGE_SECONDS --bytes
/// RESULT_BYTES -- WORDS` using the script at `top.join("scripts/tool.sh")`, if the tool exits 0
/// and writes nothing on standard error. `bounded-start` ends its tool once its standard input
/// closes, so the pipe's write end stays open until both output streams reach their end and the
/// child is reaped.
///
/// # Errors
///
/// `tool_output` returns a `Crash` fault that names the command where the start fails, a read of
/// either stream or the wait fails, the tool ends with another exit or writes on standard error,
/// or standard output contains invalid UTF-8.
pub(super) fn tool_output(top: &Path, words: &[&OsStr]) -> Result<String, Fault> {
    let script = top.join("scripts/tool.sh");
    let mut argv: Vec<OsString> = vec![
        "bash".into(),
        script.into_os_string(),
        "bounded-start".into(),
        "--seconds".into(),
        REJUDGE_SECONDS.to_string().into(),
        "--bytes".into(),
        RESULT_BYTES.to_string().into(),
        "--".into(),
    ];
    argv.extend(words.iter().map(|word| word.to_os_string()));
    let shown = argv
        .iter()
        .map(|word| word.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| crash(format!("{shown} cannot start: {error}")))?;
    let held = child.stdin.take();
    let out = child.stdout.take().map(drained);
    let err = child.stderr.take().map(drained);
    let joined = |handle: Option<thread::JoinHandle<std::io::Result<Vec<u8>>>>| {
        handle
            .map(|handle| handle.join().unwrap_or_else(|_| Ok(Vec::new())))
            .transpose()
    };
    let (out, err) = (joined(out), joined(err));
    let status = child.wait();
    drop(held);
    let status = status.map_err(|error| crash(format!("{shown} cannot be waited for: {error}")))?;
    let read = |what: &str, bytes: std::io::Result<Option<Vec<u8>>>| {
        bytes
            .map(Option::unwrap_or_default)
            .map_err(|error| crash(format!("{shown}: its {what} cannot be read: {error}")))
    };
    let (out, err) = (read("standard output", out)?, read("standard error", err)?);
    let code = python::returncode(status);
    if code != 0 || !err.is_empty() {
        let text = String::from_utf8_lossy(&err);
        let start = text
            .char_indices()
            .rev()
            .nth(QUOTED - 1)
            .map_or(0, |(at, _)| at);
        let quoted = python::repr_3_9(&Value::String(Text::from(&text[start..])));
        return Err(crash(format!(
            "{shown} ended with exit {code} and standard error {quoted}"
        )));
    }
    String::from_utf8(out).map_err(|error| crash(format!("{shown} printed no UTF-8: {error}")))
}

/// # Errors
///
/// `kani_declaration` propagates [`tool_output`] faults and returns `JSONDecodeError` for invalid
/// JSON output.
pub(super) fn kani_declaration(top: &Path) -> Result<Value, Fault> {
    let printed = tool_output(top, &[OsStr::new("judge-kani"), OsStr::new("profiles")])?;
    let profiles =
        json::parse(&printed).map_err(|error| Fault::new("JSONDecodeError", error.to_string()))?;
    let mut declared = Object::new();
    declared.insert("profiles", profiles);
    Ok(Value::Object(declared))
}
