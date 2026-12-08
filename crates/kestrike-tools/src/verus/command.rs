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
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Reads, Values, any, unrecognized};
use crate::environ::Environ;
use crate::genmc::refusal::Error;
use crate::stream::Unbuffered;
use crate::text::Text;

const TOOL: &str = "judge-verus";
const STREAM_FAILED: u8 = 120;
const EXPECTED: &str = "verification/verus/expected.json";
const WORDS: [&str; 3] = ["command", "identity", "reconcile"];
const MATCHED: &[u8] = b"judge-verus: the trust inventory matches its sources\n";

const HELP: &str = concat!(
    "usage: judge-verus [-h] [--verus VERUS] [--evidence EVIDENCE]\n",
    "                   [--revision REVISION]\n",
    "                   {command,identity,reconcile}\n\n",
    "Pin the Verus installation and judge the verification package run.\n\n",
    "positional arguments:\n",
    "  {command,identity,reconcile}\n\n",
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
/// - 0 with the help text, the declared command, the line of `identity` or the line of a matching
///   `reconcile` on standard output and nothing on standard error;
/// - 2 with a usage fault, or with the diagnostic `judge-verus: <words>` of a refused declaration, on
///   standard error; with that diagnostic also for a refused install or record, a system error and a
///   `version.json` without `verus` under `identity`, and with `judge-verus: identity needs Linux`
///   on a target other than Linux, behind the usage faults and ahead of every read; and for a refused
///   inventory and an error of the operating system under `reconcile`;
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
    if values.get("command").is_some_and(|word| word == "identity") {
        return identify(top, &values, environ, out, err);
    }
    let result = if values.get("command").unwrap_or_default() == "reconcile" {
        check_inventory(top).map(|()| MATCHED.to_vec())
    } else {
        declared(top)
    };
    match result {
        Ok(text) => printed(out, err, &text),
        Err(error @ (Error::Refusal(_) | Error::Os(_) | Error::Key(_))) => {
            refused(err, 2, &error.to_string())
        }
        Err(error) => refused(err, 1, &error.to_string()),
    }
}

/// `parse` checks, in order, for an unknown command found by [`word_at`] where every argument ahead of
/// the first `--` reads, help or a reader fault, an unknown parsed command, leftover arguments, and for
/// `identity` an absent or empty `--evidence` and then an absent or empty `--verus`.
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
    if word == "identity" {
        for option in ["--evidence", "--verus"] {
            if !given(option) {
                return reader.refuse(format!("identity needs {option}"));
            }
        }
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
        Err(error @ (Error::Refusal(_) | Error::Os(_) | Error::Key(_))) => {
            refused(err, 2, &error.to_string())
        }
        Err(error) => refused(err, 1, &error.to_string()),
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

fn refused(err: &mut dyn Write, exit: u8, words: &str) -> u8 {
    let line = format!("{TOOL}: {words}\n");
    written(err, line.as_bytes()).map_or(STREAM_FAILED, |()| exit)
}

#[cfg(test)]
#[path = "command_tests.rs"]
pub(in crate::verus) mod tests;
