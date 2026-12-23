//! Git reads the repository identified by the `.git` entry at the checkout's top.
//!
//! The source check of the Quint lane, the Quint runner's record and the listing of the compiled
//! sources pin Git's work tree to the top, so Git compares the top's files with the index of the
//! repository it finds. When the top holds no `.git` entry, Git's search can find the repository
//! of a directory above it, whose index names paths from that directory. [`ceiling`] ends the
//! search at the top, so that read fails. [`below`] names the top and the top level of the
//! repository above it in the refusal.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Command, Output};

use crate::environ::{self, Environ};
use crate::git::{self, GitError, REPOSITORY_VARIABLES};
use crate::paths;

#[cfg(test)]
#[path = "top_tests.rs"]
mod tests;

/// Git stops its search for a repository before it enters a directory this variable lists.
pub(crate) const CEILING: &str = "GIT_CEILING_DIRECTORIES";

/// `git -C <top> rev-parse --show-toplevel` names the top level of the repository Git finds from
/// `top`.
pub(crate) const LEVEL: [&str; 2] = ["rev-parse", "--show-toplevel"];

/// A Git child that keeps one of [`REPOSITORY_VARIABLES`] reads the repository, index or work
/// tree that variable names in place of the one it finds from its `-C` directory.
pub(crate) fn unredirected(git: &mut Command) {
    for name in REPOSITORY_VARIABLES {
        git.env_remove(name);
    }
}

/// `ceiling` returns the value of [`CEILING`] for a Git child that reads `top`. The directory
/// above the resolved `top` precedes the entries `environ` holds and bounds Git's search, which
/// can go as far up as `top` from a directory below it. `ceiling` returns `None` for a `top` that
/// resolves to the root directory.
///
/// # Errors
///
/// If [`paths::resolve`] fails, the error names `top` and the resolver's error. If the path of
/// the directory above `top` holds a colon, the error names that directory: the variable
/// separates its entries by colons.
pub(crate) fn ceiling(top: &Path, environ: &Environ) -> Result<Option<OsString>, String> {
    let resolved = paths::resolve(top)
        .map_err(|error| format!("{} cannot be resolved: {error}", top.display()))?;
    let Some(above) = resolved.parent() else {
        return Ok(None);
    };
    if above.as_os_str().as_bytes().contains(&b':') {
        return Err(format!(
            "{} holds a colon, so {CEILING} cannot end Git's search at {}",
            above.display(),
            top.display()
        ));
    }
    let mut value = above.as_os_str().to_owned();
    if let Some(held) = environ::get(environ, CEILING).filter(|held| !held.is_empty()) {
        value.push(":");
        value.push(held);
    }
    Ok(Some(value))
}

/// `below` reports a mismatch between `top` and the top level that `git -C <top>` with [`LEVEL`]
/// printed in `found`. `below` compares the paths [`paths::resolve`] returns. It returns `None`
/// when Git exits with a nonzero status or both paths resolve to the same path. A printed path
/// that is relative or fails to resolve counts as a mismatch.
pub(crate) fn below(top: &Path, found: &Output) -> Option<String> {
    if !found.status.success() {
        return None;
    }
    let level = named(&found.stdout);
    let same = level.is_absolute()
        && matches!(
            (paths::resolve(top), paths::resolve(level)),
            (Ok(held), Ok(named)) if held == named
        );
    if same {
        return None;
    }
    Some(refusal(top, level))
}

fn named(printed: &[u8]) -> &Path {
    Path::new(OsStr::from_bytes(
        printed.strip_suffix(b"\n").unwrap_or(printed),
    ))
}

fn refusal(top: &Path, level: &Path) -> String {
    format!(
        "{} is not the top level of its repository, {}",
        top.display(),
        level.display()
    )
}

pub(crate) fn strayed(top: &Path, here: &Path, printed: &[u8]) -> Option<String> {
    let level = named(printed);
    let within = |path: &Path| {
        matches!(
            (paths::resolve(path), paths::resolve(top)),
            (Ok(path), Ok(top)) if path.starts_with(&top)
        )
    };
    (within(here) && !(level.is_absolute() && within(level))).then(|| refusal(top, level))
}

pub(crate) fn launched(top: &Path, environ: &Environ) -> Result<(), GitError> {
    let here = std::env::current_dir().map_err(|error| {
        GitError::Failed(format!("the working directory cannot be read: {error}"))
    })?;
    launched_from(top, &here, environ)
}

pub(crate) fn launched_from(top: &Path, here: &Path, environ: &Environ) -> Result<(), GitError> {
    let resolved = |path: &Path| {
        paths::resolve(path).map_err(|error| {
            GitError::Failed(format!("{} cannot be resolved: {error}", path.display()))
        })
    };
    if !resolved(here)?.starts_with(resolved(top)?) {
        return Ok(());
    }
    let read = |environ: &Environ, words: [&str; 2]| {
        let args = [OsStr::new("-C"), top.as_os_str()]
            .into_iter()
            .chain(words.map(OsStr::new));
        let args: Vec<&OsStr> = args.collect();
        let found = git::output(environ, &args)?;
        let failure = git::failed(&args, &found.stderr);
        Ok::<_, GitError>((found, failure))
    };
    let bounded = match ceiling(top, environ) {
        Ok(Some(value)) => {
            let mut bounded = environ.clone();
            environ::set(&mut bounded, CEILING, value);
            let (found, failure) = read(&bounded, ["rev-parse", "--git-dir"])?;
            if found.status.success() {
                return Ok(());
            }
            Some(failure)
        }
        Ok(None) | Err(_) => None,
    };
    let (found, failure) = read(environ, LEVEL)?;
    if !found.status.success() {
        return Err(failure);
    }
    match (below(top, &found), bounded) {
        (Some(refusal), _) => Err(GitError::Failed(refusal)),
        (None, Some(failure)) => Err(failure),
        (None, None) => Ok(()),
    }
}
