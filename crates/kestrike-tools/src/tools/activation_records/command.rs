//! The tool's entry: the command word `check`, the two reads and the three endings.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::path::Path;

use super::check::{Mode, PATH, check};
use super::{NAME, record, runbook};
use crate::args::{Commands, Kind, Opt, Parsed, Prefixes, Reader, Values, Word, any};
use crate::environ::set;
use crate::git::{GitError, caller_environ, git, is_object_id};
use crate::ownership::{self, open_regular};
use crate::process::refuse_ignored_sigchld;
use crate::stream::{block_file_size_signal, catch_file_size_signal, emit};
use crate::text::{escaped, newlines};
use crate::tools::no_python::{SETS, STORED};

const USAGE: &str = "usage: activation-records [-h] {check} ...";
const CHECK_USAGE: &str =
    "usage: activation-records check [-h] --record FILE [--commit REV] [--partial]";

/// The most bytes of a record the tool takes: it reads one byte more to tell a longer file.
const RECORD_LIMIT: u64 = 1 << 24;

/// The most bytes of the runbook the tool takes from a commit.
const RUNBOOK_LIMIT: u64 = 1 << 22;

const fn option(names: &'static [&'static str], kind: Kind) -> Opt {
    Opt { names, kind }
}

const CHECK: [Opt; 4] = [
    option(&["-h", "--help"], Kind::Help),
    // Each occurrence of the two is kept, so that `asked` refuses a second one: a row that kept
    // the last value alone would leave a record named ahead of another unread behind that
    // other's pass.
    option(&["--record"], Kind::Repeated { check: any }),
    option(&["--commit"], Kind::Repeated { check: any }),
    option(&["--partial"], Kind::Flag),
];

/// `asked` is the record's path, the revision and the mode that the words behind `check` name:
/// one record, and `HEAD` where no `--commit` names a revision.
///
/// # Errors
///
/// `asked` returns the refusal's sentence for words that name no record, and for words that
/// give `--record` or `--commit` more than once: one run reads one record against one commit,
/// and its one line names neither.
fn asked(values: &Values) -> Result<(&OsStr, &OsStr, Mode), String> {
    let once = |name: &str| match values.all(name) {
        [] => Ok(None),
        [value] => Ok(Some(value.as_os_str())),
        more => Err(format!(
            "check takes {name} once, and the command line gives it {} times",
            more.len()
        )),
    };
    let file = once("--record")?.ok_or("the following arguments are required: --record")?;
    let rev = once("--commit")?.unwrap_or(OsStr::new("HEAD"));
    let mode = if values.flag("--partial") {
        Mode::Partial
    } else {
        Mode::Strict
    };
    Ok((file, rev, mode))
}

/// `record_text` reads the record file `path` whole, up to [`RECORD_LIMIT`] bytes. The path names
/// a regular file, behind any symbolic link: the open waits for no writer of a FIFO and takes no
/// terminal, and the open descriptor is the one that is held to a regular file and read.
fn record_text(path: &OsStr) -> Result<String, String> {
    let opened = open_regular(Path::new(path)).map_err(|error| error.error().to_string())?;
    let file = match opened {
        ownership::Opened::File(file) => file,
        ownership::Opened::Absent => return Err("no file stands at the path".to_owned()),
        ownership::Opened::Other => return Err("it is no regular file".to_owned()),
    };
    let mut bytes = Vec::new();
    file.take(RECORD_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > RECORD_LIMIT {
        return Err(format!("it holds more than {RECORD_LIMIT} bytes"));
    }
    String::from_utf8(bytes).map_err(|_| "it is no UTF-8 text".to_owned())
}

/// `runbook_text` resolves `rev` to one commit of the repository that Git selects from the
/// working directory and the caller's Git environment, and returns that commit's id with the
/// text of [`PATH`] in its tree, its line ends read as line feeds. Each Git child reads the
/// stored objects, whatever the repository says of replace refs, and runs under [`SETS`], so it
/// fetches no object that a partial clone lacks. `rev` names one object, and that object is a
/// commit or a tag of one: a `rev` that names a tree or a file, as one with a path behind a
/// colon does, names no commit. The entry at [`PATH`] is a regular file whose object is a blob
/// of at most [`RUNBOOK_LIMIT`] bytes, and its text is read by the object id the commit's tree
/// lists.
fn runbook_text(rev: &OsStr) -> Result<(String, String), String> {
    refuse_ignored_sigchld()?;
    let rev = rev.to_str().ok_or("--commit names no commit in UTF-8")?;
    let mut environ = caller_environ();
    for (name, value) in SETS {
        set(&mut environ, name, value.into());
    }
    let stored = |args: &[&str]| {
        let args: Vec<&str> = STORED.iter().chain(args).copied().collect();
        git(&environ, &args).map_err(|error| error.to_string())
    };
    let unnamed = || format!("--commit {rev:?} names no single commit");
    let named = stored(&["rev-parse", "--verify", "--end-of-options", rev])?;
    let named = named.trim_end();
    if !is_object_id(named) {
        return Err(unnamed());
    }
    // The peel to a commit is asked of the object `rev` names and never of `rev`'s own words:
    // Git reads `X:Y^{commit}` as the path `Y^{commit}` in the tree of X.
    let peeled = format!("{named}^{{commit}}");
    let commit = stored(&["rev-parse", "--verify", "--end-of-options", &peeled]);
    let commit = commit.map_err(|_| unnamed())?;
    let commit = commit.trim_end();
    if !is_object_id(commit) {
        return Err(unnamed());
    }
    let absent = || format!("the commit {commit} holds no text file {PATH}");
    // One line for the entry: its mode, its type, its object and its size, then a tab and the
    // path. A symbolic link and a submodule carry other modes than a regular file's two.
    let listed = stored(&["ls-tree", "-l", "--full-tree", commit, "--", PATH])?;
    let entry = listed.strip_suffix('\n').unwrap_or(&listed);
    let (fields, path) = entry.split_once('\t').unwrap_or_default();
    let fields: Vec<&str> = fields.split_ascii_whitespace().collect();
    let (object, size) = match fields[..] {
        ["100644" | "100755", "blob", object, size] if path == PATH && is_object_id(object) => {
            (object, size)
        }
        _ => return Err(absent()),
    };
    // Git lists no size for an object the store lacks, as a partial clone's can.
    let Ok(size) = size.parse::<u64>() else {
        return Err(format!(
            "the object store holds no object {object}, which the commit {commit} lists at {PATH}"
        ));
    };
    // The listing takes the entry's type from its mode. Git would peel a tag at a file's mode
    // to the blob it points at, whose size the listing never gave.
    if stored(&["cat-file", "-t", object])? != "blob\n" {
        return Err(absent());
    }
    if size > RUNBOOK_LIMIT {
        return Err(format!(
            "{PATH} at the commit {commit} holds more than {RUNBOOK_LIMIT} bytes"
        ));
    }
    // A text that is no UTF-8 is no text file; any other failure of the read is Git's to name.
    let read = [STORED[0], STORED[1], "cat-file", "blob", object];
    let text = git(&environ, &read).map_err(|error| match error {
        GitError::NotUtf8(_) => absent(),
        failed => failed.to_string(),
    })?;
    Ok((commit.to_owned(), newlines(text)))
}

/// The most characters of one sentence the tool prints in a line: a refusal quotes what the
/// record holds, and one value of a record can be nearly as long as the record.
const LINE_LIMIT: usize = 1024;

/// `brief` is `sentence` up to [`LINE_LIMIT`] characters, with the count of those left out.
fn brief(sentence: &str) -> String {
    match sentence.char_indices().nth(LINE_LIMIT) {
        None => sentence.to_owned(),
        Some((at, _)) => {
            let more = sentence[at..].chars().count();
            format!("{} ... ({more} characters more)", &sentence[..at])
        }
    }
}

/// `checked` reads the record `file` and the runbook at `rev` and returns the exit status, the
/// text for standard output and the text for standard error: 0 with the pass's line, 1 with one
/// line for each refusal, and 2 with one line where the record or the runbook gives no reading.
/// Each line holds its sentence as [`brief`] cuts it.
fn checked(file: &OsStr, rev: &OsStr, mode: Mode) -> (u8, String, String) {
    let line = |sentence: &str| format!("{NAME}: {}\n", escaped(&brief(sentence)));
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
/// standard output with status 0, and a write to a stream that returns an error ends with
/// status 120. The tool's binary starts with SIGPIPE ignored, as a Rust program does; a caller
/// of `run` that keeps SIGPIPE at its default action ends by that signal on a write to a pipe
/// that no one reads.
/// `run` catches SIGXFSZ for the whole process ahead of reading `args` and leaves it caught, so
/// a write that the file size limit refuses fails as a write. Where the signal cannot be caught,
/// `run` blocks it in the calling thread, writes one line and ends with status 2, or with 120
/// where that line cannot be written or the signal cannot be blocked either; it then reads no
/// argument and starts no child.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let fail = |text: &str, code: u8| emit(stderr.as_fd(), text).map_or(120, |()| code);
    if let Err(error) = catch_file_size_signal() {
        // Blocked in this thread, the signal stays pending and the refused write fails as one.
        return match block_file_size_signal() {
            Ok(()) => fail(&format!("{NAME}: SIGXFSZ cannot be caught: {error}\n"), 2),
            Err(_) => 120,
        };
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
    // The words' own refusal takes the form of the reader's: the usage of `check`, then the
    // sentence.
    let parsed = match Commands::new(NAME, USAGE, &help, &words).parse(args) {
        Parsed::Run((word, values)) => match asked(&values) {
            Ok((file, rev, mode)) => Parsed::Run(checked(file, rev, mode)),
            Err(refusal) => words[word].reader.refuse(refusal),
        },
        Parsed::Help(text) => Parsed::Help(text),
        Parsed::Refused { code, text } => Parsed::Refused { code, text },
    };
    let (code, out, err) = match parsed {
        Parsed::Run(ended) => ended,
        Parsed::Help(text) => (0, text, String::new()),
        Parsed::Refused { code, text } => (code, String::new(), text),
    };
    match emit(stdout.as_fd(), &out) {
        Ok(()) => fail(&err, code),
        Err(error) => fail(&format!("{NAME}: standard output: {error}\n"), 120),
    }
}
