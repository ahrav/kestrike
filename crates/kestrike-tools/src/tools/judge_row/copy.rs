//! The scratch copy of the committed tree: a detached worktree of one commit in a new directory
//! outside the tree, the digests of a run's inputs in it, the row's mutant, and the removal.
//!
//! Invariant: every write of a run lands under the scratch directory, and the removal leaves
//! neither that directory nor an entry of the tree's worktree list behind.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use super::ledger::{Mutant, Row};
use crate::environ::Environ;
use crate::paths::{confined, realpath};
use crate::python::hexdigest;
use crate::temp_dir::make_temp_dir;

/// The workflow whose `STABLE` line pins the toolchain.
pub(super) const WORKFLOW: &str = ".github/workflows/agent-checks.yml";

/// The build's pin files. A receipt binds them beside the row's two files and the judge's own.
pub(super) const PINNED: [&str; 5] = [
    ".cargo/config.toml",
    WORKFLOW,
    "Cargo.lock",
    "Cargo.toml",
    "scripts/tool.sh",
];

/// The judge's own directory, each regular file of which is an input.
pub(super) const OWN: &str = "crates/kestrike-tools/src/tools/judge_row";

/// `git_in` is the standard output of `git -C top args` in `environ`, or Git's failure as text.
pub(super) fn git_in(environ: &Environ, top: &Path, args: &[&OsStr]) -> Result<String, String> {
    let mut words = vec![OsStr::new("-C"), top.as_os_str()];
    words.extend(args);
    crate::git::git(environ, &words).map_err(|error| error.to_string())
}

/// The SHA-256 of the file at the tree-relative `path` under `root`.
fn digest(root: &Path, path: &str) -> Result<String, String> {
    let file = confined(root, Path::new(path)).map_err(|outside| outside.to_string())?;
    let bytes = fs::read(file).map_err(|error| format!("{path} cannot be read: {error}"))?;
    Ok(hexdigest(&bytes))
}

/// `bound` maps the files a receipt binds whatever its row, the pin files and each regular file
/// directly in the judge's directory, to their digests under `root`.
fn bound(root: &Path) -> Result<BTreeMap<String, String>, String> {
    let unread = |error: std::io::Error| format!("{OWN} cannot be read: {error}");
    let mut paths: Vec<String> = PINNED.iter().map(|&path| path.to_owned()).collect();
    let own = confined(root, Path::new(OWN)).map_err(|outside| outside.to_string())?;
    for entry in fs::read_dir(own).map_err(unread)? {
        let entry = entry.map_err(unread)?;
        let regular = entry.file_type().map_err(unread)?.is_file();
        if let (true, Some(name)) = (regular, entry.file_name().to_str()) {
            paths.push(format!("{OWN}/{name}"));
        }
    }
    let digested = |path: String| digest(root, &path).map(|digest| (path, digest));
    paths.into_iter().map(digested).collect()
}

/// A run's scratch directory with the worktree `tree` in it. Dropping it removes both.
pub(super) struct TreeCopy<'a> {
    top: &'a Path,
    environ: &'a Environ,
    scratch: PathBuf,
    removed: bool,
}

impl<'a> TreeCopy<'a> {
    /// `new` makes a directory under the system's temporary directory and adds `commit` there as
    /// a detached worktree of the repository at `top`, with hooks off.
    ///
    /// # Errors
    ///
    /// The temporary directory stands inside `top`, the directory cannot be made, or Git refuses
    /// the worktree; what was made by then is removed.
    pub(super) fn new(top: &'a Path, environ: &'a Environ, commit: &str) -> Result<Self, String> {
        let unmade = |error: &dyn std::fmt::Display| format!("no scratch directory: {error}");
        let root = realpath(&std::env::temp_dir()).map_err(|error| unmade(&error))?;
        if root.starts_with(realpath(top).map_err(|error| unmade(&error))?) {
            return Err(unmade(&"the temporary directory stands inside the tree"));
        }
        let scratch = make_temp_dir("judge-row-", &root).map_err(|error| unmade(&error))?;
        let copy = Self {
            top,
            environ,
            scratch,
            removed: false,
        };
        let tree = copy.tree();
        let add = ["-c", "core.hooksPath=/dev/null", "worktree", "add"].map(OsStr::new);
        let detached = [OsStr::new("--quiet"), OsStr::new("--detach")];
        let place = [tree.as_os_str(), OsStr::new(commit)];
        copy.git(&[&add[..], &detached, &place].concat())?;
        Ok(copy)
    }

    pub(super) fn scratch(&self) -> &Path {
        &self.scratch
    }

    pub(super) fn tree(&self) -> PathBuf {
        self.scratch.join("tree")
    }

    fn git(&self, args: &[&OsStr]) -> Result<String, String> {
        git_in(self.environ, self.top, args)
    }

    /// `file` is the copy's file at the tree-relative `path`.
    ///
    /// # Errors
    ///
    /// The path is absolute, holds `..` or leads out of the copy through a link.
    pub(super) fn file(&self, path: &str) -> Result<PathBuf, String> {
        confined(&self.tree(), Path::new(path)).map_err(|outside| outside.to_string())
    }

    /// `digests` maps each input of a run of `row` to the SHA-256 of its bytes in the copy: the
    /// pin files, each regular file directly in the judge's directory, and the row's statement
    /// file and mutant target.
    ///
    /// # Errors
    ///
    /// An input lies outside the copy or cannot be read, or a pin file or a file of the judge's
    /// directory differs between the tree at `top` and the copy: the launcher builds the judge
    /// that runs from the tree, so a receipt would bind files that judge was not built from.
    pub(super) fn digests(&self, row: &Row) -> Result<BTreeMap<String, String>, String> {
        let tree = self.tree();
        let mut digests = bound(&tree)?;
        let built = bound(self.top)?;
        let mut paths = digests.keys().chain(built.keys());
        if let Some(path) = paths.find(|path| digests.get(*path) != built.get(*path)) {
            return Err(format!(
                "{path} of the tree differs from the one of HEAD, which a receipt binds"
            ));
        }
        for path in [&row.statement, &row.mutant.path] {
            digests.insert(path.clone(), digest(&tree, path)?);
        }
        Ok(digests)
    }

    /// `mutate` replaces the one occurrence of the mutant's `old` text in the copy's file by
    /// `new`.
    ///
    /// # Errors
    ///
    /// The path lies outside the copy, the file cannot be read as text or written, or `old` is
    /// empty, absent or starts at more than one place, overlapping places included.
    pub(super) fn mutate(&self, mutant: &Mutant) -> Result<(), String> {
        let (path, old) = (&mutant.path, mutant.old.as_str());
        let file = self.file(path)?;
        let text = fs::read_to_string(&file).map_err(|error| format!("{path}: {error}"))?;
        let starts = |at: &usize| text.is_char_boundary(*at) && text[*at..].starts_with(old);
        let count = match old {
            "" => 0,
            _ => (0..text.len()).filter(starts).count(),
        };
        if count != 1 {
            return Err(format!(
                "the mutant's old text stands {count} times in {path}, not once"
            ));
        }
        fs::write(&file, text.replacen(old, &mutant.new, 1))
            .map_err(|error| format!("{path}: {error}"))
    }

    /// `close` removes the worktree and the scratch directory.
    ///
    /// # Errors
    ///
    /// The worktree stays listed or the directory stays.
    pub(super) fn close(mut self) -> Result<(), String> {
        self.removed = true;
        self.remove()
    }

    /// The second `--force` removes a locked worktree. Git drops a registration whose directory
    /// is gone, so a removal that failed while the directory stood runs once more behind it. The
    /// listing ends each record with a NUL, so a path with a line feed reads as one record.
    fn remove(&self) -> Result<(), String> {
        let tree = self.tree();
        let mut removal = ["worktree", "remove", "--force", "--force"]
            .map(OsStr::new)
            .to_vec();
        removal.push(tree.as_os_str());
        let first = self.git(&removal);
        let cleared = match fs::remove_dir_all(&self.scratch) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
        if first.is_err() {
            let _ = self.git(&removal);
        }
        let listed = self.git(&["worktree", "list", "--porcelain", "-z"].map(OsStr::new))?;
        let entry = format!("worktree {}", tree.display());
        if listed.split('\0').any(|record| record == entry) {
            return Err(format!("the worktree {} stays listed", tree.display()));
        }
        cleared.map_err(|error| {
            format!(
                "the scratch directory {} stays: {error}",
                self.scratch.display()
            )
        })
    }
}

impl Drop for TreeCopy<'_> {
    fn drop(&mut self) {
        if !self.removed {
            let _ = self.remove();
        }
    }
}

#[cfg(test)]
#[path = "copy_tests.rs"]
mod tests;
