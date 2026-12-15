//! The tool's entry: the command word `check`, the two reads and the three endings.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::path::Path;

use super::check::{Mode, PATH, check};
use super::{NAME, record, runbook};
use crate::args::{Commands, Kind, Opt, Parsed, Prefixes, Reader, Word, any};
use crate::git::{blob_bytes, caller_environ, git, is_object_id};
use crate::process::refuse_ignored_sigchld;
use crate::stream::{catch_file_size_signal, emit};
use crate::text::escaped;

const USAGE: &str = "usage: activation-records [-h] {check} ...";
const CHECK_USAGE: &str =
    "usage: activation-records check [-h] --record FILE [--commit REV] [--partial]";

/// The most bytes of a record the tool reads.
const RECORD_LIMIT: u64 = 1 << 24;

const fn option(names: &'static [&'static str], kind: Kind) -> Opt {
    Opt { names, kind }
}

const CHECK: [Opt; 4] = [
    option(&["-h", "--help"], Kind::Help),
    option(
        &["--record"],
        Kind::Value {
            required: true,
            check: any,
        },
    ),
    option(
        &["--commit"],
        Kind::Value {
            required: false,
            check: any,
        },
    ),
    option(&["--partial"], Kind::Flag),
];

/// `record_text` reads the record file `path` whole, up to [`RECORD_LIMIT`] bytes.
fn record_text(path: &OsStr) -> Result<String, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(RECORD_LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > RECORD_LIMIT {
        return Err(format!("it holds more than {RECORD_LIMIT} bytes"));
    }
    String::from_utf8(bytes).map_err(|_| "it is no UTF-8 text".to_owned())
}

/// `runbook_text` resolves `rev` to one commit of the repository the working directory names
/// and returns that commit's id with the text of [`PATH`] in its tree, read from Git's object
/// store.
fn runbook_text(rev: &OsStr) -> Result<(String, String), String> {
    refuse_ignored_sigchld()?;
    let rev = rev.to_str().ok_or("--commit names no commit in UTF-8")?;
    let environ = caller_environ();
    let peeled = format!("{rev}^{{commit}}");
    let commit = git(
        &environ,
        &["rev-parse", "--verify", "--end-of-options", &peeled],
    )
    .map_err(|error| error.to_string())?;
    let commit = commit.trim_end();
    if !is_object_id(commit) {
        return Err(format!("--commit {rev:?} names no single commit"));
    }
    let blobs =
        blob_bytes(&environ, &[format!("{commit}:{PATH}")]).map_err(|error| error.to_string())?;
    let text = blobs.into_iter().next().flatten();
    let text = text.and_then(|bytes| String::from_utf8(bytes).ok());
    let text = text.ok_or_else(|| format!("the commit {commit} holds no text file {PATH}"))?;
    Ok((commit.to_owned(), text))
}

/// `checked` reads the record `file` and the runbook at `rev` and returns the exit status, the
/// text for standard output and the text for standard error: 0 with the pass's line, 1 with one
/// line for each refusal, and 2 with one line where the record or the runbook gives no reading.
fn checked(file: &OsStr, rev: &OsStr, mode: Mode) -> (u8, String, String) {
    let line = |sentence: &str| format!("{NAME}: {}\n", escaped(sentence));
    let unread = |what: String, reason: String| {
        (
            2,
            String::new(),
            line(&format!("{what} is unread: {reason}")),
        )
    };
    let record = record_text(file).and_then(|text| record::read(&text));
    let record = match record {
        Ok(record) => record,
        Err(reason) => return unread(format!("the record {}", Path::new(file).display()), reason),
    };
    let (commit, text) = match runbook_text(rev) {
        Ok(read) => read,
        Err(reason) => return unread("the runbook".to_owned(), reason),
    };
    let runbook = match runbook::read(&text) {
        Ok(runbook) => runbook,
        Err(reason) => return unread(format!("the runbook {PATH} at {commit}"), reason),
    };
    match check(&record, &runbook, mode) {
        Ok(pass) => (0, format!("{pass}\n"), String::new()),
        Err(refusals) => (
            1,
            String::new(),
            refusals.iter().map(|refusal| line(refusal)).collect(),
        ),
    }
}

/// `run` reads the command word and its options from `args` and ends as [`checked`] ends the
/// record they name, in this process's working directory and environment. A refused command
/// line ends with status 2 and the usage and the refusal on standard error, the help goes to
/// standard output with status 0, and a write to a stream that fails ends with status 120.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let fail = |text: &str, code: u8| emit(stderr.as_fd(), text).map_or(120, |()| code);
    if let Err(error) = catch_file_size_signal() {
        return fail(&format!("{NAME}: SIGXFSZ cannot be caught: {error}\n"), 2);
    }
    let help = format!("{USAGE}\n{CHECK_USAGE}\n\n{}", include_str!("help.md"));
    let reader = Reader::new(
        "activation-records check",
        CHECK_USAGE,
        &help,
        Prefixes::Refuse,
        &CHECK,
    );
    let words = [Word {
        word: "check",
        reader,
    }];
    let (code, out, err) = match Commands::new(NAME, USAGE, &help, &words).parse(args) {
        Parsed::Run((_, values)) => {
            let file = values.get("--record").unwrap_or_default();
            let rev = values.get("--commit").unwrap_or(OsStr::new("HEAD"));
            let mode = if values.flag("--partial") {
                Mode::Partial
            } else {
                Mode::Strict
            };
            checked(file, rev, mode)
        }
        Parsed::Help(text) => (0, text, String::new()),
        Parsed::Refused { code, text } => (code, String::new(), text),
    };
    match emit(stdout.as_fd(), &out) {
        Ok(()) => fail(&err, code),
        Err(error) => fail(&format!("{NAME}: standard output: {error}\n"), 120),
    }
}
