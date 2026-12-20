//! The scratch copy of the judged commit: a detached worktree of one commit in a new directory
//! outside the tree, its comparison with the entries the commit names, the one-line change of a
//! row's mutant, and the removal.
//!
//! Invariants: at its making, and at each comparison that a run makes of it, a copy stands
//! only where its `HEAD` is the judged commit and its files are the commit's, but for the one
//! line of a mutant. Between two comparisons the copy is its children's to write, and the
//! limits below say what a comparison does not show. Its removal leaves neither the scratch directory nor an entry of the tree's
//! worktree list behind, and a run that could not remove its copy ends as a refusal:
//! [`Scratch::within`] is the one way to a copy, and it removes the copy behind the work, but
//! for a copy in which a child of the run was not seen to stop: that copy stays, named by the
//! run's refusal, since a process may still write there. The
//! command installs the signal handlers ahead of its first copy, so SIGINT, SIGTERM and SIGHUP
//! are recorded and the run ends through the removal.
//!
//! Limits: a process that SIGKILL, another signal than those three or an abort ends leaves its
//! copy, the directory `verify-receipts-row-*` under the temporary directory with its entry in
//! the worktree list, and no later run clears it; `git worktree remove --force --force
//! <directory>/tree` and the directory's removal do. A signal that also reaches a Git child of
//! the run, as a terminal's interrupt does, ends the run as a refusal where that Git fails,
//! with the copy removed. A child runs as the leader of a session and of a group of its own;
//! the run awaits the leader and stops that group alone. A child that started a session of
//! its own is outside it: a grandchild still running ten seconds behind its SIGTERM loses its
//! supervisor and can outlive the copy. So is a process in another group of the child's own
//! session: the run does not stop it, so it can outlive the session's leader and write in
//! the copy while the copy is removed. A member of the child's own group that this process
//! may not signal is a third such process. The group's signal succeeds where the leader takes
//! it, so the stop reports no fault and the arm reads the child as ended: the copy is not
//! kept. Such a member can outlive the leader, run beside the run's later children, and write
//! in the copy and in the lane's evidence beside it while the copy is compared and while it is
//! removed. The supervisor asks that its caller may signal every member of the group, and
//! that a caller whose child can change its user id arranges the stop of such members; the
//! arm arranges none, and the copy's removal shows nothing of such a member. By the kernel's
//! rule, a sender without the capability to signal any process reaches a process whose real
//! user id or saved set-user-ID is the sender's real or effective user id: a member is out
//! of reach once both of those ids are another user's, and a program that takes only an
//! effective user id from its file keeps its caller's real user id and stays in reach.
//!
//! What a comparison does not show. A mutant's copy is held to the judged commit, but for the
//! mutant's one line, ahead of the first rerun and behind each rerun: a rerun's child that
//! changes tracked bytes or `HEAD` and restores them inside its own run is not detected. A
//! clean-tree run's copy is compared at its making and behind the lane's two steps, not
//! between them and not inside them. A change of a tracked file or of `HEAD` that stands at
//! that end is refused. A child of the lane (its script, a test of the suite, a process they
//! start) that changes tracked bytes or `HEAD` and restores them ahead of that comparison,
//! itself or through a later child, is not detected: the first step is one child that runs
//! the whole suite and the lane's later scripts, which the suite may write. A later child of
//! the lane can so have built or run on bytes other than the commit's, the evidence that the
//! receipt step reads can rest on such bytes, and the receipt is written all the same.

use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

use sha1::Sha1;

use super::contract::git_read;
use super::fault::Fault;
use super::pointer_sides::Tree;
use super::row_receipt::refusal;
use crate::environ::{self, Environ};
use crate::ownership::{foreign_toolchain_paths, real_uid};
use crate::paths::realpath;
use crate::red_green::tree::{EXECUTABLE, Entries, FILE, blob_id, named_entries, tree_difference};
use crate::temp_dir::make_temp_dir;
use crate::text::Text;

/// `git` is the standard output of `git -C <top> <words>` in `environ` as text, less the white
/// space at its end, and a refusal that names the words where Git exits other than 0. Git is
/// asked to quote each path it prints, whatever the configuration says of that: a status or
/// an index probe then prints a name of any bytes, a tab or a byte that is no UTF-8 among
/// them, as text.
pub(super) fn git(top: &Path, environ: &Environ, words: &[&str]) -> Result<String, Fault> {
    let failed = || refusal(format!("git {} failed", words.join(" ")));
    let quoted = ["-c", "core.quotePath=true"].into_iter();
    let words: Vec<&OsStr> = quoted
        .chain(words.iter().copied())
        .map(OsStr::new)
        .collect();
    let printed = git_read(top, environ, &words)?.ok_or_else(failed)?;
    let printed = String::from_utf8(printed).map_err(|_| failed())?;
    Ok(printed.trim_end().to_owned())
}

/// `git_path` is the directory that `git -C <top> rev-parse <directory>` prints, as Git names
/// it: the printed bytes less the one line feed at their end, so that a directory whose name
/// ends with white space, or is no UTF-8, keeps its name.
pub(super) fn git_path(top: &Path, environ: &Environ, directory: &str) -> Result<PathBuf, Fault> {
    let words = ["rev-parse", directory].map(OsStr::new);
    let failed = || refusal(format!("git rev-parse {directory} failed"));
    let mut printed = git_read(top, environ, &words)?.ok_or_else(failed)?;
    if printed.pop() != Some(b'\n') || printed.is_empty() {
        return Err(failed());
    }
    Ok(PathBuf::from(OsString::from_vec(printed)))
}

/// `closing` is the end of a run in a scratch copy behind the copy's removal: the run's own
/// where the removal passed, and a refusal where it failed, which names both where both
/// failed.
pub(super) fn closing<T>(ran: Result<T, Fault>, closed: Result<(), Fault>) -> Result<T, Fault> {
    match (ran, closed) {
        (ran, Ok(())) => ran,
        (Ok(_), Err(left)) => Err(left),
        (Err(fault), Err(left)) => Err(refusal(format!("{}; {}", fault.reason(), left.reason()))),
    }
}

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

/// The refusal of a copy that does not stand.
fn unmade(why: &dyn std::fmt::Display) -> Fault {
    refusal(format!("no scratch copy: {why}"))
}

/// A run's scratch directory with the worktree `tree` in it, and the judged commit the
/// worktree was added at.
/// This `Scratch` stays apart from the tools crate's checked helper: that helper is code of
/// the crate's `tools` test executable, and this type is library code of the receipt verifier,
/// which cannot use a test target's module.
pub(super) struct Scratch<'a> {
    top: &'a Path,
    environ: &'a Environ,
    scratch: PathBuf,
    commit: String,
    entries: Entries,
    open: bool,
    /// Whether the copy stays behind the run: set by [`Scratch::kept`] alone.
    keep: Cell<bool>,
}

impl<'a> Scratch<'a> {
    /// `within` makes a scratch copy of `commit`, runs `work` on it and removes the copy: the
    /// end of `work` where the removal passed, and a refusal where it failed, which names both
    /// where both failed. A panic of `work` removes what it can. A copy that `work` marked
    /// through [`Scratch::kept`] is not removed, and the run ends with the error of `work`,
    /// which names the copy.
    ///
    /// # Errors
    ///
    /// The refusals of [`Scratch::new`], the error of `work`, and a copy that stays.
    pub(super) fn within<T>(
        top: &'a Path,
        environ: &'a Environ,
        commit: &str,
        work: impl FnOnce(&Self) -> Result<T, Fault>,
    ) -> Result<T, Fault> {
        let copy = Self::new(top, environ, commit)?;
        closing(work(&copy), copy.close())
    }

    /// `new` makes a directory under the temporary directory `environ` names, `/tmp` where it
    /// names none, and adds `commit` there as a detached worktree of the repository at `top`,
    /// with hooks off. The temporary directory is one that the caller alone controls, by the
    /// rule the tool's other worktree runners hold their roots to: a build in the copy reads
    /// the Cargo and rustup configuration of each directory above it, the lane's home
    /// directory stands there, and the removal goes by the copy's name.
    ///
    /// # Errors
    ///
    /// The temporary directory stands inside `top`, another user owns or can write it, a
    /// directory above it or a Cargo or rustup configuration entry there, which holds for a
    /// plain `/tmp`, Git lists no tree of `commit`, the
    /// directory cannot be made, Git refuses the worktree, or the copy's `HEAD` or a file of it
    /// differs from `commit`. What was made by then is removed, and the refusal names a removal
    /// that failed.
    fn new(top: &'a Path, environ: &'a Environ, commit: &str) -> Result<Self, Fault> {
        let named = environ::get(environ, "TMPDIR").filter(|root| !root.is_empty());
        let root = named.map_or(Path::new("/tmp"), |root| Path::new(root));
        let root = realpath(root).map_err(|error| unmade(&error))?;
        if root.starts_with(realpath(top).map_err(|error| unmade(&error))?) {
            return Err(unmade(&"the temporary directory stands inside the tree"));
        }
        let foreign = foreign_toolchain_paths(&root).map_err(|error| unmade(&error))?;
        if let Some(entry) = foreign.first() {
            let entry = entry.display();
            return Err(unmade(&format!(
                "another user owns or can write {entry}, and so can configure Cargo or rustup in the copy or put another directory in the copy's place; set TMPDIR to a directory only you control"
            )));
        }
        let listing = ["ls-tree", "-r", "-z", "--full-tree", commit].map(OsStr::new);
        let listed = git_read(top, environ, &listing)?;
        let listed = listed.ok_or_else(|| unmade(&format!("git lists no tree of {commit}")))?;
        let entries = named_entries(&listed).map_err(|_| unmade(&"a malformed tree record"))?;
        let scratch = make_temp_dir("verify-receipts-row-", &root).map_err(|e| unmade(&e))?;
        let copy = Self {
            top,
            environ,
            scratch,
            commit: commit.to_owned(),
            entries,
            open: true,
            keep: Cell::new(false),
        };
        match copy.added(commit) {
            Ok(()) => Ok(copy),
            Err(fault) => closing(Err(fault), copy.close()),
        }
    }

    /// `added` adds `commit` as the copy's worktree and holds its `HEAD` and its files to the
    /// commit.
    fn added(&self, commit: &str) -> Result<(), Fault> {
        let tree = self.tree();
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
        git(
            self.top,
            self.environ,
            &[&add[..], &[place, commit]].concat(),
        )?;
        let head = git(&tree, self.environ, &["rev-parse", "HEAD"])?;
        match self.differs(None)? {
            _ if head != commit => Err(unmade(&"its HEAD is not the judged commit")),
            Some(path) => Err(unmade(&format!("it differs from {commit} at {path}"))),
            None => Ok(()),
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

    /// `fresh` makes the directory `name` beside the worktree, with
    /// no access for another user whatever the caller's umask gives a new directory: a home or
    /// a temporary directory that a group can write is one a lane's own checks refuse. It
    /// takes no entry that stands at the name, so a lane's home is one the recipe made.
    ///
    /// # Errors
    ///
    /// An entry stands at the name, or the directory cannot be made.
    pub(super) fn fresh(&self, name: &str) -> Result<PathBuf, Fault> {
        let path = self.beside(name);
        let made = fs::DirBuilder::new().mode(0o700).create(&path);
        made.map_err(|error| Fault::system(&path, &error))?;
        Ok(path)
    }

    /// `made` is the directory `name` beside the worktree, made by [`Scratch::fresh`] where no
    /// entry stands there. An entry that stands is taken only where it reads, with no link
    /// followed, as a directory that the caller owns with no access for another user: a child
    /// of the copy can leave a link or another entry at the name, which the next child would
    /// take as its temporary directory.
    ///
    /// # Errors
    ///
    /// The directory cannot be made, or the entry that stands at the name cannot be read or is
    /// no such directory.
    pub(super) fn made(&self, name: &str) -> Result<PathBuf, Fault> {
        let path = self.beside(name);
        let found = match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return self.fresh(name),
            found => found.map_err(|error| Fault::system(&path, &error))?,
        };
        match found.is_dir() && found.uid() == real_uid() && found.mode() & 0o077 == 0 {
            true => Ok(path),
            false => Err(refusal(format!(
                "the entry {name} of the scratch copy is no directory of the caller's alone: a child of the copy left it there, and no later child takes it"
            ))),
        }
    }

    /// `held` holds the copy's `HEAD` to the judged commit behind a child's run in the copy.
    /// The comparison of the copy's files reads no `HEAD`, so a child that moved it, with the
    /// files as they stood, leaves a copy that is none of the one commit a receipt names.
    ///
    /// # Errors
    ///
    /// Git cannot read the copy's `HEAD`, or it names another commit than the judged one.
    pub(super) fn held(&self) -> Result<(), Fault> {
        let head = git(&self.tree(), self.environ, &["rev-parse", "HEAD"])?;
        match head == self.commit {
            true => Ok(()),
            false => Err(refusal(format!(
                "the scratch copy's HEAD names {head} behind a child's run in it, not the judged commit {}",
                self.commit
            ))),
        }
    }

    /// `entire` holds the copy's worktree to each entry of the judged commit behind a lane's
    /// own run in it, by the pointer rule's comparison of a file's bytes, kind and execute
    /// bit ([`super::pointer_sides::Side::departs`]). A lane leaves its build in the worktree,
    /// so a file that the commit does not name is passed over; a tracked file that a child
    /// rewrote, a registry among them, is one the receipt step would read under the judged
    /// commit's name.
    ///
    /// # Errors
    ///
    /// A file of the copy is not held as the commit lists it, or cannot be compared, or the
    /// commit lists an entry that the comparison does not read, a submodule's among them.
    pub(super) fn entire(&self) -> Result<(), Fault> {
        let tree = self.tree();
        match Tree::new(&tree, self.environ).at(&self.commit).departs()? {
            None => Ok(()),
            Some((file, Some(unread))) => Err(refusal(format!(
                "the judged commit lists {file}, which {unread}: the command has not compared the entry with the scratch copy, behind a child's run in it"
            ))),
            Some((file, None)) => Err(refusal(format!(
                "the scratch copy holds {file} otherwise than the judged commit lists it, behind a child's run in it"
            ))),
        }
    }

    /// `kept` marks the copy as one that stays behind the run and returns the refusal that
    /// ends the run: `child`, a child of the run in the copy, was not seen to stop, for `why`,
    /// so a process may still write in the copy, and a removal under it would take the files
    /// from a live writer. The refusal names the directory and how to clear it.
    pub(super) fn kept(&self, child: &str, why: &dyn std::fmt::Display) -> Fault {
        self.keep.set(true);
        let scratch = self.scratch.display();
        refusal(format!(
            "{child} was not seen to stop: {why}; the scratch copy {scratch} is kept, since a process may still write there: once none is left, clear it with `git worktree remove --force --force {scratch}/tree` and the directory's removal"
        ))
    }

    /// `differs` is the first path at which the copy's worktree differs from the commit's
    /// entries, or `None`. With `changed`, a tree-relative path and bytes, the commit's regular
    /// file at that path is compared as those bytes, so `None` says that the copy differs from
    /// the commit in that one file alone. The judged commit is one of 40 digits, so a blob's
    /// id is its SHA-1.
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
            entry.id = Text::from(blob_id::<Sha1>(bytes));
        }
        Ok(tree_difference(&self.tree(), &entries)?)
    }

    /// `close` removes the worktree and the scratch directory, and ends the copy: a copy that
    /// could not be removed is not removed again at its drop. A copy that [`Scratch::kept`]
    /// marked stays as it stands.
    ///
    /// # Errors
    ///
    /// The worktree stays listed or the directory stays.
    fn close(mut self) -> Result<(), Fault> {
        self.open = false;
        if self.keep.get() {
            return Ok(());
        }
        self.removed()
    }

    /// The removal. The second `--force` removes a locked worktree. Git drops a registration
    /// whose directory is gone, so a removal that failed while the directory stood runs once
    /// more behind it. The listing ends each record with a NUL, so a path with a line feed
    /// reads as one record.
    fn removed(&self) -> Result<(), Fault> {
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
        if self.open && !self.keep.get() {
            let _ = self.removed();
        }
    }
}
