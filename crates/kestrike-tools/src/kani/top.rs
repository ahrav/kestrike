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
use crate::git::REPOSITORY_VARIABLES;
use crate::paths;

#[cfg(test)]
#[path = "top_tests.rs"]
pub(crate) mod tests;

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

pub(crate) fn bounded(top: &Path, environ: &Environ) -> Result<Environ, String> {
    let mut given = environ.clone();
    if let Some(value) = ceiling(top, environ)? {
        environ::set(&mut given, CEILING, value);
    }
    Ok(given)
}

/// `below` reports a mismatch between `top` and the top level that `git -C <top>` with [`LEVEL`]
/// printed in `found.stdout`. `below` returns `None` when Git exits unsuccessfully.
pub(crate) fn below(top: &Path, found: &Output) -> Option<String> {
    if !found.status.success() {
        return None;
    }
    apart(top, &found.stdout)
}

/// `apart` reports a mismatch between `top` and the top level that Git `printed` for it.
/// `apart` returns `None` when the printed path is absolute and [`paths::resolve`] maps both
/// paths to the same path.
pub(crate) fn apart(top: &Path, printed: &[u8]) -> Option<String> {
    let level = named(printed);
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

pub(crate) fn named(printed: &[u8]) -> &Path {
    Path::new(OsStr::from_bytes(
        printed.strip_suffix(b"\n").unwrap_or(printed),
    ))
}

pub(crate) fn refusal(top: &Path, level: &Path) -> String {
    format!(
        "{} is not the top level of its repository, {}",
        top.display(),
        level.display()
    )
}
