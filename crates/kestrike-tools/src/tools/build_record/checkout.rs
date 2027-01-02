//! The reads of the checkout that a build rests on. Two give it its revision, as the binder's help
//! states them for a build command: the commit, and whether a tracked file differs from it. The
//! third takes one file out of that commit, whatever stands on the disk. Git runs
//! in the checkout's top with `GIT_DIR=.git` and no other variable whose name opens with
//! `GIT_`, so the reads are of the checkout's own repository and index, and with replacement refs
//! off, so an object is the one that the repository stores under its name, whatever a replacement
//! ref names in its place. The status read passes over an entry that the index marks
//! assume-unchanged or skip-worktree, as Git's status does.

use std::path::Path;
use std::process::{Output, Stdio};

use crate::environ::Environ;
use crate::git::spawned;

/// What the two reads found of a checkout.
pub(super) enum Source {
    /// The commit's full name, where no tracked file differs from it.
    Commit(String),
    /// The checked-out branch has no commit.
    Uncommitted,
    /// A tracked file differs from `commit`. `files` names the first entry that Git's status read
    /// gives, in Git's own spelling, and the count of the others where there are any. The entry of a
    /// rename is two names.
    Differing { commit: String, files: String },
}

/// Whether `text` is a commit's full name: 40 or 64 lowercase hexadecimal digits.
fn names_commit(text: &str) -> bool {
    let digit = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    matches!(text.len(), 40 | 64) && text.bytes().all(digit)
}

/// What Git left of a run with `words` in `top` with replacement refs off, under `environ`
/// without each variable whose name opens with `GIT_` and with `GIT_DIR=.git`, with no standard
/// input and its standard error on the null device.
///
/// # Errors
///
/// A sentence for a Git that does not start and for an end that is not read.
fn git(environ: &Environ, top: &Path, words: &[&str]) -> Result<Output, String> {
    let named_for_git = |name: &std::ffi::OsStr| name.as_encoded_bytes().starts_with(b"GIT_");
    let mut reading: Environ = environ.clone();
    reading.retain(|(name, _)| !named_for_git(name));
    reading.push(("GIT_DIR".into(), ".git".into()));
    let started = spawned(&reading, "git", |git| {
        git.args(["--no-replace-objects", "-c", "core.useReplaceRefs=false"]);
        git.args(words).current_dir(top);
        git.stdin(Stdio::null());
        git.stdout(Stdio::piped()).stderr(Stdio::null());
        Ok(())
    });
    let child = started.map_err(|error| format!("git did not start: {error}"))?;
    let ended = child.wait_with_output();
    ended.map_err(|error| format!("git's end is not read: {error}"))
}

/// The commit of the checkout at `top` and whether its tracked files are that commit's, by
/// `git rev-parse --verify --quiet HEAD` and by `git status --porcelain --untracked-files=no`
/// with optional locks off and quoted paths on. Under `--quiet` Git ends
/// the first read at
/// status 1 with no output for a branch that has no commit, and that one end is
/// [`Source::Uncommitted`]: a `.git` that is no repository ends it at status 128, and that
/// end, a signal's and every other are Git's failure.
///
/// # Errors
///
/// The sentences of [`git`]; one with Git's status for a first read that ends otherwise than
/// at status 0 or at status 1 with no output; one for a first read that ends at status 0 with
/// no commit's name; and one for a status read that ends otherwise than at status 0.
pub(super) fn read(environ: &Environ, top: &Path) -> Result<Source, String> {
    let named = git(environ, top, &["rev-parse", "--verify", "--quiet", "HEAD"])?;
    match named.status.code() {
        Some(0) => {}
        Some(1) if named.stdout.is_empty() => return Ok(Source::Uncommitted),
        _ => {
            return Err(format!(
                "git rev-parse --verify --quiet HEAD ended with {}",
                named.status
            ));
        }
    }
    let commit = String::from_utf8_lossy(&named.stdout);
    let commit = commit.strip_suffix('\n').unwrap_or(&commit);
    if !names_commit(commit) {
        return Err("git rev-parse --verify --quiet HEAD printed no commit's full name".to_owned());
    }
    let words = [
        "-c",
        "core.quotePath=true",
        "--no-optional-locks",
        "status",
        "--porcelain",
        "--untracked-files=no",
    ];
    let changed = git(environ, top, &words)?;
    if !changed.status.success() {
        return Err(format!("git status ended with {}", changed.status));
    }
    // A line of the read is two letters of state, a blank and a path, which Git quotes where it
    // holds a control character or a byte outside ASCII.
    let changed = String::from_utf8_lossy(&changed.stdout);
    let mut paths = changed.lines().map(|line| line.get(3..).unwrap_or(line));
    let commit = commit.to_owned();
    let Some(first) = paths.next() else {
        return Ok(Source::Commit(commit));
    };
    let files = match paths.count() {
        0 => first.to_owned(),
        more => format!("{first} and {more} more"),
    };
    Ok(Source::Differing { commit, files })
}

/// The text of the file `path` of the root of `commit`'s tree, by `git ls-tree` and
/// `git cat-file blob`, which run no filter and follow no link.
///
/// # Errors
///
/// The sentences of [`git`]; one with Git's status for a read that ends otherwise than at status
/// 0; one for a commit that has no entry at `path` or another one than a file, such as a link or a
/// directory; and one for a file that is no UTF-8.
pub(super) fn file(
    environ: &Environ,
    top: &Path,
    commit: &str,
    path: &str,
) -> Result<String, String> {
    let read = |words: &[&str]| {
        let done = git(environ, top, words)?;
        match done.status.success() {
            true => Ok(done.stdout),
            false => Err(format!("git {} ended with {}", words[0], done.status)),
        }
    };
    // An entry reads `MODE KIND OBJECT`, a tab and the path. A file's mode opens with 100, and a
    // link is a blob of the mode 120000. Without `--full-tree` Git would take the path from where
    // the checkout stands in the work tree, which can begin above it.
    let listed = read(&["ls-tree", "--full-tree", commit, "--", path])?;
    let entry = String::from_utf8_lossy(&listed);
    let mut words = entry.split_ascii_whitespace();
    let (Some("100644" | "100755"), Some("blob"), Some(object)) =
        (words.next(), words.next(), words.next())
    else {
        return Err(format!("the commit {commit} holds no file {path}"));
    };
    let text = read(&["cat-file", "blob", object])?;
    String::from_utf8(text)
        .map_err(|_| format!("the file {path} of the commit {commit} is no UTF-8"))
}
