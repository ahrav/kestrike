//! The reads of the checkout that give a build its revision. Two are those the binder's help
//! states for a build command: the commit, and whether a tracked file differs from it. Git runs
//! in the checkout's top with `GIT_DIR=.git` and no other variable whose name opens with
//! `GIT_`, so the reads are of the checkout's own repository and index, and the status read
//! compares the index with the commit as the repository stores it, whatever a replacement ref
//! names in that commit's place. The status read passes over an entry that the index marks
//! assume-unchanged or skip-worktree, as Git's status does.
//!
//! UNTRACKED-SCRIPT: the status read lists no untracked file, and Cargo compiles and runs a
//! `build.rs` that it finds at the root of a package whose manifest names no build script. So a
//! third read refuses a checkout in which an entry that the index does not track stands at the
//! `build.rs` beside a `Cargo.toml` that the index tracks. It asks the index for the two names
//! and the file system for the entry, and no ignore rule, so a file that Git ignores is refused
//! as one it lists as untracked. A directory whose manifest the index does not track is no
//! crate's root to this read.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Output, Stdio};

use crate::environ::Environ;
use crate::git::spawned;

/// What the reads found of a checkout.
pub(super) enum Source {
    /// The commit's full name, where no tracked file differs from it and no untracked
    /// `build.rs` stands beside a tracked manifest.
    Commit(String),
    /// The checked-out branch has no commit.
    Uncommitted,
    /// A tracked file differs from the commit of this name.
    Differing(String),
    /// No tracked file differs from the commit of this name, and an untracked `build.rs`
    /// stands beside a tracked manifest (UNTRACKED-SCRIPT).
    Scripted(String),
}

/// Whether `text` is a commit's full name: 40 or 64 lowercase hexadecimal digits.
fn names_commit(text: &str) -> bool {
    let digit = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    matches!(text.len(), 40 | 64) && text.bytes().all(digit)
}

/// What Git left of a run with `words` in `top`, under `environ` without each variable whose
/// name opens with `GIT_` and with `GIT_DIR=.git`, with no standard input and its standard
/// error on the null device.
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
        git.args(words).current_dir(top);
        git.stdin(Stdio::null());
        git.stdout(Stdio::piped()).stderr(Stdio::null());
        Ok(())
    });
    let child = started.map_err(|error| format!("git did not start: {error}"))?;
    let ended = child.wait_with_output();
    ended.map_err(|error| format!("git's end is not read: {error}"))
}

/// Whether an entry that the index does not track stands at the `build.rs` beside a
/// `Cargo.toml` that the index tracks, in the checkout at `top` (UNTRACKED-SCRIPT). The index
/// is read by `git ls-files -z` with the two names as glob pathspecs, and each such entry by
/// its own metadata, a link not followed.
///
/// # Errors
///
/// The sentences of [`git`], one with Git's status for a listing that ends otherwise than at
/// status 0, and one for an entry whose metadata is not read, with no byte of a path.
fn scripted(environ: &Environ, top: &Path) -> Result<bool, String> {
    let names = [":(glob)**/Cargo.toml", ":(glob)**/build.rs"];
    let listed = git(environ, top, &["ls-files", "-z", "--", names[0], names[1]])?;
    if !listed.status.success() {
        return Err(format!("git ls-files ended with {}", listed.status));
    }
    let tracked: HashSet<&[u8]> = listed.stdout.split(|byte| *byte == 0).collect();
    for manifest in &tracked {
        let Some(root) = manifest.strip_suffix(b"Cargo.toml") else {
            continue;
        };
        let script = [root, b"build.rs"].concat();
        if tracked.contains(script.as_slice()) {
            continue;
        }
        match fs::symlink_metadata(top.join(OsStr::from_bytes(&script))) {
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("a crate's build.rs is not read: {error}")),
        }
    }
    Ok(false)
}

/// The commit of the checkout at `top`, whether its tracked files are that commit's, and
/// whether an untracked `build.rs` stands beside a tracked manifest, by
/// `git rev-parse --verify --quiet HEAD`, by `git status --porcelain --untracked-files=no`
/// with replacement refs and optional locks off, and by [`scripted`], which is asked only
/// where no tracked file differs. Under `--quiet` Git ends the first read at
/// status 1 with no output for a branch that has no commit, and that one end is
/// [`Source::Uncommitted`]: a `.git` that is no repository ends it at status 128, and that
/// end, a signal's and every other are Git's failure.
///
/// # Errors
///
/// The sentences of [`git`] and of [`scripted`]; one with Git's status for a first read that
/// ends otherwise than at status 0 or at status 1 with no output; one for a first read that
/// ends at status 0 with no commit's name; and one for a status read that ends otherwise than
/// at status 0.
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
        "--no-replace-objects",
        "-c",
        "core.useReplaceRefs=false",
        "--no-optional-locks",
        "status",
        "--porcelain",
        "--untracked-files=no",
    ];
    let changed = git(environ, top, &words)?;
    if !changed.status.success() {
        return Err(format!("git status ended with {}", changed.status));
    }
    if !changed.stdout.is_empty() {
        return Ok(Source::Differing(commit.to_owned()));
    }
    Ok(match scripted(environ, top)? {
        true => Source::Scripted(commit.to_owned()),
        false => Source::Commit(commit.to_owned()),
    })
}
