//! The tool's entry: the command words `check` and `revisions`, the reads of the two files and of
//! Git's object store, and the three endings.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::path::Path;

use super::check::{Mode, PATH, check};
use super::operator::{self, Operator};
use super::revisions::raised;
use super::{NAME, record, runbook};
use crate::args::{Commands, Kind, Opt, Parsed, Prefixes, Reader, Word, any};
use crate::environ::{Environ, set};
use crate::git::{caller_environ, failed, is_object_id, output};
use crate::ownership::{self, open_regular};
use crate::process::refuse_ignored_sigchld;
use crate::stream::{block_file_size_signal, catch_file_size_signal, emit};
use crate::text::escaped;
use crate::tools::no_python::{SETS, STORED};
use crate::tools::record_places::top::{Launch, level};

const USAGE: &str = "usage: activation-records [-h] {check,revisions} ...";
const CHECK_USAGE: &str = "usage: activation-records check [-h] --record FILE [--commit REV] [--operator FILE] [--partial]";
const REVISIONS_USAGE: &str = "usage: activation-records revisions [-h] --base REV [--commit REV]";

/// The most bytes of a record the tool takes: it reads one byte more to tell a longer file.
const RECORD_LIMIT: u64 = 1 << 24;

/// The most bytes of a runbook the tool takes from a commit.
const RUNBOOK_LIMIT: u64 = 1 << 22;

const fn option(names: &'static [&'static str], kind: Kind) -> Opt {
    Opt { names, kind }
}

const CHECK: [Opt; 5] = [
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
    option(
        &["--operator"],
        Kind::Value {
            required: false,
            check: any,
        },
    ),
    option(&["--partial"], Kind::Flag),
];

const REVISIONS: [Opt; 3] = [
    option(&["-h", "--help"], Kind::Help),
    option(
        &["--base"],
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
];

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

/// `revision` is the value `rev` of the option `option` as a text. It refuses a `rev` that holds
/// a colon, whatever it would name: a path behind a colon selects a tree, a file or a
/// submodule's commit, and the tool judges no commit that a path selects.
pub(super) fn revision<'a>(option: &str, rev: &'a OsStr) -> Result<&'a str, String> {
    let rev = rev
        .to_str()
        .ok_or_else(|| format!("{option} names no commit in UTF-8"))?;
    if rev.contains(':') {
        return Err(format!(
            "{option} takes a revision that holds no colon, and {rev:?} holds one"
        ));
    }
    Ok(rev)
}

/// `launched` is the start of each Git child in the repository that Git selects from the working
/// directory and the caller's Git environment. A child runs under [`SETS`], so it fetches no
/// object that a partial clone lacks.
pub(super) fn launched(top: &Path) -> Result<Launch, String> {
    let mut environ = caller_environ();
    for (name, value) in SETS {
        set(&mut environ, name, value.into());
    }
    let launch = Launch::new(top, environ)?;
    match launch.refused(level) {
        Some(sentence) => Err(sentence),
        None => Ok(launch),
    }
}

/// `stored_bytes` is what `git args` prints over the stored objects, whatever the repository says
/// of replace refs.
pub(super) fn stored_bytes(environ: &Environ, args: &[&str]) -> Result<Vec<u8>, String> {
    let args: Vec<&str> = STORED.iter().chain(args).copied().collect();
    let ended = output(environ, &args).map_err(|error| error.to_string())?;
    if ended.status.success() {
        Ok(ended.stdout)
    } else {
        Err(failed(&args, &ended.stderr).to_string())
    }
}

/// `stored` is [`stored_bytes`] as a text, for an answer of Git's own words.
fn stored(environ: &Environ, args: &[&str]) -> Result<String, String> {
    let printed = stored_bytes(environ, args)?;
    String::from_utf8(printed).map_err(|error| error.utf8_error().to_string())
}

/// One entry of a commit's tree, as `git ls-tree -l` lists it: its mode, its type, its object, its
/// size and its path from the tree's top.
pub(super) struct Entry<'a> {
    mode: &'a str,
    kind: &'a str,
    pub(super) object: &'a str,
    size: &'a str,
    pub(super) path: &'a [u8],
}

impl<'a> Entry<'a> {
    /// `read` reads one record of the listing, with no line end: the four fields, then a tab and the
    /// path. It is `None` for a record of another form.
    pub(super) fn read(record: &'a [u8]) -> Option<Self> {
        let tab = record.iter().position(|byte| *byte == b'\t')?;
        let fields = std::str::from_utf8(&record[..tab]).ok()?;
        let fields: Vec<&str> = fields.split_ascii_whitespace().collect();
        let [mode, kind, object, size] = fields[..] else {
            return None;
        };
        is_object_id(object).then_some(Self {
            mode,
            kind,
            object,
            size,
            path: &record[tab + 1..],
        })
    }

    /// `blob` is the bytes of the entry's object, a blob of at most [`RUNBOOK_LIMIT`] bytes that the
    /// tree of `commit` lists. The object store is trusted for that blob: the bytes Git hands over
    /// are held to neither the listed size nor the listed id.
    ///
    /// # Errors
    ///
    /// `blob` returns one sentence for an entry whose object is no blob, is absent from the store or
    /// holds more bytes by its listed size, which is judged ahead of the read, and for a Git child
    /// that fails.
    pub(super) fn blob(&self, environ: &Environ, commit: &str) -> Result<Vec<u8>, String> {
        let Self { object, .. } = self;
        let path = String::from_utf8_lossy(self.path);
        let absent = || Err(format!("the commit {commit} holds no text file {path}"));
        if self.kind != "blob" {
            return absent();
        }
        // Git lists no size for an object the store lacks, as a partial clone's can.
        let Ok(size) = self.size.parse::<u64>() else {
            return Err(format!(
                "the object store holds no object {object}, which the commit {commit} lists at {path}"
            ));
        };
        // The listing takes the entry's type from its mode. Git would peel a tag at a file's mode
        // to the blob it points at, whose size the listing never gave.
        if stored(environ, &["cat-file", "-t", object])? != "blob\n" {
            return absent();
        }
        if size > RUNBOOK_LIMIT {
            return Err(format!(
                "{path} at the commit {commit} holds more than {RUNBOOK_LIMIT} bytes"
            ));
        }
        stored_bytes(environ, &["cat-file", "blob", object])
    }
}

/// `commit` is the id of the commit that `rev`, the value of the option `option`, names. `rev`
/// names one object, and that object is a commit or a tag of one.
pub(super) fn commit(environ: &Environ, option: &str, rev: &str) -> Result<String, String> {
    let unnamed = || format!("{option} {rev:?} names no single commit");
    let named = stored(environ, &["rev-parse", "--verify", "--end-of-options", rev])?;
    let named = named.trim_end();
    if !is_object_id(named) {
        return Err(unnamed());
    }
    // The peel to a commit is asked of the object `rev` names and never of `rev`'s own words,
    // so the object that is held to a commit is the one `rev` named.
    let peeled = format!("{named}^{{commit}}");
    let peel = ["rev-parse", "--verify", "--end-of-options", &peeled];
    let commit = stored(environ, &peel).map_err(|_| unnamed())?;
    let commit = commit.trim_end();
    if !is_object_id(commit) {
        return Err(unnamed());
    }
    Ok(commit.to_owned())
}

/// `runbook_text` resolves `rev` to one commit of the repository that [`launched`] selects, by
/// [`revision`] ahead of the first Git child and then by [`commit`], and returns that commit's id
/// with the text of [`PATH`] in its tree, its line ends as the blob holds them: the reader splits
/// the lines itself. The entry at [`PATH`] is a regular file whose object is a blob of at
/// most [`RUNBOOK_LIMIT`] bytes, and
/// its text is read by the object id the commit's tree lists, by [`Entry::blob`].
fn runbook_text(top: &Path, rev: &OsStr) -> Result<(String, String), String> {
    refuse_ignored_sigchld()?;
    let rev = revision("--commit", rev)?;
    let launch = launched(top)?;
    let environ = launch.environ();
    let commit = commit(environ, "--commit", rev)?;
    let absent = || format!("the commit {commit} holds no text file {PATH}");
    // A symbolic link and a submodule carry other modes than a regular file's two.
    let listing = ["ls-tree", "-l", "-z", "--full-tree", &commit, "--", PATH];
    let listed = stored_bytes(environ, &listing)?;
    let entry = listed.strip_suffix(b"\0").and_then(Entry::read);
    let regular = |entry: &Entry<'_>| {
        entry.path == PATH.as_bytes() && matches!(entry.mode, "100644" | "100755")
    };
    let entry = entry.filter(regular).ok_or_else(absent)?;
    // A text that is no UTF-8 is no text file; any other failure of the read is Git's to name.
    let text = String::from_utf8(entry.blob(environ, &commit)?).map_err(|_| absent())?;
    Ok((commit, text))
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

/// `line` is the tool's line for `sentence`, cut by [`brief`].
fn line(sentence: &str) -> String {
    format!("{NAME}: {}\n", escaped(&brief(sentence)))
}

/// `checked` reads the record `file` and the runbook at `rev` and returns the exit status, the
/// text for standard output and the text for standard error: 0 with the pass's line, 1 with one
/// line for each refusal, and 2 with one line where the record or the runbook gives no reading.
/// Each line is one of [`line`].
fn checked(
    top: &Path,
    file: &OsStr,
    rev: &OsStr,
    operator: Option<&OsStr>,
    mode: Mode,
) -> (u8, String, String) {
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
    let (commit, text) = match runbook_text(top, rev) {
        Ok(read) => read,
        Err(reason) => return unread("the runbook".to_owned(), reason),
    };
    let runbook = match runbook::read(&text) {
        Ok(runbook) => runbook,
        Err(reason) => return unread(format!("the runbook {PATH} at {commit}"), reason),
    };
    let operator = match operator {
        None => None,
        Some(file) => {
            let path = Path::new(file).display().to_string();
            let slots = &runbook.slots;
            let read = record_text(file)
                .and_then(|text| Operator::read(path.clone(), &text, slots))
                .map_err(|reason| format!("{reason}; {}", operator::form(slots)));
            match read {
                Ok(read) => Some(read),
                Err(reason) => return unread(format!("the operator file {path}"), reason),
            }
        }
    };
    match check(&record, &runbook, operator.as_ref(), mode) {
        Ok(pass) => (0, format!("{pass}\n"), String::new()),
        Err(refusals) => (
            1,
            String::new(),
            refusals.iter().map(|refusal| line(refusal)).collect(),
        ),
    }
}

/// `compared` returns what [`raised`] says of the commits `base` and `rev` in the form of
/// [`checked`]: 0 with the pass's line, 1 with one line for each refused runbook, and 2 with one
/// line where the commits give no comparison.
fn compared(top: &Path, base: &OsStr, rev: &OsStr) -> (u8, String, String) {
    match raised(top, base, rev) {
        Ok(Ok(pass)) => (0, format!("{pass}\n"), String::new()),
        Ok(Err(refusals)) => {
            let refusals = refusals.iter().map(|refusal| line(refusal));
            (1, String::new(), refusals.collect())
        }
        Err(reason) => {
            let refusal = line(&format!("the revisions are unread: {reason}"));
            (2, String::new(), refusal)
        }
    }
}

/// `run` reads the command word and its options from `args` and ends as [`checked`] ends the
/// record they name, or as [`compared`] ends the two commits, in this process's working directory
/// and environment. A refused command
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
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let fail = |text: &str, code: u8| emit(stderr.as_fd(), text).map_or(120, |()| code);
    if let Err(error) = catch_file_size_signal() {
        // Blocked in this thread, the signal stays pending and the refused write fails as one.
        return match block_file_size_signal() {
            Ok(()) => fail(&format!("{NAME}: SIGXFSZ cannot be caught: {error}\n"), 2),
            Err(_) => 120,
        };
    }
    let (text, form) = (include_str!("help.md"), include_str!("form.md"));
    let help = format!("{USAGE}\n{CHECK_USAGE}\n{REVISIONS_USAGE}\n\n{text}\n{form}");
    let reader = |tool, usage, options| Reader::new(tool, usage, &help, Prefixes::Refuse, options);
    let words = [
        Word {
            word: "check",
            reader: reader("activation-records check", CHECK_USAGE, &CHECK[..]),
        },
        Word {
            word: "revisions",
            reader: reader(
                "activation-records revisions",
                REVISIONS_USAGE,
                &REVISIONS[..],
            ),
        },
    ];
    let (code, out, err) = match Commands::new(NAME, USAGE, &help, &words).parse(args) {
        Parsed::Run((word, values)) => {
            let rev = values.get("--commit").unwrap_or(OsStr::new("HEAD"));
            if words[word].word == "revisions" {
                compared(top, values.get("--base").unwrap_or_default(), rev)
            } else {
                let file = values.get("--record").unwrap_or_default();
                let mode = if values.flag("--partial") {
                    Mode::Partial
                } else {
                    Mode::Strict
                };
                checked(top, file, rev, values.get("--operator"), mode)
            }
        }
        Parsed::Help(text) => (0, text, String::new()),
        Parsed::Refused { code, text } => (code, String::new(), text),
    };
    match emit(stdout.as_fd(), &out) {
        Ok(()) => fail(&err, code),
        Err(error) => fail(&format!("{NAME}: standard output: {error}\n"), 120),
    }
}
