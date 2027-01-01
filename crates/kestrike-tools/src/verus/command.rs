//! [`run`] parses the Verus judge's arguments before any file read, and every command parses the same
//! options. A command writes its output once, after its reads and checks.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::declaration::{check_declaration, read_within};
#[cfg(target_os = "linux")]
use super::identity::identity;
use super::inventory::check_inventory;
#[cfg(target_os = "linux")]
use super::receipt::judged;
use super::receipt::{Derived, OUTSIDE, committed, derive};
use super::theorems;
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Reads, Values, any, unrecognized};
use crate::environ::Environ;
use crate::genmc::refusal::{Error, tool_failure};
use crate::json::{self, Object, Value};
use crate::stream::Unbuffered;
use crate::text::Text;

const TOOL: &str = "judge-verus";
const STREAM_FAILED: u8 = 120;
const EXPECTED: &str = "verification/verus/expected.json";
pub(super) const WORDS: [&str; 6] = [
    "command",
    "identity",
    "judge",
    "reconcile",
    "derive",
    "committed",
];
const MATCHED: &[u8] = b"judge-verus: the trust inventory matches its sources\n";

const HELP: &str = concat!(
    "usage: judge-verus [-h] [--verus VERUS] [--evidence EVIDENCE]\n",
    "                   [--revision REVISION]\n",
    "                   {command,identity,judge,reconcile,derive,committed}\n\n",
    "Pin the Verus installation and judge the verification package run.\n\n",
    "positional arguments:\n",
    "  {command,identity,judge,reconcile,derive,committed}\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --verus VERUS\n",
    "  --evidence EVIDENCE\n",
    "  --revision REVISION\n",
);

/// The help row of [`ARGUMENTS`], which [`word_at`] also reads alone to tell a help option from the
/// options that take a value.
const HELP_ROW: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};
const HELP_ONLY: [Opt; 1] = [HELP_ROW];

/// [`word_at`] expects one value for each of `--verus`, `--evidence` and `--revision`; the `command`
/// row is positional.
const ARGUMENTS: [Opt; 5] = [
    HELP_ROW,
    Opt {
        names: &["command"],
        kind: Kind::Positional,
    },
    value(&["--verus"]),
    value(&["--evidence"]),
    value(&["--revision"]),
];

const fn value(names: &'static [&'static str]) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required: false,
            check: any,
        },
    }
}

fn usage(help: &str) -> &str {
    help.split_once("\n\n").map_or(help, |(usage, _)| usage)
}

/// `run` parses `args`, the arguments behind the program's name, and runs the command with the
/// process's standard output, standard error and environment. The declaration is
/// `verification/verus/expected.json` under `top`. `run` returns:
///
/// - 0 with the help text, the declared command, the line of `identity`, the line of a matching
///   `reconcile`, the list of `committed` or the document of `derive` on standard output and nothing
///   on standard error; `derive` returns 0 whatever code its report holds;
/// - the report's code, 0 to 3, for `judge`, with the report as one line on standard output, the two
///   documents written and, where the report has a reason, `judge-verus: <reason>` on standard error;
/// - 2 with a usage fault, or with the diagnostic `judge-verus: <words>` of a refused declaration, on
///   standard error; with that diagnostic also for a refused install or record, a system error and a
///   `version.json` without `verus` under `identity`, for a refused inventory and an error of the
///   operating system under `reconcile`, for an error of the receipt's reads or of a document's write
///   under `judge` and `derive`, and under `derive` alone for an `Error::Value` whose words hold
///   [`OUTSIDE`];
/// - 1 with the diagnostic `judge-verus: <statement>` on standard error for any [`Error`] outside
///   `Error::Refusal`, `Error::Os` and `Error::Key`, as for a declaration nested past the reader's
///   bound;
/// - 120 where a write to standard output returns an error or makes no progress, or a write to
///   standard error returns an error. `run` writes the error of a failed write to standard output to
///   standard error, and the result of that write leaves the exit at 120.
///
/// A diagnostic ends in one line feed, and a name, an item or a path it writes keeps any line feed it
/// holds.
///
/// A write to a pipe that has no reader returns `EPIPE`, and `run` returns 120, where the writing
/// thread ignores, blocks or catches SIGPIPE with a handler that returns; under SIGPIPE's default
/// action, unblocked, that write ends the process. A write of a standard stream past the soft file
/// size limit returns `EFBIG` where the process catches SIGXFSZ with the handler of
/// [`crate::stream::catch_file_size_signal`], and `run` returns 120; under SIGXFSZ's default action
/// that write ends the process. Where a standard-stream descriptor is closed at the write, `run`
/// discards the write and returns the command's exit.
///
/// Precondition for `identity`: while `run` runs, it is the one waiter of each child it starts, the
/// process may signal each such child, and SIGCHLD stays at its default or at a handler set without
/// `SA_NOCLDWAIT`.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let environ: Environ = std::env::vars_os().collect();
    command(
        top,
        args,
        &environ,
        &mut Unbuffered(stdout.as_fd()),
        &mut Unbuffered(stderr.as_fd()),
    )
}

/// `command` returns 0 with the help or the command's output on `out`, 2 with a usage fault or the
/// diagnostic of a refusal, an operating-system error or a missing key on `err`, and 1 with a diagnostic
/// on `err` for an [`Error`] of another variant. A failed
/// write to `out` puts its error on `err`, and `command` returns 120 if a write to either stream fails.
pub(crate) fn command(
    top: &Path,
    args: &[OsString],
    environ: &Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let reader = Reader::new(TOOL, usage(HELP), HELP, Prefixes::Select, &ARGUMENTS);
    let values = match parse(&reader, args) {
        Parsed::Run(values) => values,
        Parsed::Help(text) => return printed(out, err, text.as_bytes()),
        Parsed::Refused { code, text } => {
            return written(err, text.as_bytes()).map_or(STREAM_FAILED, |()| code);
        }
    };
    let word = values.get("command").unwrap_or_default();
    if word == "identity" {
        return identify(top, &values, environ, out, err);
    }
    let given = |name: &str| values.get(name).unwrap_or_default();
    if word == "judge" {
        return judge(top, &values, environ, out, err);
    }
    if word == "derive" {
        let revision = Value::String(Text::from_os(given("--revision")));
        return match derive(top, Path::new(given("--evidence")), revision, environ) {
            Ok(Derived { report, receipt }) => {
                let mut both = Object::new();
                both.insert("report", report);
                both.insert("receipt", receipt);
                let mut line = json::line_sorted(&Value::Object(both));
                line.push('\n');
                printed(out, err, line.as_bytes())
            }
            Err(error) => ended(err, &error, true),
        };
    }
    if word == "committed" {
        return match committed(top) {
            Ok(files) => {
                let paths = files.into_iter().map(Value::String);
                let mut line = json::line(&Value::Array(paths.collect()));
                line.push('\n');
                printed(out, err, line.as_bytes())
            }
            Err(error) => ended(err, &error, false),
        };
    }
    let result = if word == "reconcile" {
        check_inventory(top).and_then(|()| match theorems::gaps(top)? {
            gaps if gaps.is_empty() => Ok(MATCHED.to_vec()),
            gaps => Err(tool_failure(gaps.join("\n"))),
        })
    } else {
        declared(top)
    };
    match result {
        Ok(text) => printed(out, err, &text),
        Err(error) => ended(err, &error, false),
    }
}

/// `parse` checks, in order, for an unknown command found by [`word_at`] where every argument ahead of
/// the first `--` reads, help or a reader fault, an unknown parsed command, leftover arguments, and the
/// first option a word needs that is absent or empty: `--evidence` and then `--verus` for `identity`,
/// `--evidence` for `judge`, and `--evidence` and then `--revision` for `derive`.
fn parse(reader: &Reader, args: &[OsString]) -> Parsed {
    let classified = || {
        args.iter()
            .take_while(|arg| *arg != "--")
            .all(|arg| reader.reads(arg).is_ok())
    };
    if let Some(word) = word_at(reader, args).filter(|word| !known(word) && classified()) {
        return reader.refuse(choice(word));
    }
    let (values, extras) = match reader.parse_known(args) {
        Parsed::Run(parsed) => parsed,
        Parsed::Help(text) => return Parsed::Help(text),
        Parsed::Refused { code, text } => return Parsed::Refused { code, text },
    };
    let word = values.get("command").unwrap_or_default();
    if !known(word) {
        return reader.refuse(choice(word));
    }
    if !extras.is_empty() {
        return reader.refuse(unrecognized(&extras));
    }
    let given = |name: &str| values.get(name).is_some_and(|value| !value.is_empty());
    let needs: &[&str] = match word.as_bytes() {
        b"identity" => &["--evidence", "--verus"],
        b"judge" => &["--evidence"],
        b"derive" => &["--evidence", "--revision"],
        _ => &[],
    };
    if let Some(option) = needs.iter().find(|option| !given(option)) {
        return reader.refuse(format!("{} needs {option}", word.display()));
    }
    Parsed::Run(values)
}

/// `word_at` returns the first argument that reads as a value and that no option ahead of it takes. It
/// passes over an unknown option, and returns `None` at the first `--`, at a help option, at an
/// argument the reader refuses, and at an option or an unknown option where an option ahead of it
/// still waits for its value.
fn word_at<'a>(reader: &Reader, args: &'a [OsString]) -> Option<&'a OsStr> {
    let help = Reader::new(TOOL, "", "", Prefixes::Select, &HELP_ONLY);
    let mut taking = false;
    for arg in args {
        match reader.reads(arg) {
            Ok(Reads::Value) if taking => taking = false,
            Ok(Reads::Value) => return Some(arg),
            Ok(Reads::Option) if !taking && help.reads(arg) != Ok(Reads::Option) => {
                taking = !arg.as_bytes().contains(&b'=');
            }
            Ok(Reads::Unknown) if !taking => {}
            _ => return None,
        }
    }
    None
}

fn known(word: &OsStr) -> bool {
    WORDS
        .iter()
        .any(|known| known.as_bytes() == word.as_bytes())
}

fn choice(word: &OsStr) -> String {
    let choices: Vec<String> = WORDS.iter().map(|word| Text::from(*word).repr()).collect();
    format!(
        "argument command: invalid choice: {} (choose from {})",
        Text::from_os(word).repr(),
        choices.join(", ")
    )
}

fn declared(top: &Path) -> Result<Vec<u8>, Error> {
    let expected = read_within(&top.join(EXPECTED))?;
    let argv = check_declaration(&expected)?;
    let mut text = argv.join("\n").into_bytes();
    text.push(b'\n');
    Ok(text)
}

fn written(stream: &mut dyn Write, bytes: &[u8]) -> io::Result<()> {
    stream.write_all(bytes)?;
    stream.flush()
}

#[cfg(target_os = "linux")]
fn judge(
    top: &Path,
    values: &Values,
    environ: &Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let evidence = Path::new(values.get("--evidence").unwrap_or_default());
    match judged(top, evidence, values.get("--revision"), environ) {
        Ok((code, line, reason)) => match printed(out, err, line.as_bytes()) {
            0 => reason.map_or(code, |reason| refused(err, code, &reason)),
            failed => failed,
        },
        Err(error) => ended(err, &error, false),
    }
}

#[cfg(not(target_os = "linux"))]
fn judge(
    _top: &Path,
    _values: &Values,
    _environ: &Environ,
    _out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    refused(err, 2, "judge needs Linux")
}

#[cfg(target_os = "linux")]
fn identify(
    top: &Path,
    values: &Values,
    environ: &Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let given = |name: &str| values.get(name).unwrap_or_default();
    match identity(
        &top.join(EXPECTED),
        given("--verus"),
        given("--evidence"),
        environ,
    ) {
        Ok(line) => printed(out, err, &line),
        Err(error) => ended(err, &error, false),
    }
}

/// `identify` off Linux writes `judge-verus: identity needs Linux` to `err` ahead of any file read
/// and returns 2, or 120 where that write fails.
#[cfg(not(target_os = "linux"))]
fn identify(
    _top: &Path,
    _values: &Values,
    _environ: &Environ,
    _out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    refused(err, 2, "identity needs Linux")
}

/// `printed` writes `bytes` to `out` and returns 0, or writes the write's error to `err` and returns
/// 120.
fn printed(out: &mut dyn Write, err: &mut dyn Write, bytes: &[u8]) -> u8 {
    match written(out, bytes) {
        Ok(()) => 0,
        Err(error) => {
            let line = format!("{TOOL}: standard output: {error}\n");
            let _ = written(err, line.as_bytes());
            STREAM_FAILED
        }
    }
}

fn ended(err: &mut dyn Write, error: &Error, outside_is_a_tool_failure: bool) -> u8 {
    let exit = match error {
        Error::Refusal(_) | Error::Os(_) | Error::Key(_) => 2,
        Error::Value(words) if outside_is_a_tool_failure && words.contains(OUTSIDE) => 2,
        _ => 1,
    };
    refused(err, exit, &error.to_string())
}

fn refused(err: &mut dyn Write, exit: u8, words: &str) -> u8 {
    let line = format!("{TOOL}: {words}\n");
    written(err, line.as_bytes()).map_or(STREAM_FAILED, |()| exit)
}

#[cfg(test)]
#[path = "command_tests.rs"]
pub(in crate::verus) mod tests;
