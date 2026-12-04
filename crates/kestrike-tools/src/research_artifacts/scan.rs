//! [`scan`] reads one commit's tree and the attribute lines of its Rust files through Git, and writes
//! the refusals the rules give.

use std::ffi::{OsStr, OsString};
use std::os::fd::BorrowedFd;
use std::os::unix::ffi::OsStrExt;

use super::TOOL;
use super::rules::{Finding, attribute_lines, findings, tree_paths};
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
/// for a Git command that failed, 1 for Git that cannot start or a `git grep` record of no form Git
/// writes, and 120 for a write that failed. When the tree holds no refusal, `scan` returns 0 without
/// writing. Otherwise it joins the refusal lines, writes them to `refusals`, then writes the summary
/// to `summary`. The line of a scan with no verdict goes to `summary`, and so does the error of a
/// failed write to `refusals`.
///
/// Git starts in `environ` and the process's working directory, with `--no-replace-objects`; the
/// `git grep` child alone takes a copy of `environ` with `LC_ALL=C`, so it matches
/// [`ATTRIBUTE_LINES`] byte by byte, and [`attribute_lines`] then judges each selected line from the
/// line's first byte. `head` peels to a commit even when it names a tag. The scan holds the tree's
/// whole listing and the whole output of `git grep` in memory, with no size limit. It judges every tree
/// by the four classes, the same for a tree with or without a manifest or an admissions file. A blob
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
    let words = ["ls-tree", "-r", "-z", "--full-tree", &commit];
    let paths = tree_paths(&read(environ, None, &words, &[0])?);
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
    Ok((commit, findings(&paths, &marked)))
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
