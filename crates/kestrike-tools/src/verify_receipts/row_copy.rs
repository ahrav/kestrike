//! The scratch copy of the judged commit: a detached worktree of one commit in a new directory
//! outside the tree, its comparison with the entries the commit names, the one-line change of a
//! row's mutant, and the removal.
//!
//! Invariants: every write of a run lands under the scratch directory, and the removal leaves
//! neither that directory nor an entry of the tree's worktree list behind. A copy stands only
//! where its `HEAD` is the judged commit and its files are the commit's.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use sha1::Sha1;
use sha2::Sha256;

use super::contract::git_read;
use super::fault::Fault;
use super::row::git;
use super::row_receipt::refusal;
use crate::environ::{self, Environ};
use crate::paths::realpath;
use crate::red_green::tree::{EXECUTABLE, Entries, FILE, blob_id, named_entries, tree_difference};
use crate::temp_dir::make_temp_dir;
use crate::text::Text;

/// `mutated` is `text` with `new` in the place of `old`, at the one place where `old` starts,
/// overlapping places counted.
///
/// # Errors
///
/// The count of the places where `old` starts, where it is not one; an empty `old` starts
/// nowhere.
pub(super) fn mutated(text: &str, old: &str, new: &str) -> Result<String, usize> {
    let starts = |at: &usize| text.is_char_boundary(*at) && text[*at..].starts_with(old);
    let places: Vec<usize> = (0..text.len()).filter(starts).collect();
    match places[..] {
        _ if old.is_empty() => Err(0),
        [at] => Ok([&text[..at], new, &text[at + old.len()..]].concat()),
        _ => Err(places.len()),
    }
}

/// A run's scratch directory with the worktree `tree` in it. Dropping it removes both.
pub(super) struct Scratch<'a> {
    top: &'a Path,
    environ: &'a Environ,
    scratch: PathBuf,
    entries: Entries,
}

impl<'a> Scratch<'a> {
    /// `new` makes a directory under the temporary directory `environ` names, `/tmp` where it
    /// names none, and adds `commit` there as a detached worktree of the repository at `top`,
    /// with hooks off.
    ///
    /// # Errors
    ///
    /// The temporary directory stands inside `top`, the directory cannot be made, Git refuses
    /// the worktree, or the copy's `HEAD` or a file of it differs from `commit`; what was made
    /// by then is removed.
    pub(super) fn new(top: &'a Path, environ: &'a Environ, commit: &str) -> Result<Self, Fault> {
        let unmade = |why: &dyn std::fmt::Display| refusal(format!("no scratch copy: {why}"));
        let named = environ::get(environ, "TMPDIR").filter(|root| !root.is_empty());
        let root = named.map_or(Path::new("/tmp"), |root| Path::new(root));
        let root = realpath(root).map_err(|error| unmade(&error))?;
        if root.starts_with(realpath(top).map_err(|error| unmade(&error))?) {
            return Err(unmade(&"the temporary directory stands inside the tree"));
        }
        let scratch = make_temp_dir("verify-receipts-row-", &root).map_err(|e| unmade(&e))?;
        let listing = ["ls-tree", "-r", "-z", "--full-tree", commit].map(OsStr::new);
        let listed = git_read(top, environ, &listing)?.unwrap_or_default();
        let entries = named_entries(&listed).map_err(|_| unmade(&"a malformed tree record"))?;
        let copy = Self {
            top,
            environ,
            scratch,
            entries,
        };
        let tree = copy.tree();
        let place = tree
            .to_str()
            .ok_or_else(|| unmade(&"its path is no UTF-8"))?;
        let add = [
            "-c",
            "core.hooksPath=/dev/null",
            "worktree",
            "add",
            "--quiet",
            "--detach",
        ];
        git(top, environ, &[&add[..], &[place, commit]].concat())?;
        let head = git(&tree, environ, &["rev-parse", "HEAD"])?;
        match copy.differs(None)? {
            _ if head != commit => Err(unmade(&"its HEAD is not the judged commit")),
            Some(path) => Err(unmade(&format!("it differs from {commit} at {path}"))),
            None => Ok(copy),
        }
    }

    /// The copy's worktree.
    pub(super) fn tree(&self) -> PathBuf {
        self.scratch.join("tree")
    }

    /// The path of `name` in the scratch directory, beside the worktree.
    pub(super) fn beside(&self, name: &str) -> PathBuf {
        self.scratch.join(name)
    }

    /// `differs` is the first path at which the copy's worktree differs from the commit's
    /// entries, or `None`. With `changed`, a tree-relative path and bytes, the commit's regular
    /// file at that path is compared as those bytes, so `None` says that the copy differs from
    /// the commit in that one file alone.
    ///
    /// # Errors
    ///
    /// The commit names no regular file at the changed path, or a file of the copy cannot be
    /// read.
    pub(super) fn differs(&self, changed: Option<(&str, &[u8])>) -> Result<Option<Text>, Fault> {
        let mut entries = self.entries.clone();
        if let Some((path, bytes)) = changed {
            let regular = |mode: &Text| *mode == FILE || *mode == EXECUTABLE;
            let entry = entries.get_mut(&Text::from(path));
            let entry = entry.filter(|entry| regular(&entry.mode));
            let unnamed = || refusal(format!("the judged commit holds no regular file {path}"));
            let entry = entry.ok_or_else(unnamed)?;
            entry.id = Text::from(match entry.id.len() {
                40 => blob_id::<Sha1>(bytes),
                _ => blob_id::<Sha256>(bytes),
            });
        }
        Ok(tree_difference(&self.tree(), &entries)?)
    }

    /// `close` removes the worktree and the scratch directory. The second `--force` removes a
    /// locked worktree. Git drops a registration whose directory is gone, so a removal that
    /// failed while the directory stood runs once more behind it. The listing ends each record
    /// with a NUL, so a path with a line feed reads as one record.
    ///
    /// # Errors
    ///
    /// The worktree stays listed or the directory stays.
    pub(super) fn close(&self) -> Result<(), Fault> {
        let tree = self.tree();
        let place = tree.to_string_lossy();
        let remove = ["worktree", "remove", "--force", "--force", &place];
        let first = git(self.top, self.environ, &remove);
        let cleared = match fs::remove_dir_all(&self.scratch) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
        if first.is_err() {
            let _ = git(self.top, self.environ, &remove);
        }
        let listed = git(
            self.top,
            self.environ,
            &["worktree", "list", "--porcelain", "-z"],
        )?;
        if listed
            .split('\0')
            .any(|record| record == format!("worktree {place}"))
        {
            return Err(refusal(format!(
                "the scratch worktree {place} stays listed"
            )));
        }
        cleared.map_err(|error| Fault::system(&self.scratch, &error))
    }
}

impl Drop for Scratch<'_> {
    fn drop(&mut self) {
        if self.scratch.exists() {
            let _ = self.close();
        }
    }
}
