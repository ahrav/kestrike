//! The tool's entry: the command word `check`, the two reads and the three endings.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::path::Path;

use super::check::{Mode, PATH, check};
use super::{NAME, record, runbook};
use crate::args::{Commands, Kind, Opt, Parsed, Prefixes, Reader, Word, any};
use crate::git::{caller_environ, git, is_object_id};
use crate::process::refuse_ignored_sigchld;
use crate::stream::{catch_file_size_signal, emit};
use crate::text::{escaped, newlines};
use crate::tools::no_python::STORED;

const USAGE: &str = "usage: activation-records [-h] {check} ...";
const CHECK_USAGE: &str =
    "usage: activation-records check [-h] --record FILE [--commit REV] [--partial]";

/// The most bytes of a record the tool reads.
const RECORD_LIMIT: u64 = 1 << 24;

/// The most bytes of the runbook the tool reads from a commit.
const RUNBOOK_LIMIT: u64 = 1 << 22;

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

/// `runbook_text` resolves `rev` to one commit of the repository that Git selects from the
/// working directory and the caller's Git environment, and returns that commit's id with the
/// text of [`PATH`] in its tree, its line ends read as line feeds. Each Git child reads the
/// stored objects, whatever the repository says of replace refs. The entry at [`PATH`] is a
/// regular file of at most [`RUNBOOK_LIMIT`] bytes, and its text is read by the object id the
/// commit's tree lists.
fn runbook_text(rev: &OsStr) -> Result<(String, String), String> {
    refuse_ignored_sigchld()?;
    let rev = rev.to_str().ok_or("--commit names no commit in UTF-8")?;
    let environ = caller_environ();
    let stored = |args: &[&str]| {
        let args: Vec<&str> = STORED.iter().chain(args).copied().collect();
        git(&environ, &args).map_err(|error| error.to_string())
    };
    let peeled = format!("{rev}^{{commit}}");
    let commit = stored(&["rev-parse", "--verify", "--end-of-options", &peeled])?;
    let commit = commit.trim_end();
    if !is_object_id(commit) {
        return Err(format!("--commit {rev:?} names no single commit"));
    }
    let absent = || format!("the commit {commit} holds no text file {PATH}");
    // One line for the entry: its mode, its type, its object and its size, then a tab and the
    // path. A symbolic link and a submodule carry other modes than a regular file's two.
    let listed = stored(&["ls-tree", "-l", "--full-tree", commit, "--", PATH])?;
    let entry = listed.strip_suffix('\n').unwrap_or(&listed);
    let fields = entry.split('\t').next().unwrap_or_default();
    let fields: Vec<&str> = fields.split_ascii_whitespace().collect();
    let (object, size) = match fields[..] {
        ["100644" | "100755", "blob", object, size] if !entry.contains('\n') => (object, size),
        _ => return Err(absent()),
    };
    if size.parse().map_or(true, |size: u64| size > RUNBOOK_LIMIT) {
        return Err(format!(
            "{PATH} at the commit {commit} holds more than {RUNBOOK_LIMIT} bytes"
        ));
    }
    let text = stored(&["cat-file", "blob", object]).map_err(|_| absent())?;
    Ok((commit.to_owned(), newlines(text)))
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
/// `run` catches SIGXFSZ for the whole process ahead of reading `args`, so a write that the file
/// size limit refuses fails as a write; where the signal cannot be caught it ends with status 2,
/// or 120 where that line cannot be written.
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
