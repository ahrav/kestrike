//! One library entry serves the GenMC judge's commands. [`run`] parses its arguments before any file
//! read, and every command parses the same options. A help request writes its help text and returns 0,
//! and a usage fault writes its refusal and returns 2. A command writes its output once, after its
//! reads and checks: at exit 0 nothing reaches standard error, and a refusal is one line
//! `judge-genmc: <words>` on standard error. A failed or short write to standard output returns 120.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::evidence::check_config;
#[cfg(target_os = "linux")]
use super::identity::identity;
use super::profile::profile_cases;
use super::refusal::{Error, member, read_json, texts};
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Reads, any, unrecognized};
use crate::environ::Environ;
use crate::stream::Unbuffered;
use crate::text::Text;

const TOOL: &str = "judge-genmc";
const STREAM_FAILED: u8 = 120;
pub(super) const EXPECTED: &str = "verification/genmc/expected.json";
const WORDS: [&str; 5] = ["options", "cases", "identity", "config", "judge"];

const HELP: &str = concat!(
    "usage: judge-genmc [-h] [--profile PROFILE] [--toolchain TOOLCHAIN]\n",
    "                   [--evidence EVIDENCE] [--revision REVISION]\n",
    "                   {options,cases,identity,config,judge}\n\n",
    "Check the GenMC toolchain identity and judge its case runs.\n\n",
    "positional arguments:\n",
    "  {options,cases,identity,config,judge}\n\n",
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
/// names as spelled. `run` returns the command's exit.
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
/// fault on `err`, 2 with the line of a refusal, a failed read or a missing key on `err`, and 1 with
/// one line on `err` for an [`Error`] of another variant. `identity` starts its children with
/// `environ`. The word `judge` returns 2 with the line `judge-genmc: the command judge is not served
/// yet`. A failed write to `out` puts its error on `err`, and a failed write to either stream returns
/// 120.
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
    let done = match word.as_bytes() {
        b"options" => options(top).map(Some),
        b"cases" => cases(top, values.get("--profile")).map(Some),
        b"config" => {
            check_config(Path::new(values.get("--evidence").unwrap_or_default())).map(|()| None)
        }
        b"identity" => identity(
            top,
            values.get("--toolchain").unwrap_or_default(),
            values.get("--evidence").unwrap_or_default(),
            environ,
        )
        .map(Some),
        _ => {
            let words = format!("the command {} is not served yet", Text::from_os(word));
            return refused(err, 2, &words);
        }
    };
    match done {
        Ok(None) => 0,
        Ok(Some(text)) => printed(out, err, &text),
        Err(error @ (Error::Refusal(_) | Error::Os(_) | Error::Key(_))) => {
            refused(err, 2, &error.to_string())
        }
        Err(error) => refused(err, 1, &error.to_string()),
    }
}

/// `parse` checks, in order, for an unknown command found by [`word_at`], a reader fault, an unknown
/// parsed command, leftover arguments, a missing or empty `--evidence` for `config` and `identity`, and
/// a missing or empty `--toolchain` for `identity`.
fn parse(reader: &Reader, args: &[OsString]) -> Parsed {
    if let Some(word) = word_at(reader, args).filter(|word| !known(word)) {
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
    if (word == "config" || word == "identity")
        && values.get("--evidence").is_none_or(OsStr::is_empty)
    {
        return reader.refuse(format!("{} needs --evidence", Text::from_os(word)));
    }
    if word == "identity" && values.get("--toolchain").is_none_or(OsStr::is_empty) {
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

fn cases(top: &Path, profile: Option<&OsStr>) -> Result<Vec<u8>, Error> {
    let expected = read_json(&top.join(EXPECTED))?;
    let profile = profile.map(Text::from_os);
    listing(&profile_cases(&expected, profile.as_ref())?)
}

/// `identity` on a host other than Linux refuses the command, whose children and writes rest on Linux's
/// process and file interfaces.
#[cfg(not(target_os = "linux"))]
fn identity(_: &Path, _: &OsStr, _: &OsStr, _: &Environ) -> Result<Vec<u8>, Error> {
    Err(super::refusal::tool_failure(
        "the command identity is served on Linux alone".to_owned(),
    ))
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
mod tests;
