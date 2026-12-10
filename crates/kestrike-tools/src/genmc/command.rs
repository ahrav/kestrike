//! One library entry serves the GenMC judge's commands. [`run`] parses its arguments before any file
//! read, and every command parses the same options. A help request writes its help text and returns 0,
//! and a usage fault writes its refusal and returns 2. A command writes its output once, after its
//! reads and checks: at exit 0 nothing reaches standard error, and a refusal is one message
//! `judge-genmc: <words>` ending in one line feed on standard error. A write to standard output that
//! returns an error or makes no progress returns 120.
//!
//! `config` trusts the directory `--evidence` names, which [`check_config`] reads by name: it asks for
//! the type of `cargo-config.json` there and then opens that name again. `identity` trusts the directory
//! `--toolchain` names and the paths its record gives, which it reads, hashes and starts by name, and the
//! directory `--evidence` names, which it makes and writes. `judge` trusts the directories `--evidence`
//! and `--toolchain` name: it reads both by name and writes into the first by name. `derive` trusts the
//! directory `--evidence` names and the records it reads there by name, and `declared-sources` the
//! checkout's top.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::case::EXPECTED;
#[cfg(target_os = "linux")]
use super::evidence::Site;
use super::evidence::check_config;
#[cfg(target_os = "linux")]
use super::identity::identity;
use super::profile::profile_cases;
use super::refusal::{Error, member, read_json, texts};
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Reads, any, unrecognized};
use crate::environ::Environ;
use crate::json::Value;
#[cfg(target_os = "linux")]
use crate::json::{self, Object};
use crate::paths::pure_bytes;
use crate::python::truthy;
use crate::stream::Unbuffered;
use crate::text::Text;

const TOOL: &str = "judge-genmc";
const STREAM_FAILED: u8 = 120;
const WORDS: [&str; 7] = [
    "options",
    "cases",
    "identity",
    "config",
    "judge",
    "derive",
    "declared-sources",
];

const HELP: &str = concat!(
    "usage: judge-genmc [-h] [--profile PROFILE] [--toolchain TOOLCHAIN]\n",
    "                   [--evidence EVIDENCE] [--revision REVISION]\n",
    "                   {options,cases,identity,config,judge,derive,declared-sources}\n\n",
    "Check the GenMC toolchain identity and judge its case runs.\n\n",
    "positional arguments:\n",
    "  {options,cases,identity,config,judge,derive,declared-sources}\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --profile PROFILE\n",
    "  --toolchain TOOLCHAIN\n",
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
    value(&["--profile"]),
    value(&["--toolchain"]),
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
/// process's environment, standard output and standard error. The declaration is
/// `verification/genmc/expected.json` under `top`, and `config` reads the directory that `--evidence`
/// names in the form [`pure_bytes`] gives it. When `truthy` returns false for the stored `--evidence`
/// value, as for `--evidence=--`, [`parse`] refuses `config` with `config needs --evidence` and
/// `identity` with `identity needs --evidence`, and it refuses `identity` likewise for `--toolchain`. On
/// Linux, `identity` reads `<toolchain>/identity.json` and makes and writes the evidence directory by the
/// pure POSIX form of `--toolchain` and `--evidence`, starts `bin/rustc` under the record's
/// `rustc.toolchain`, and starts the first `ldd` on the `PATH` of the environment with the record's
/// `binary.path` as written.
/// A `-h=` reached as an option is the usage fault `argument -h/--help: ignored explicit argument ''`
/// with exit 2, where the parser of Python 3.9.25 ends with a traceback and exit 1. [`parse`] refuses
/// `judge` with `judge needs --profile and --toolchain` if either option is missing, empty or `--`;
/// otherwise it refuses `judge` with `judge needs --evidence` if `--evidence` is missing, empty or
/// `--`. On Linux, `judge` writes `report.json` and `receipt.json` in the `--evidence` directory,
/// takes the receipt's `ci` member from the environment and returns the report's code, 0 to 3.
/// [`parse`] refuses `derive` with `derive needs --profile, --evidence and --revision` if one of the
/// three is missing, empty or `--`.
///
/// A write of a standard stream past the soft file size limit returns `EFBIG` where the process
/// catches SIGXFSZ with the handler of [`crate::stream::catch_file_size_signal`], and `run` returns
/// 120; under SIGXFSZ's default action that write ends the process. A write of either stream to a pipe
/// with no reader returns `EPIPE` and `run` returns 120 where the process ignores SIGPIPE; under
/// SIGPIPE's default action that write ends the process. [`Unbuffered`] discards writes to a closed
/// standard-stream descriptor, and `run` then returns the command's exit.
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
/// fault on `err`, 2 with the message of a refusal, a missing key or an operating-system error (a failed
/// lookup, listing, open, read or directory creation) on `err`, and 1 with
/// one message on `err` for an [`Error`] of another variant, each message ending in one line feed.
/// `identity` and `judge` start their children with `environ`, and `judge` records `GITHUB_RUN_ID`,
/// `GITHUB_RUN_ATTEMPT` and `GITHUB_JOB` from it in the receipt's `ci` member, `null` for an unset name.
/// `judge` returns the report's code with
/// the report's line on `out` and, where the report holds a reason, `judge-genmc: <reason>` on `err`. A
/// failed write to `out` puts its error on `err`, and a failed write to either stream returns 120.
/// `derive` returns 0 with its pair on `out` whatever the report's code, and `declared-sources` 0 with
/// its array on `out`.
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
    let word = values.get("command").unwrap_or_default();
    let given = |name: &str| values.get(name).unwrap_or_default();
    let done = match word.as_bytes() {
        b"options" => options(top).map(Done::Printed),
        b"cases" => cases(top, &stored(values.get("--profile"))).map(Done::Printed),
        b"config" => {
            let evidence = pure_bytes(given("--evidence").as_bytes());
            check_config(Path::new(OsStr::from_bytes(&evidence))).map(|()| Done::Quiet)
        }
        b"identity" => {
            identity(top, given("--toolchain"), given("--evidence"), environ).map(Done::Printed)
        }
        b"judge" => judge(
            top,
            given("--profile"),
            given("--toolchain"),
            given("--evidence"),
            values.get("--revision"),
            environ,
        ),
        b"derive" => derive(
            top,
            given("--profile"),
            given("--evidence"),
            given("--revision"),
            environ,
        )
        .map(Done::Printed),
        b"declared-sources" => declared(top).map(Done::Printed),
        _ => unreachable!("parse admits the seven words of WORDS alone"),
    };
    match done {
        Ok(Done::Quiet) => 0,
        Ok(Done::Printed(text)) => printed(out, err, &text),
        #[cfg(target_os = "linux")]
        Ok(Done::Judged(report)) => match (printed(out, err, &report.line), report.reason) {
            (0, Some(reason)) => refused(err, report.code, &reason),
            (0, None) => report.code,
            (failed, _) => failed,
        },
        Err(error @ (Error::Refusal(_) | Error::Os(_) | Error::Key(_))) => {
            refused(err, 2, &error.to_string())
        }
        Err(error) => refused(err, 1, &error.to_string()),
    }
}

enum Done {
    Quiet,
    Printed(Vec<u8>),
    #[cfg(target_os = "linux")]
    Judged(super::judgment::Report),
}

#[cfg(target_os = "linux")]
fn judge(
    top: &Path,
    profile: &OsStr,
    toolchain: &OsStr,
    evidence: &OsStr,
    revision: Option<&OsStr>,
    environ: &Environ,
) -> Result<Done, Error> {
    let lane = super::judgment::Lane {
        top,
        profile,
        toolchain,
        evidence,
        environ,
        site: Site::Lane,
    };
    super::judgment::judge(&lane, revision).map(Done::Judged)
}

/// `judge` on a host other than Linux refuses the command, whose children and writes rest on Linux's
/// process and file interfaces.
#[cfg(not(target_os = "linux"))]
fn judge(
    _: &Path,
    _: &OsStr,
    _: &OsStr,
    _: &OsStr,
    _: Option<&OsStr>,
    _: &Environ,
) -> Result<Done, Error> {
    Err(linux_alone("judge"))
}

#[cfg(not(target_os = "linux"))]
fn linux_alone(word: &str) -> Error {
    super::refusal::tool_failure(format!("the command {word} is served on Linux alone"))
}

/// `derive` judges `evidence` under [`Site::Away`] and returns `{"receipt": ..., "report": ...}` as one
/// line with sorted keys, as Python's `json.dumps(value, sort_keys=True)` writes it, and one line feed.
/// The receipt's revision is `revision` and its `ci` the three run variables of `environ`.
///
/// # Errors
///
/// `derive` returns the errors of [`super::judgment::derived`].
#[cfg(target_os = "linux")]
fn derive(
    top: &Path,
    profile: &OsStr,
    evidence: &OsStr,
    revision: &OsStr,
    environ: &Environ,
) -> Result<Vec<u8>, Error> {
    let lane = super::judgment::Lane {
        top,
        profile,
        toolchain: OsStr::new(""),
        evidence,
        environ,
        site: Site::Away,
    };
    let revision = Value::String(Text::from_os(revision));
    let (report, receipt) = super::judgment::derived(&lane, &revision)?;
    let mut pair = Object::new();
    pair.insert("receipt", receipt);
    pair.insert("report", report);
    let mut line = json::line_sorted(&Value::Object(pair)).into_bytes();
    line.push(b'\n');
    Ok(line)
}

/// `declared` returns the paths [`super::judgment::declared_sources`] gives for the declaration under
/// `top` as one JSON array of strings, as Python's `json.dumps` writes it, and one line feed.
///
/// # Errors
///
/// `declared` returns the errors of [`read_json`] and of the sources' listing, and a tool failure for a
/// path that is no UTF-8.
#[cfg(target_os = "linux")]
fn declared(top: &Path) -> Result<Vec<u8>, Error> {
    let expected = read_json(&top.join(EXPECTED))?;
    let mut paths = Vec::new();
    for path in super::judgment::declared_sources(top, &expected)? {
        let Some(path) = path.to_str() else {
            return Err(super::refusal::tool_failure(format!(
                "the declared source {} is no UTF-8 path",
                Text::from_os(path.as_os_str()).repr()
            )));
        };
        paths.push(Value::String(path.into()));
    }
    let mut line = json::line(&Value::Array(paths)).into_bytes();
    line.push(b'\n');
    Ok(line)
}

/// `derive` on a host other than Linux refuses the command, whose judgment rests on Linux's file
/// interfaces.
#[cfg(not(target_os = "linux"))]
fn derive(_: &Path, _: &OsStr, _: &OsStr, _: &OsStr, _: &Environ) -> Result<Vec<u8>, Error> {
    Err(linux_alone("derive"))
}

/// `declared` on a host other than Linux refuses the command, whose listing rests on Linux's file
/// interfaces.
#[cfg(not(target_os = "linux"))]
fn declared(_: &Path) -> Result<Vec<u8>, Error> {
    Err(linux_alone("declared-sources"))
}

/// `parse` checks, in order, for an unknown command found by [`word_at`] where every argument ahead of
/// the first `--` reads, a reader fault, an unknown parsed command, leftover arguments, a `judge` whose
/// `--profile` or `--toolchain` is missing, empty or `--`, a `derive` whose `--profile`, `--evidence` or
/// `--revision` is missing, empty or `--`, a `config`, `identity` or `judge` whose
/// `--evidence` is missing, empty or `--`, and an `identity` whose `--toolchain` is missing, empty or
/// `--`.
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
    let absent = |name: &str| !truthy(&stored(values.get(name)));
    if word == "judge" && (absent("--profile") || absent("--toolchain")) {
        return reader.refuse("judge needs --profile and --toolchain".to_owned());
    }
    if word == "derive"
        && ["--profile", "--evidence", "--revision"]
            .into_iter()
            .any(absent)
    {
        return reader.refuse("derive needs --profile, --evidence and --revision".to_owned());
    }
    if matches!(word.as_bytes(), b"config" | b"identity" | b"judge") && absent("--evidence") {
        return reader.refuse(format!("{} needs --evidence", Text::from_os(word)));
    }
    if word == "identity" && absent("--toolchain") {
        return reader.refuse("identity needs --toolchain".to_owned());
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

fn options(top: &Path) -> Result<Vec<u8>, Error> {
    let expected = read_json(&top.join(EXPECTED))?;
    listing(&texts(member(&expected, "options")?, "an option")?)
}

fn cases(top: &Path, profile: &Value) -> Result<Vec<u8>, Error> {
    let expected = read_json(&top.join(EXPECTED))?;
    let names: Vec<Text> = profile_cases(&expected, profile)?
        .into_iter()
        .map(|name| match name {
            Value::String(name) => Ok(name),
            _ => Err(Error::Type("a case name is no string".to_owned())),
        })
        .collect::<Result<_, _>>()?;
    listing(&names)
}

/// `stored` returns `null` for `None`, an empty array for `--` (as in `--profile=--`), and the text of
/// any other value.
fn stored(spelled: Option<&OsStr>) -> Value {
    match spelled {
        None => Value::Null,
        Some(spelled) if spelled == "--" => Value::Array(Vec::new()),
        Some(spelled) => Value::String(Text::from_os(spelled)),
    }
}

/// `identity` on a host other than Linux refuses the command, whose children and writes rest on Linux's
/// process and file interfaces.
#[cfg(not(target_os = "linux"))]
fn identity(_: &Path, _: &OsStr, _: &OsStr, _: &Environ) -> Result<Vec<u8>, Error> {
    Err(linux_alone("identity"))
}

/// `listing` returns the UTF-8 bytes of `names`, one to a line, each line ending in a line feed, and a
/// lone line feed for no names.
///
/// # Errors
///
/// `listing` returns [`Error::Value`] for a name that holds a lone surrogate, which UTF-8 cannot encode.
fn listing(names: &[Text]) -> Result<Vec<u8>, Error> {
    let mut lines = Vec::new();
    for (at, name) in names.iter().enumerate() {
        let name = name.to_str().ok_or_else(|| {
            Error::Value(format!(
                "the name {} holds a lone surrogate, which UTF-8 cannot encode",
                name.repr()
            ))
        })?;
        if at > 0 {
            lines.push(b'\n');
        }
        lines.extend_from_slice(name.as_bytes());
    }
    lines.push(b'\n');
    Ok(lines)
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
pub(super) mod tests;

#[cfg(all(test, target_os = "linux"))]
#[path = "derive_tests.rs"]
mod derive_tests;
