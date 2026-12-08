//! The scan's two children: the demangler, which turns each mangled function name into the name a
//! declared site's `symbol` matches, and the version query of the demangler's first word, which the
//! report records. Each child gets exactly the caller's environment and searches that environment's
//! `PATH`. Each call waits until its child exits and reads each stream to EOF.

use std::borrow::Cow;
use std::ffi::OsString;
use std::io;
use std::process::{ExitStatus, Stdio};
use std::sync::LazyLock;

use regex::Regex;

use super::judge::repr;
use super::refusal::{Class, End, Fault, Refusal};
use crate::classes::compiled;
use crate::environ::Environ;
use crate::git::{fed, spawned};
use crate::json::Value;
use crate::python;
use crate::text::{Text, newlines, text};

/// A run of LLVM promotion suffixes ` (.llvm.<digits>)` at the end of a name, each digit of the class
/// [`python::DIGIT`], or one legacy Rust hash `::h` and 16 digits of `[0-9a-f]` there.
pub static SUFFIXES: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"( \(\.llvm\.{}+\))+$|::h[0-9a-f]{{16}}$",
        python::DIGIT.as_str()
    ))
});

fn listed(words: &[Text]) -> String {
    repr(&Value::Array(
        words.iter().cloned().map(Value::String).collect(),
    ))
}

pub(super) fn os_error(error: &io::Error, name: &Text) -> Text {
    let words = crate::plants::files::strerror(error);
    match error.raw_os_error() {
        Some(code) => text!("[Errno ", code, "] ", words, ": ", name.repr()),
        None => Text::from(words),
    }
}

/// `decoded` decodes `bytes` as UTF-8 and reads `\r\n` and a lone `\r` as `\n`.
///
/// # Errors
///
/// Invalid UTF-8 gives [`End::Refused`] with a sentence that names `what` and the decoding error.
fn decoded(bytes: Vec<u8>, what: &str) -> Result<String, End> {
    String::from_utf8(bytes).map(newlines).map_err(|error| {
        End::Refused(Refusal::new(text!(
            what,
            " is no UTF-8: ",
            error.utf8_error().to_string()
        )))
    })
}

fn word(word: &Text) -> Result<OsString, End> {
    word.to_os().ok_or_else(|| {
        End::Refused(Refusal::new(text!(
            "the demangler's word ",
            word.repr(),
            " holds a surrogate with no byte form"
        )))
    })
}

fn program(words: &[Text]) -> Result<OsString, End> {
    let first = words
        .first()
        .ok_or_else(|| Fault::new(Class::IndexError, "the demangler names no command word"))?;
    word(first)
}

/// `tool_version` starts the first word of `command` with `--version` and the caller's standard input.
/// It takes the child's standard output, or its standard error when standard output is empty, strips
/// that text and returns up to its first two lines regardless of the child's exit status.
///
/// # Errors
///
/// An empty `command` is a [`Fault`] of class `IndexError`. A first word with no byte form gives
/// [`End::Refused`], and so does an error of
/// [`process::refuse_ignored_sigchld`](crate::process::refuse_ignored_sigchld), which `tool_version`
/// calls once before the start. An error of the start or of the wait gives `Ok(None)`. Either stream
/// that is no UTF-8 gives [`End::Refused`].
pub fn tool_version(command: &[Text], environ: &Environ) -> Result<Option<Vec<Text>>, End> {
    let program = program(command)?;
    crate::process::refuse_ignored_sigchld().map_err(|e| End::Refused(Refusal::new(e)))?;
    let started = spawned(environ, &program, |child| {
        child
            .arg("--version")
            .stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    });
    let Ok(output) = started.and_then(std::process::Child::wait_with_output) else {
        return Ok(None);
    };
    let stdout = decoded(output.stdout, "the version's standard output")?;
    let stderr = decoded(output.stderr, "the version's standard error")?;
    let chosen = if stdout.is_empty() { stderr } else { stdout };
    let lines = Text::from(chosen).strip().splitlines();
    Ok(Some(lines.into_iter().take(2).collect()))
}

fn ended(status: ExitStatus, command: &str) -> Text {
    match python::returncode(status) {
        code if code < 0 => text!("Command '", command, "' died with signal ", -code, "."),
        code => text!(
            "Command '",
            command,
            "' returned non-zero exit status ",
            code,
            "."
        ),
    }
}

/// `demangle` writes each of `names` and a line feed to the standard input of `demangler` and returns
/// one name for each line of its standard output, with [`SUFFIXES`] removed once. For empty `names` it
/// returns `Ok(Ok(Vec::new()))` before starting `demangler`.
///
/// # Errors
///
/// With names to demangle, an empty `demangler` gives the outer `Err` with a [`Fault`] of class
/// `IndexError`. A command word with no byte form, invalid UTF-8 in either output stream, and an
/// error of [`process::refuse_ignored_sigchld`](crate::process::refuse_ignored_sigchld) before the
/// start give the outer `Err` with [`End::Refused`]. The inner `Err` reports a `spawned` or `fed`
/// error, an exit other than 0, or a count of lines other than the count of names.
pub fn demangle(
    names: &[&str],
    demangler: &[Text],
    environ: &Environ,
) -> Result<Result<Vec<Text>, Refusal>, End> {
    if names.is_empty() {
        return Ok(Ok(Vec::new()));
    }
    let program = program(demangler)?;
    let rest = demangler[1..]
        .iter()
        .map(word)
        .collect::<Result<Vec<_>, _>>()?;
    crate::process::refuse_ignored_sigchld().map_err(|e| End::Refused(Refusal::new(e)))?;
    let shown = listed(demangler);
    let failed =
        |statement: Text| Refusal::new(text!("the demangler ", shown, " failed: ", statement));
    let started = spawned(environ, &program, |child| {
        child
            .args(&rest)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    });
    let child = match started {
        Ok(child) => child,
        Err(error) => return Ok(Err(failed(os_error(&error, &demangler[0])))),
    };
    let mut input = names.join("\n");
    input.push('\n');
    let output = match fed(child, input.as_bytes()) {
        Ok(output) => output,
        Err(error) => return Ok(Err(failed(Text::from(error.to_string())))),
    };
    let stdout = decoded(output.stdout, "the demangler's standard output")?;
    decoded(output.stderr, "the demangler's standard error")?;
    if !output.status.success() {
        return Ok(Err(failed(ended(output.status, &shown))));
    }
    let lines = Text::from(stdout).splitlines();
    if lines.len() != names.len() {
        return Ok(Err(Refusal::new(text!(
            "the demangler returned ",
            lines.len(),
            " names for ",
            names.len()
        ))));
    }
    Ok(Ok(lines.into_iter().map(unsuffixed).collect()))
}

fn unsuffixed(line: Text) -> Text {
    let name = line.to_str().expect("a line of decoded UTF-8 is a text");
    match SUFFIXES.replace_all(name, "") {
        Cow::Borrowed(_) => line,
        Cow::Owned(stripped) => Text::from(stripped),
    }
}
