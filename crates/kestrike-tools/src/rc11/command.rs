//! One library entry serves the rc11 judge's commands `options`, `identity` and `judge`. [`command`]
//! parses its arguments before any file read. A help request writes its help text and returns 0.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::EXPECTED;
use super::identity::identity;
use super::judgment::Failure;
use super::report::{Derived, derive};
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Reads, any, unrecognized};
use crate::environ::Environ;
use crate::genmc::refusal::{Error, member, read_json};
use crate::hit_gate::write_receipt;
use crate::json::{self, Value};
use crate::paths::{join, pure_os};
use crate::python::{hexdigest, iterated, truthy};
use crate::scan_barriers::git_revision;
use crate::stream::Unbuffered;
use crate::text::Text;

const TOOL: &str = "judge-rc11";
const STREAM_FAILED: u8 = 120;
const WORDS: [&str; 3] = ["options", "identity", "judge"];

const HELP: &str = concat!(
    "usage: judge-rc11 [-h] [--herd7 HERD7] [--libdir LIBDIR]\n",
    "                  [--evidence EVIDENCE] [--revision REVISION]\n",
    "                  {options,identity,judge}\n\n",
    "Pin the herd7 RC11 installation and judge litmus outcomes.\n\n",
    "positional arguments:\n",
    "  {options,identity,judge}\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --herd7 HERD7\n",
    "  --libdir LIBDIR\n",
    "  --evidence EVIDENCE\n",
    "  --revision REVISION\n",
);

const OPTIONS: [Opt; 6] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["command"],
        kind: Kind::Positional,
    },
    value(&["--herd7"]),
    value(&["--libdir"]),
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

/// `run` runs [`command`] with the process's environment, standard output and standard error.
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

/// `command` returns 0 with the help or the command's output on `out`, the reader's code with a usage
/// fault on `err`, 2 with the message of a refusal or a failed read on `err`, and 1 with one message
/// on `err` for an error the script ends on with a traceback, each message ending in one line feed.
/// `judge` returns the report's code, 0 to 3, with a nonempty reason on `err`. `identity` starts
/// herd7 with `environ`, and `judge` starts Git with it where `--revision` is empty. A failed write to
/// either stream returns 120.
pub(crate) fn command(
    top: &Path,
    args: &[OsString],
    environ: &Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let reader = Reader::new(TOOL, usage(HELP), HELP, Prefixes::Select, &OPTIONS);
    let values = match parse(&reader, args) {
        Parsed::Run(values) => values,
        Parsed::Help(text) => return printed(out, err, text.as_bytes()),
        Parsed::Refused { code, text } => {
            return written(err, text.as_bytes()).map_or(STREAM_FAILED, |()| code);
        }
    };
    let given = |name| values.get(name).unwrap_or_default();
    match values.get("command").unwrap_or_default().as_bytes() {
        b"options" => match options(top) {
            Ok(text) => printed(out, err, &text),
            Err(error @ (Error::Refusal(_) | Error::Key(_))) => refused(err, 2, &error.to_string()),
            Err(error) => refused(err, 1, &error.to_string()),
        },
        b"identity" => {
            match identity(
                top,
                given("--herd7"),
                given("--libdir"),
                given("--evidence"),
                environ,
            ) {
                Ok(text) => printed(out, err, &text),
                Err(error @ (Error::Refusal(_) | Error::Os(_))) => {
                    refused(err, 2, &error.to_string())
                }
                Err(error) => refused(err, 1, &error.to_string()),
            }
        }
        _ => judge(
            top,
            given("--evidence"),
            given("--revision"),
            environ,
            out,
            err,
        ),
    }
}

/// `parse` checks, in order, for an unknown command found by [`word_at`] where every argument ahead of
/// the first `--` reads, a reader fault, an unknown parsed command, leftover arguments, an `identity`
/// or `judge` whose `--evidence` is missing or empty, and an `identity` whose `--herd7` or `--libdir`
/// is missing or empty.
fn parse(reader: &Reader, args: &[OsString]) -> Parsed {
    let classified = args
        .iter()
        .take_while(|arg| *arg != "--")
        .all(|arg| reader.reads(arg).is_ok());
    if let Some(word) = word_at(reader, args).filter(|word| classified && !known(word)) {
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
    if word == "options" {
        return Parsed::Run(values);
    }
    let set = |name| truthy(&stored(values.get(name)));
    if !set("--evidence") {
        return reader.refuse(format!("{} needs --evidence", Text::from_os(word)));
    }
    if word == "identity" && !(set("--herd7") && set("--libdir")) {
        return reader.refuse("identity needs --herd7 and --libdir".to_owned());
    }
    Parsed::Run(values)
}

/// `word_at` returns the first argument that reads as a value and that no option ahead of it takes,
/// where every option ahead of it takes its value and none asks for help.
fn word_at<'a>(reader: &Reader, args: &'a [OsString]) -> Option<&'a OsStr> {
    let mut taking = false;
    for arg in args {
        let name = arg
            .as_bytes()
            .split(|&byte| byte == b'=')
            .next()
            .unwrap_or_default();
        let helps = name.starts_with(b"-h") || (name.len() > 2 && b"--help".starts_with(name));
        match reader.reads(arg) {
            Ok(Reads::Value) if taking => taking = false,
            Ok(Reads::Value) => return Some(arg),
            Ok(Reads::Option) if !taking && !helps => taking = name.len() == arg.len(),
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

fn stored(spelled: Option<&OsStr>) -> Value {
    match spelled {
        None => Value::Null,
        Some(spelled) if spelled == "--" => Value::Array(Vec::new()),
        Some(spelled) => Value::String(Text::from_os(spelled)),
    }
}

/// `options` gives each member of the declaration's `options` on a line, as Python's iteration gives
/// the members: a string's characters, and an object's keys.
fn options(top: &Path) -> Result<Vec<u8>, Error> {
    let expected = read_json(&top.join(EXPECTED))?;
    let options = member(&expected, "options")?;
    let listed = iterated(options)
        .ok_or_else(|| Error::Type("the declared options are no list".to_owned()))?;
    let mut lines = Vec::new();
    for (at, option) in listed.iter().enumerate() {
        let Value::String(option) = option else {
            return Err(Error::Type("a declared option is no string".to_owned()));
        };
        let option = option.to_str().ok_or_else(|| {
            Error::Value(format!(
                "the option {} holds a lone surrogate",
                option.repr()
            ))
        })?;
        if at > 0 {
            lines.push(b'\n');
        }
        lines.extend_from_slice(option.as_bytes());
    }
    lines.push(b'\n');
    Ok(lines)
}

fn joined(directory: &OsStr, name: &str) -> PathBuf {
    let path = pure_os(&join(directory.as_bytes(), name.as_bytes()));
    PathBuf::from(OsString::from(OsStr::from_bytes(&path)))
}

/// `judge` judges `evidence` on the lane's host at `revision`, or at the commit Git names for `HEAD`
/// under `top` when `revision` is empty, writes `report.json` and then `receipt.json` under
/// `evidence`, the receipt binding the written report's digest, and prints the report on one line
/// with sorted keys.
fn judge(
    top: &Path,
    evidence: &OsStr,
    revision: &OsStr,
    environ: &Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let revision = if revision.is_empty() {
        match git_revision(top, environ) {
            Ok(revision) => revision.map(Text::from),
            Err(refusal) => return refused(err, 2, &refusal.to_string()),
        }
    } else {
        Some(Text::from_os(revision))
    };
    let directory = PathBuf::from(OsString::from(OsStr::from_bytes(&pure_os(
        evidence.as_bytes(),
    ))));
    let Derived {
        code,
        reason,
        report,
        mut receipt,
    } = match derive(top, &directory, revision.as_ref(), true, environ) {
        Ok(derived) => derived,
        Err(failure @ Failure::Crash(_)) => return refused(err, 1, &failure.to_string()),
        Err(failure) => return refused(err, 2, &failure.to_string()),
    };
    let mut text = json::indented(&report).expect("a report holds no float");
    text.push('\n');
    if let Err(refusal) = write_receipt(&joined(evidence, "report.json"), &text) {
        return refused(err, 2, &refusal.to_string());
    }
    if let Value::Object(receipt) = &mut receipt
        && let Some(Value::Object(inputs)) = receipt.get_mut("inputs")
    {
        inputs.insert(
            "report.json",
            Value::String(hexdigest(text.as_bytes()).into()),
        );
    }
    let mut written_receipt = json::indented(&receipt).expect("a receipt holds no float");
    written_receipt.push('\n');
    if let Err(refusal) = write_receipt(&joined(evidence, "receipt.json"), &written_receipt) {
        return refused(err, 2, &refusal.to_string());
    }
    let mut line = json::line_sorted(&report);
    line.push('\n');
    if printed(out, err, line.as_bytes()) != 0 {
        return STREAM_FAILED;
    }
    match reason {
        Some(reason) if !reason.is_empty() => refused(err, code, &reason),
        _ => code,
    }
}

fn written(stream: &mut dyn Write, bytes: &[u8]) -> io::Result<()> {
    stream.write_all(bytes)?;
    stream.flush()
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
mod tests;
