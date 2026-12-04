//! [`scan`] reads one commit's tree and the attribute lines of its Rust files through Git, and writes
//! the refusals the rules give.

use std::ffi::{OsStr, OsString};
use std::os::fd::BorrowedFd;
use std::os::unix::ffi::OsStrExt;

use super::TOOL;
use super::admissions::{ADMISSIONS, admissions};
use super::manifests;
use super::rules::{Entry, Finding, attribute_lines, findings, tree_entries};
use crate::environ::{Environ, set};
use crate::git;
use crate::stream::emit;
use crate::text::{Text, strip_str};

const HINT: &str = "AGENTS.md states the rule under \"What gets committed\", and \
                    verification/end-to-end-benchmarks.json admits an end-to-end benchmark by name with \
                    its reason";

/// What `git grep` selects under `LC_ALL=C`: a line where `bench` or `feature` follows a `#` with no
/// NUL or line feed between them, whatever bytes stand before the `#`. [`attribute_lines`] then judges
/// each selected line from its first byte.
const ATTRIBUTE_LINES: &str = "#.*(bench|feature)";

/// Why a scan ends with no verdict: the variant gives the exit code, and the text the line [`scan`]
/// writes to `summary` as `{TOOL}: {text}`.
enum Unjudged {
    /// Exit 1: Git that cannot start, or a `git grep` record of no form Git writes.
    Uncaught(String),
    /// Exit 2: a Git command that exits with a status the step does not pass.
    Failed(String),
}

/// `scan` judges the tree of the commit `head` names and returns 0 for no refusal, 1 for a refusal, 2
/// for a Git command that failed or a manifest or an admissions file the scan cannot read, 1 for Git
/// that cannot start or a `git grep` record of no form Git writes, and 120 for a write that failed.
/// When the tree holds no refusal, `scan` returns 0 without writing. Otherwise it joins the refusal
/// lines, writes them to `refusals`, then writes the summary to `summary`. The line of a scan with no
/// verdict goes to `summary`, and so does the error of a failed write to `refusals`.
///
/// Git starts in `environ` and the process's working directory, with `--no-replace-objects`; the
/// `git grep` child alone takes a copy of `environ` with `LC_ALL=C`, so it matches
/// [`ATTRIBUTE_LINES`] byte by byte, and [`attribute_lines`] then judges each selected line from the
/// line's first byte. `head` peels to a commit even when it names a tag. The scan holds the tree's
/// whole listing and the whole output of `git grep` in memory, with no size limit, and reads the
/// admissions file and then each manifest, one blob at a time, each of at most [`BOUND`] bytes. A blob
/// Git cannot read gives `git grep` an error and no record, so the scan judges that file by its path
/// alone. An entry of the work tree's top named as the commit's id makes the revision of `git grep`
/// ambiguous, and `scan` returns 2.
///
/// The caller catches or ignores SIGXFSZ and ignores SIGPIPE, so a write past the soft file size limit
/// fails with `EFBIG`, a write to a pipe with no reader fails with `EPIPE`, and `scan` returns 120.
pub fn scan(
    environ: &Environ,
    head: &OsStr,
    refusals: BorrowedFd<'_>,
    summary: BorrowedFd<'_>,
) -> u8 {
    let (commit, found) = match judged(environ, head) {
        Ok(judged) => judged,
        Err(unjudged) => {
            let (code, text) = match unjudged {
                Unjudged::Uncaught(text) => (1, text),
                Unjudged::Failed(text) => (2, text),
            };
            return emit(summary, &format!("{TOOL}: {text}\n")).map_or(120, |()| code);
        }
    };
    if found.is_empty() {
        return 0;
    }
    let lines: String = found.iter().map(Finding::line).collect();
    if let Err(error) = emit(refusals, &lines) {
        let _ = emit(summary, &format!("{TOOL}: the refusal lines: {error}\n"));
        return 120;
    }
    let short: String = commit.chars().take(12).collect();
    let line = format!("{TOOL}: {short} holds {} refused; {HINT}\n", found.len());
    emit(summary, &line).map_or(120, |()| 1)
}

/// `judged` returns the commit `head` names and the findings of its tree. `git grep` runs at the work
/// tree's top, passed as `-C` where `--show-cdup` answers a path, because a tree search from a
/// subdirectory covers that subtree alone. Its options hold the record's layout and the pattern's
/// syntax whatever `color.*`, `grep.column` and `grep.patternType` set, and `--text` searches a file an
/// attribute marks as binary.
fn judged(environ: &Environ, head: &OsStr) -> Result<(String, Vec<Finding>), Unjudged> {
    let mut revision = head.to_os_string();
    revision.push("^{commit}");
    let words = [
        OsStr::new("rev-parse"),
        OsStr::new("--verify"),
        OsStr::new("--end-of-options"),
        &revision,
    ];
    let named = read(environ, None, &words, &[0])?;
    let commit = strip_str(&String::from_utf8_lossy(&named)).to_owned();
    let words = ["ls-tree", "-r", "-z", "-l", "--full-tree", &commit];
    let entries = tree_entries(&read(environ, None, &words, &[0])?);
    let admitted = match entries
        .iter()
        .find(|entry| entry.path == ADMISSIONS.as_bytes())
    {
        Some(entry) => admissions(&blob_text(environ, entry)?).map_err(Unjudged::Failed)?,
        None => Vec::new(),
    };
    let mut manifests = Vec::new();
    for entry in &entries {
        if entry.path.rsplit(|&byte| byte == b'/').next() != Some(b"Cargo.toml") {
            continue;
        }
        let path = Text::from_os(OsStr::from_bytes(&entry.path));
        let read = manifests::read(&blob_text(environ, entry)?)
            .map_err(|error| {
                Unjudged::Failed(format!(
                    "{path}: the manifest's reader thread does not start: {error}"
                ))
            })?
            .map_err(|error| Unjudged::Failed(format!("{path} is not TOML: {error}")))?;
        manifests.push((path, read));
    }
    let top = top(&read(environ, None, &["rev-parse", "--show-cdup"], &[0])?);
    let words = [
        "grep",
        "--no-color",
        "--no-column",
        "--text",
        "-z",
        "-n",
        "-E",
        "-e",
        ATTRIBUTE_LINES,
        &commit,
    ];
    let mut bytewise = environ.clone();
    set(&mut bytewise, "LC_ALL", OsString::from("C"));
    let records = read(&bytewise, top.as_deref(), &words, &[0, 1])?;
    let marked = attribute_lines(&records, &commit).map_err(|at| {
        Unjudged::Uncaught(format!(
            "git grep: the record at byte {at} is of no form Git writes"
        ))
    })?;
    Ok((commit, findings(&entries, &marked, &admitted, &manifests)))
}

/// The scan accepts a manifest or an admissions file of up to this many bytes, by the size the
/// listing gives and by the size read.
const BOUND: u64 = 1 << 20;

/// `blob_text` reads the blob of `entry` by its object id and returns its text. It refuses, in this
/// order, a non-regular entry, a listed size above [`BOUND`], a missing object id, a failed read, a
/// blob above [`BOUND`], and invalid UTF-8. Each error displays the path as [`Text`]'s `Display`
/// writes it.
fn blob_text(environ: &Environ, entry: &Entry) -> Result<String, Unjudged> {
    let path = Text::from_os(OsStr::from_bytes(&entry.path));
    if !entry.regular {
        return Err(Unjudged::Failed(format!(
            "{path} is a link or a submodule, and no regular file"
        )));
    }
    let over = |size: u64| {
        Unjudged::Failed(format!(
            "{path} holds {size} bytes, over the {BOUND} the scan reads"
        ))
    };
    if let Some(size) = entry.size.filter(|&size| size > BOUND) {
        return Err(over(size));
    }
    let Some(id) = &entry.id else {
        return Err(Unjudged::Failed(format!(
            "git ls-tree: the record of {path} is of no form Git writes"
        )));
    };
    let words = [
        OsStr::new("cat-file"),
        OsStr::new("blob"),
        OsStr::from_bytes(id),
    ];
    let bytes = read(environ, None, &words, &[0]).map_err(|error| match error {
        Unjudged::Uncaught(text) => Unjudged::Uncaught(format!("{path}: {text}")),
        Unjudged::Failed(text) => Unjudged::Failed(format!("{path}: {text}")),
    })?;
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if size > BOUND {
        return Err(over(size));
    }
    String::from_utf8(bytes)
        .map_err(|error| Unjudged::Failed(format!("{path}: {}", error.utf8_error())))
}

/// `top` strips the answer of `git rev-parse --show-cdup` as `str.strip` strips its `surrogateescape`
/// decoding and returns the bytes that remain, or `None` for an empty answer.
fn top(cdup: &[u8]) -> Option<OsString> {
    let top = Text::from_os(OsStr::from_bytes(cdup)).strip();
    (!top.is_empty()).then(|| {
        top.to_os()
            .expect("a surrogateescape decoding encodes back to its bytes")
    })
}

/// `read` returns the standard output of `git --no-replace-objects [-C top] <words>` where Git exits
/// with a code in `passing`. Git that cannot start is [`Unjudged::Uncaught`] with the start's error; any
/// other exit is [`Unjudged::Failed`] with the command named by `words` and Git's standard error.
fn read<S: AsRef<OsStr>>(
    environ: &Environ,
    top: Option<&OsStr>,
    words: &[S],
    passing: &[i32],
) -> Result<Vec<u8>, Unjudged> {
    let mut args: Vec<OsString> = vec!["--no-replace-objects".into()];
    if let Some(top) = top {
        args.extend(["-C".into(), top.to_os_string()]);
    }
    args.extend(words.iter().map(|word| word.as_ref().to_os_string()));
    let output =
        git::output(environ, &args).map_err(|error| Unjudged::Uncaught(error.to_string()))?;
    if output
        .status
        .code()
        .is_some_and(|code| passing.contains(&code))
    {
        Ok(output.stdout)
    } else {
        Err(Unjudged::Failed(
            git::failed(words, &output.stderr).to_string(),
        ))
    }
}

#[cfg(test)]
#[path = "scan_tests.rs"]
mod tests;
