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
const PINNED: [&str; 5] = [
    ".cargo/config.toml",
    WORKFLOW,
    "Cargo.lock",
    "Cargo.toml",
    "scripts/tool.sh",
];

/// The judge's own directory, each regular file of which is an input.
const OWN: &str = "crates/kestrike-tools/src/tools/judge_row";

/// `git_in` is the standard output of `git -C top args` in `environ`, or Git's failure as text.
pub(super) fn git_in(environ: &Environ, top: &Path, args: &[&OsStr]) -> Result<String, String> {
    let mut words = vec![OsStr::new("-C"), top.as_os_str()];
    words.extend(args);
    crate::git::git(environ, &words).map_err(|error| error.to_string())
}

/// A run's scratch directory with the worktree `tree` in it. Dropping it removes both.
pub(super) struct Copy<'a> {
    top: &'a Path,
    environ: &'a Environ,
    scratch: PathBuf,
    removed: bool,
}

impl<'a> Copy<'a> {
    /// `new` makes a directory under the system's temporary directory and adds `commit` there as
    /// a detached worktree of the repository at `top`, with hooks off.
    ///
    /// # Errors
    ///
    /// The directory cannot be made or stands inside `top`, or Git refuses the worktree; what was
    /// made by then is removed.
    pub(super) fn new(top: &'a Path, environ: &'a Environ, commit: &str) -> Result<Self, String> {
        let unmade = |error: &dyn std::fmt::Display| format!("no scratch directory: {error}");
        let root = realpath(&std::env::temp_dir()).map_err(|error| unmade(&error))?;
        let scratch = make_temp_dir("judge-row-", &root).map_err(|error| unmade(&error))?;
        let copy = Self {
            top,
            environ,
            scratch,
            removed: false,
        };
        if copy
            .scratch
            .starts_with(realpath(top).map_err(|error| unmade(&error))?)
        {
            return Err(unmade(&"the temporary directory stands inside the tree"));
        }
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
    /// pin files, the row's statement file and mutant target, and each regular file directly in
    /// the judge's directory.
    ///
    /// # Errors
    ///
    /// An input lies outside the copy or cannot be read.
    pub(super) fn digests(&self, row: &Row) -> Result<BTreeMap<String, String>, String> {
        let unread = |path: &str, error: std::io::Error| format!("{path} cannot be read: {error}");
        let mut paths: Vec<String> = PINNED.iter().map(|&path| path.to_owned()).collect();
        paths.extend([row.statement.clone(), row.mutant.path.clone()]);
        for entry in fs::read_dir(self.file(OWN)?).map_err(|error| unread(OWN, error))? {
            let entry = entry.map_err(|error| unread(OWN, error))?;
            let regular = entry
                .file_type()
                .map_err(|error| unread(OWN, error))?
                .is_file();
            if let (true, Some(name)) = (regular, entry.file_name().to_str()) {
                paths.push(format!("{OWN}/{name}"));
            }
        }
        let digest = |path: String| {
            let bytes = fs::read(self.file(&path)?).map_err(|error| unread(&path, error))?;
            Ok((path, hexdigest(&bytes)))
        };
        paths.into_iter().map(digest).collect()
    }

    /// `mutate` replaces the one occurrence of the mutant's `old` text in the copy's file by
    /// `new`.
    ///
    /// # Errors
    ///
    /// The path lies outside the copy, the file cannot be read as text or written, or `old` is
    /// empty, absent or stands more than once.
    pub(super) fn mutate(&self, mutant: &Mutant) -> Result<(), String> {
        let (path, old) = (&mutant.path, mutant.old.as_str());
        let file = self.file(path)?;
        let text = fs::read_to_string(&file).map_err(|error| format!("{path}: {error}"))?;
        let count = if old.is_empty() {
            0
        } else {
            text.matches(old).count()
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
    /// is gone, so a removal that failed while the directory stood runs once more behind it.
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
        let listed = self.git(&["worktree", "list", "--porcelain"].map(OsStr::new))?;
        let entry = format!("worktree {}", tree.display());
        if listed.lines().any(|line| line == entry) {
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

impl Drop for Copy<'_> {
    fn drop(&mut self) {
        if !self.removed {
            let _ = self.remove();
        }
    }
}
