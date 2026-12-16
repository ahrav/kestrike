//! The scratch copy of the committed tree: a detached worktree of one commit in a new directory
//! outside the tree, the comparison of the tree the judge was built from with it, the digests of
//! a run's inputs in it, the row's mutant, and the removal.
//!
//! Invariants: every write of a run lands under the scratch directory, and the removal leaves
//! neither that directory nor an entry of the tree's worktree list behind. A run goes on only
//! where the files the launcher builds the judge from are in the tree what they are in the copy.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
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

/// What the launcher builds the judge from beside the pin files: the manifest of the tools
/// crate, its build script and its sources, the library modules the judge calls among them.
pub(super) const BUILT: [&str; 3] = [
    "crates/kestrike-tools/Cargo.toml",
    "crates/kestrike-tools/build.rs",
    "crates/kestrike-tools/src",
];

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

/// `entries` adds to `found` each entry that is no directory at or under the tree-relative
/// `start` of `root`, by its path from `root`. A link is an entry and is not followed, and a
/// `start` that does not stand adds nothing.
fn entries(root: &Path, start: &str, found: &mut BTreeSet<PathBuf>) -> Result<(), String> {
    let unread = |path: &Path, error: std::io::Error| {
        let path = path.display();
        format!("{path} cannot be read: {error}")
    };
    let mut pending = vec![PathBuf::from(start)];
    while let Some(path) = pending.pop() {
        let place = root.join(&path);
        match fs::symlink_metadata(&place) {
            Ok(status) if status.is_dir() => {
                for entry in fs::read_dir(&place).map_err(|error| unread(&path, error))? {
                    let entry = entry.map_err(|error| unread(&path, error))?;
                    pending.push(path.join(entry.file_name()));
                }
            }
            Ok(_) => drop(found.insert(path)),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(unread(&path, error)),
        }
    }
    Ok(())
}

/// What stands at a path as a build reads it: a file's bytes, a link's target, or an entry of
/// another kind.
#[derive(PartialEq, Eq)]
enum Content {
    File(Vec<u8>),
    Link(PathBuf),
    Other,
}

/// What stands at the tree-relative `path` of `root`, or `None` where nothing stands. A link is
/// read and not followed.
fn content(root: &Path, path: &Path) -> Result<Option<Content>, String> {
    let unread = |error: std::io::Error| format!("{} cannot be read: {error}", path.display());
    let place = root.join(path);
    let status = match fs::symlink_metadata(&place) {
        Ok(status) => status,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(unread(error)),
    };
    if status.is_symlink() {
        return Ok(Some(Content::Link(fs::read_link(&place).map_err(unread)?)));
    }
    if status.is_file() {
        return Ok(Some(Content::File(fs::read(&place).map_err(unread)?)));
    }
    Ok(Some(Content::Other))
}

/// The places where a mutant's `old` text starts in `text`, overlapping places included. An
/// `old` that opens with a space or a tab starts only where a line of `text` starts, so its
/// indentation is part of the match and tells one of two equal statements from the other. Every
/// other `old` starts wherever it stands, and an empty one nowhere.
fn starts(text: &str, old: &str) -> Vec<usize> {
    if old.is_empty() {
        return Vec::new();
    }
    let indented = old.starts_with([' ', '\t']);
    let opens = |at: usize| !indented || at == 0 || text.as_bytes()[at - 1] == b'\n';
    let stands =
        |at: &usize| text.is_char_boundary(*at) && opens(*at) && text[*at..].starts_with(old);
    (0..text.len()).filter(stands).collect()
}

/// `changed` is `text` with the mutant's `new` in the place of its `old`, at the one place where
/// `old` starts as [`starts`] counts.
///
/// # Errors
///
/// The count of the places where `old` starts, where it is not one.
pub(super) fn changed(text: &str, mutant: &Mutant) -> Result<String, usize> {
    match starts(text, &mutant.old)[..] {
        [at] => {
            let mut changed = text.to_owned();
            changed.replace_range(at..at + mutant.old.len(), &mutant.new);
            Ok(changed)
        }
        ref places => Err(places.len()),
    }
}

/// Whether `listing`, the NUL-ended records of `git worktree list --porcelain -z`, names the
/// worktree `tree`. A record ends at a NUL alone, so a path that holds a line feed is one record.
fn lists(listing: &str, tree: &Path) -> bool {
    let entry = format!("worktree {}", tree.display());
    listing.split('\0').any(|record| record == entry)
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

    /// `built_from_head` holds where the files the launcher builds the judge from are in the
    /// tree at `top` what they are in the copy: the pin files, and each entry of [`BUILT`] by
    /// its name, its kind and its bytes, so an edit, an added file and a removed one each
    /// differ. It reads the tree's working files and no index. A file of the crate under test
    /// is none of them: the row's tests run in the copy, whatever the tree holds.
    ///
    /// # Errors
    ///
    /// The first path that differs, or a file that cannot be read: the launcher builds the judge
    /// that runs from the tree, so its receipt would name a commit that judge was not built
    /// from.
    pub(super) fn built_from_head(&self) -> Result<(), String> {
        let tree = self.tree();
        let mut paths: BTreeSet<PathBuf> = PINNED.iter().map(PathBuf::from).collect();
        for root in [self.top, tree.as_path()] {
            for start in BUILT {
                entries(root, start, &mut paths)?;
            }
        }
        for path in &paths {
            if content(self.top, path)? != content(&tree, path)? {
                let path = path.display();
                return Err(format!(
                    "{path} differs between the tree and HEAD, and the launcher builds the judge \
                     from the tree"
                ));
            }
        }
        Ok(())
    }

    /// `digests` maps each input of a run of `row` to the SHA-256 of its bytes in the copy: the
    /// pin files, each regular file directly in the judge's directory, and the row's statement
    /// file and mutant target.
    ///
    /// # Errors
    ///
    /// An input lies outside the copy or cannot be read.
    pub(super) fn digests(&self, row: &Row) -> Result<BTreeMap<String, String>, String> {
        let tree = self.tree();
        let mut digests = bound(&tree)?;
        for path in [&row.statement, &row.mutant.path] {
            digests.insert(path.clone(), digest(&tree, path)?);
        }
        Ok(digests)
    }

    /// `mutate` writes the copy's file with the mutant's `new` text in the place of its `old`,
    /// at the one place where `old` starts as [`changed`] counts.
    ///
    /// # Errors
    ///
    /// The path lies outside the copy, the file cannot be read as text or written, or `old`
    /// starts at no place or at more than one.
    pub(super) fn mutate(&self, mutant: &Mutant) -> Result<(), String> {
        let path = &mutant.path;
        let file = self.file(path)?;
        let text = fs::read_to_string(&file).map_err(|error| format!("{path}: {error}"))?;
        let changed = changed(&text, mutant).map_err(|count| {
            format!("the mutant's old text stands {count} times in {path}, not once")
        })?;
        fs::write(&file, changed).map_err(|error| format!("{path}: {error}"))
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
        let listed = self.git(&["worktree", "list", "--porcelain", "-z"].map(OsStr::new))?;
        if lists(&listed, &tree) {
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
