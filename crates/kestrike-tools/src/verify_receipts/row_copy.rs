//! The scratch copy of the judged commit: a detached worktree of one commit in a new directory
//! outside the tree, its comparison with the entries the commit names, the one-line change of a
//! row's mutant, and the removal; and the check of the one temporary directory under which a
//! run makes its copies and stages the files of the admission's census, by [`temporary`].
//!
//! Invariants: at its making, and at each comparison that a run makes of it, a copy stands
//! only where its `HEAD` is the judged commit and its files are the commit's, but for the one
//! line of a mutant. Between two comparisons the copy is its children's to write, and the
//! limits below say what a comparison does not show. Its removal leaves neither the scratch
//! directory nor an entry of the tree's worktree list behind, and a run that could not remove
//! its copy ends as a refusal: [`Scratch::within`] is the one way to a copy, and it removes the
//! copy behind the work, but for a copy in which a child of the run was not seen to stop: that
//! copy stays, named by the run's refusal, since a process may still write there. So does a
//! copy that [`strayed`] stops at: one that holds a directory of another file system than its
//! own, one at whose name or at whose worktree's another entry stands than the directory that
//! was made there, and one that cannot be read to tell, and in the same three ways one for
//! whose worktree the directory that Git keeps in the repository's own does not stand as it was
//! made, or is joined to it no more. A run asks behind the add, ahead of the copy's first use, behind
//! each of its children,
//! by [`Scratch::stands`], and ahead of the removal's first step, by [`removal`], and removes
//! nothing there. The command installs the signal handlers ahead of its first copy, so SIGINT,
//! SIGTERM and SIGHUP are recorded and the run ends through the removal.
//!
//! Limits: a process that SIGKILL, another signal than those three or an abort ends leaves its
//! copy, the directory `verify-receipts-row-*` under the temporary directory with its entry in
//! the worktree list, and no later run clears it; `git worktree remove --force --force
//! <directory>/tree` and the directory's removal do. A signal that also reaches a Git child of
//! a copy, as a terminal's interrupt does, ends the run as a refusal where that Git fails,
//! with the copy removed. The closing comparison of the checkout is the command's own, behind
//! every copy: a Git child of it that fails behind a recorded signal ends the run as
//! incomplete. A child runs as the leader of a session and of a group of its own;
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
//! What the removal's question does not see stands at the module of [`strayed`]: the
//! removal takes the files of a file system that is mounted behind that question, and of a bind
//! mount of the copy's own one, and goes by a name that a process named above moves behind it.
//! What a child moved below the copy from elsewhere on its file system goes with the copy, and
//! the lane's receipt replaces one that a child left in the evidence directory.
//!
//! What a comparison does not show. A mutant's copy is held to the judged commit, but for the
//! mutant's one line, ahead of the first rerun and behind each rerun: a rerun's child that
//! changes tracked bytes or `HEAD` and restores them inside its own run is not detected. The copy
//! in which a plan reads a target's place is compared behind that reading. A
//! clean-tree run's copy is compared at its making and behind the lane's two steps, not
//! between them and not inside them, and the Loom lane's once more behind its last reading of the
//! Cargo configuration, which follows those steps. A change of a tracked file or of `HEAD` that stands at
//! that end is refused. A child of the lane (its script, a test of the suite, a process they
//! start) that changes tracked bytes or `HEAD` and restores them ahead of that comparison,
//! itself or through a later child, is not detected: the first step is one child that runs
//! the whole suite and the lane's later scripts, which the suite may write. A later child of
//! the lane can so have built or run on bytes other than the commit's, the evidence that the
//! receipt step reads can rest on such bytes, and the receipt is written all the same.
//!
//! Links. A copy and each comparison hold a link of the commit by its own text, its target,
//! and never by what the link leads to, so a link whose target leaves the commit leads a child
//! of the copy, the lane's script, its build or a test among them, to bytes that the caller's
//! file system supplies. A copy is therefore made only of a commit each of whose links has a
//! target that, resolved part by part from the link's own directory through directories of
//! the commit alone, is a regular file or a directory of that commit, by [`strays`]; the
//! command holds a run on a stored lane run, which may make no copy, to the same rule, by
//! [`tethered`]. The rule reads the commit's tree and no file system: a child that replaces a
//! directory on a link's way in its copy, or the link itself, and restores it ahead of a
//! comparison still reads other bytes through it, as the paragraph above states of any
//! tracked bytes.

use std::cell::Cell;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha1::Sha1;

use super::contract::git_read;
use super::fault::Fault;
use super::pointer_sides::{Departure, Stands, departure};
use super::row_receipt::refusal;
use crate::environ::{self, Environ};
use crate::json::Object;
use crate::ownership::{foreign_toolchain_paths, real_uid};
use crate::paths::realpath;
use crate::red_green::tree::{
    EXECUTABLE, Entries, FILE, LINK, blob_id, named_entries, tree_difference,
};
use crate::temp_dir::make_temp_dir;
use crate::text::Text;
use crate::tools::cargo_config::{Unread, merged};
use crate::tools::pre_push_checks::{Made, Stray, Worktree, scratch_refusal, strayed};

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

/// `listed` is the entries that the tree of `commit` names, each file, link and submodule's
/// entry by its path, from Git's recursive listing; the inner error says why there are none.
fn listed(top: &Path, environ: &Environ, commit: &str) -> Result<Result<Entries, String>, Fault> {
    let listing = ["ls-tree", "-r", "-z", "--full-tree", commit].map(OsStr::new);
    let Some(listed) = git_read(top, environ, &listing)? else {
        return Ok(Err(format!("git lists no tree of {commit}")));
    };
    Ok(named_entries(&listed).map_err(|_| "a malformed tree record".to_owned()))
}

/// How a link's target that the commit does not hold is named.
const UNHELD: &str = "a path that it does not hold as a regular file or a directory";

/// `outside` says how `target`, the target of the link at `link`, leads or can lead outside the
/// commit whose regular files are `files` and whose directories are `directories`, each by its
/// path's bytes, in the words that follow "a link to"; `None` for a target that names a
/// regular file or a directory of the commit, the top among them. The target is resolved from
/// the link's own directory, part by part: an empty part and `.` stand for the directory
/// reached, `..` for the one above it, and a part that more parts follow is passed only as a
/// directory of the commit. A link, a file, a submodule's entry or nothing on the way is
/// therefore refused, so the path that these parts name is the one that the system resolves
/// in a copy of the commit, where no link stands on it. A target that is empty, absolute or
/// that passes above the top is refused by that, whatever stands there.
pub(super) fn outside(
    link: &[u8],
    target: &[u8],
    files: &HashSet<Vec<u8>>,
    directories: &HashSet<Vec<u8>>,
) -> Option<&'static str> {
    if target.first() == Some(&b'/') {
        return Some("an absolute path");
    }
    let mut reached: Vec<&[u8]> = link.split(|&byte| byte == b'/').collect();
    reached.pop();
    let mut parts = target.split(|&byte| byte == b'/').peekable();
    while let Some(part) = parts.next() {
        match part {
            b"" | b"." => continue,
            b".." => {
                if reached.pop().is_none() {
                    return Some("a path that leaves the tree");
                }
            }
            name => reached.push(name),
        }
        let passed = reached.is_empty() || directories.contains(&reached.join(&b'/'));
        if parts.peek().is_some() && !passed {
            return Some(UNHELD);
        }
    }
    let named = reached.join(&b'/');
    let held = reached.is_empty() || files.contains(&named) || directories.contains(&named);
    (target.is_empty() || !held).then_some(UNHELD)
}

/// `strays` names the first link among `entries`, the entries of the judged commit's tree,
/// whose target leads or can lead outside that commit, as the sentence of a refusal, and
/// `None` where the commit lists no such link. A link's target is the text of its blob, which
/// Git prints, and is judged by [`outside`] against the commit's own entries: the working
/// tree and the copy are not read, so the answer is the same for every copy of the commit.
/// The caller has held each link of the commit to a link of the checkout, so a blob read here
/// holds no more bytes than a link's target.
///
/// What passes is a link to a regular file or a directory of the commit, by a relative path
/// through directories of the commit; a child reads the commit's own bytes through it. What
/// is refused beside a target outside the commit: a link to another link, whatever that one
/// leads to, a link to a submodule's entry, and a link to a path that the commit does not
/// hold, a dangling one among them.
///
/// # Errors
///
/// Git cannot print a link's blob.
fn strays(top: &Path, environ: &Environ, entries: &Entries) -> Result<Option<String>, Fault> {
    let bytes = |name: &Text| {
        let name = name.to_os();
        let name = name.expect("a path that the listing decoded encodes back to its bytes");
        name.into_vec()
    };
    if !entries.values().any(|entry| entry.mode == LINK) {
        return Ok(None);
    }
    let (mut files, mut directories) = (HashSet::new(), HashSet::new());
    for (name, entry) in entries {
        let name = bytes(name);
        let ends = name.iter().enumerate().filter(|(_, byte)| **byte == b'/');
        directories.extend(ends.map(|(end, _)| name[..end].to_vec()));
        if entry.mode == FILE || entry.mode == EXECUTABLE {
            files.insert(name);
        }
    }
    let shown = |name: &[u8]| name.escape_ascii().to_string();
    for (link, entry) in entries.iter().filter(|(_, entry)| entry.mode == LINK) {
        let link = bytes(link);
        let unprinted = || refusal(format!("git prints no target of the link {}", shown(&link)));
        let id = entry.id.to_os().ok_or_else(unprinted)?;
        let printing = [OsStr::new("cat-file"), OsStr::new("blob"), id.as_os_str()];
        let target = git_read(top, environ, &printing)?.ok_or_else(unprinted)?;
        if let Some(how) = outside(&link, &target, &files, &directories) {
            return Ok(Some(format!(
                "the judged commit lists a link to {how}, {} to {}: a copy and each comparison hold a link by its own text and not by what it leads to, so a child that reads through the link would read bytes that the commit does not hold",
                shown(&link),
                shown(&target)
            )));
        }
    }
    Ok(None)
}

/// `tethered` refuses a commit that lists a link whose target leads or can lead outside the
/// commit, by [`strays`] over the commit's own listing: the rule to which
/// [`Scratch::within`] holds each commit it copies, for a run that may make no copy.
///
/// # Errors
///
/// Git lists no tree of `commit` or cannot print a link's blob, or the commit lists such a
/// link, which the refusal names with its target.
pub(super) fn tethered(top: &Path, environ: &Environ, commit: &str) -> Result<(), Fault> {
    let entries = listed(top, environ, commit)?.map_err(refusal)?;
    match strays(top, environ, &entries)? {
        None => Ok(()),
        Some(stray) => Err(refusal(stray)),
    }
}

/// The directory under which a run makes its own files where its environment names none.
const SHARED_ROOT: &str = "/tmp";

/// `named_root` is the temporary directory that `environ` names: its `TMPDIR`, and
/// [`SHARED_ROOT`] where it holds none or an empty one.
fn named_root(environ: &Environ) -> &Path {
    let named = environ::get(environ, "TMPDIR").filter(|root| !root.is_empty());
    named.map_or(Path::new(SHARED_ROOT), |root| Path::new(root))
}

/// `temporary` is the one directory under which a run makes its own files, resolved and
/// absolute: the two files that the admission's census stages on every run, a run on a stored
/// lane run that makes no copy among them, and each scratch copy. `environ` names it, by
/// [`named_root`], as a scratch copy reads it, and `process` is the temporary directory of
/// the process, as the standard library reads it, under which a census that is given no
/// other root stages. The tool's executable takes the command's environment from its
/// process, so the two are one directory there; a caller of the library gives the command an
/// environment of its own. The command hands the directory returned here to both writers,
/// so neither makes a file under a directory that this function did not check. An empty
/// `process`, which the standard library gives a process whose `TMPDIR` is set and empty,
/// is read as [`SHARED_ROOT`], as [`named_root`] reads an empty `TMPDIR`, so the two sides
/// of such a caller name one directory.
///
/// The directory's name is one that no other user can replace, by [`scratch_refusal`], the
/// reader to which the pre-push checks hold the parent of their worktrees and the controlled
/// native build the parent of its scratch directory: the real user or root owns the directory
/// and each directory in which its path looks a name up, from the root down and through the
/// links on the way, and none of them gives its group or others write access without the
/// sticky bit. In another directory a user who can write there can rename an entry: the
/// census's own directory is open to its owner alone, which protects its files and not its
/// name. A directory that others can write with the sticky bit, as a plain `/tmp` that root
/// owns, passes, since an entry there is renamed by its owner alone. The reader's refusals
/// are its own: a link on the way that another user owns or that stands on procfs, a mount it
/// cannot read, an owner that the process's user namespace does not tell from another
/// account, and a path that names no directory. It also ends where the pre-push checks' own
/// record holds a signal, which no run of the row command sets. [`Scratch::new`] holds
/// the root of a worktree to the stronger rule of a directory that the caller alone
/// controls.
///
/// The directories are read once, here: one that an owner of the way, the caller or root,
/// changes behind this reading is not seen.
///
/// # Errors
///
/// The two directories resolve to different ones; the directory stands inside one of
/// `closed`, the checkout's top, its Git directories and the stored evidence; or
/// [`scratch_refusal`] refuses the directory, whose sentence the refusal carries behind the
/// directory's name.
pub(super) fn temporary(
    environ: &Environ,
    process: &Path,
    closed: &[PathBuf],
) -> Result<PathBuf, Fault> {
    let named = named_root(environ);
    let process = match process.as_os_str().is_empty() {
        true => Path::new(SHARED_ROOT),
        false => process,
    };
    let resolved = |path: &Path| realpath(path).map_err(|error| Fault::system(path, &error));
    let root = resolved(named)?;
    if resolved(process)? != root {
        return Err(refusal(format!(
            "the command's environment names the temporary directory {}, and its process {}: the command makes its own files under the one directory that both name; give the command the TMPDIR of its process",
            named.display(),
            process.display()
        )));
    }
    for inside in closed {
        let inside = resolved(inside)?;
        if root.starts_with(&inside) {
            return Err(refusal(format!(
                "the temporary directory {} stands inside {}: the command makes its own files outside the tree, its Git directories and the lane's evidence; set TMPDIR to a directory outside them",
                named.display(),
                inside.display()
            )));
        }
    }
    if let Some(sentence) = scratch_refusal(Some(root.clone().into_os_string()), "run") {
        return Err(refusal(format!(
            "the temporary directory {}: {sentence}",
            named.display()
        )));
    }
    Ok(root)
}

/// A run's scratch directory with the worktree `tree` in it, and the judged commit the
/// worktree was added at.
/// This `Scratch` stays apart from the tools crate's checked helper: that helper is code of
/// the crate's `tools` test executable, and this type is library code of the receipt verifier,
/// which cannot use a test target's module.
pub(super) struct Scratch<'a> {
    top: &'a Path,
    environ: &'a Environ,
    /// The scratch directory and the worktree's directory in it, each as it was made.
    scratch: Made,
    worktree: Worktree,
    commit: String,
    entries: Entries,
    open: bool,
    /// Whether the copy stays behind the run: set by [`Scratch::stays`] and [`Scratch::stands`].
    keep: Cell<bool>,
}

impl<'a> Scratch<'a> {
    /// `within` makes a scratch copy of `commit`, runs `work` on it and removes the copy: the
    /// end of `work` where the removal passed, and a refusal where it failed, which names both
    /// where both failed. A panic of `work` removes what it can. A copy that `work` marked
    /// through [`Scratch::stays`] or [`Scratch::stands`] is not removed, and the run ends with
    /// the error of `work`, which names the copy.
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

    /// `new` makes a directory under the temporary directory `environ` names, by
    /// [`named_root`], with the worktree's directory in it, and adds `commit` there as a detached worktree of the repository at `top`,
    /// with hooks off. The command names there the directory that [`temporary`] returned, so a
    /// copy stands under the root that the run checked ahead of its first file: a directory
    /// that is not its own resolution is refused, and no other is taken in its place. The temporary directory is one that the caller alone controls, by the
    /// rule the tool's other worktree runners hold their roots to: a build in the copy reads
    /// the Cargo and rustup configuration of each directory above it, the lane's home
    /// directory stands there, and the removal goes by the copy's name.
    ///
    /// # Errors
    ///
    /// The temporary directory is named by a path that is not its own resolution, is no UTF-8 or
    /// holds a control character, stands inside `top`, another user owns or can write it, a
    /// directory above it or a Cargo or rustup configuration entry there, which holds for a
    /// plain `/tmp`, Git lists no tree of `commit`, the commit lists a link whose target leads
    /// or can lead outside it, by [`strays`], the
    /// directory cannot be made, Git refuses the worktree, or the copy's `HEAD` or a file of it
    /// differs from `commit`. What was made by then is removed, and the refusal names a removal
    /// that failed.
    fn new(top: &'a Path, environ: &'a Environ, commit: &str) -> Result<Self, Fault> {
        let named = named_root(environ);
        let root = realpath(named).map_err(|error| unmade(&error))?;
        if root != named {
            return Err(unmade(&format!(
                "the temporary directory {} is not the directory it resolves to, {}: a copy stands under the directory that the run checked, by the name it resolved to",
                named.display(),
                root.display()
            )));
        }
        if root
            .to_str()
            .is_none_or(|root| root.contains(char::is_control))
        {
            return Err(unmade(
                &"the path of the temporary directory is no UTF-8 or holds a control character, so no line of the run could name a copy there; set TMPDIR to another directory",
            ));
        }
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
        let entries = listed(top, environ, commit)?.map_err(|why| unmade(&why))?;
        // A link is copied and compared by its own text. One that leads outside the commit is
        // refused here, ahead of the directory's making and of every child of the copy.
        if let Some(stray) = strays(top, environ, &entries)? {
            return Err(unmade(&stray));
        }
        let scratch = make_temp_dir("verify-receipts-row-", &root).map_err(|e| unmade(&e))?;
        let [scratch, worktree] = directories(scratch)?;
        let copy = Self {
            top,
            environ,
            scratch,
            worktree: Worktree::new(worktree),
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

    /// `added` adds `commit` as the copy's worktree, reads the directory that Git keeps for it,
    /// by [`Worktree::registered`], asks whether the copy stands as it was made, by
    /// [`Scratch::stands`], and holds its `HEAD` and its files to the commit. The question comes ahead
    /// of the copy's first use: a program that Git starts for the checkout, as a filter of the
    /// caller's configuration, runs during the add. The add turns `core.sparseCheckout` off: Git
    /// gives a new worktree the sparse patterns of the one that it is added from, and a copy
    /// holds each file that the commit lists.
    fn added(&self, commit: &str) -> Result<(), Fault> {
        let tree = self.tree();
        let place = tree
            .to_str()
            .ok_or_else(|| unmade(&"its path is no UTF-8"))?;
        let add = [
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.sparseCheckout=false",
            "worktree",
            "add",
            "--quiet",
            "--detach",
            place,
            commit,
        ];
        // What Git printed is not read: an add that passed has registered the worktree.
        let failed = || refusal(format!("git {} failed", add.join(" ")));
        git_read(self.top, self.environ, &add.map(OsStr::new))?.ok_or_else(failed)?;
        self.worktree.registered()?;
        self.stands()?;
        let head = git(&tree, self.environ, &["rev-parse", "HEAD"])?;
        match self.differs(None)? {
            _ if head != commit => Err(unmade(&"its HEAD is not the judged commit")),
            Some(path) => Err(unmade(&format!("it differs from {commit} at {path}"))),
            None => Ok(()),
        }
    }

    /// The copy's worktree.
    pub(super) fn tree(&self) -> PathBuf {
        self.worktree.tree.path.clone()
    }

    /// The path of `name` in the scratch directory, beside the worktree.
    pub(super) fn beside(&self, name: &str) -> PathBuf {
        self.scratch.path.join(name)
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
    /// take as its temporary directory, or the next child of a mutant run as its home or build
    /// directory, and write below it outside the copy.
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

    /// `stands` asks behind a child's run in the copy what the removal asks, by [`strayed`]:
    /// whether the scratch directory and the worktree's still stand at their names and hold no
    /// directory of another file system. A child can move either directory and leave a link at
    /// its name to another worktree of the commit: every comparison of the copy passes through
    /// that link, and a later write by the name goes outside the copy, as one below a mount
    /// goes into the file system that is mounted there. A copy whose names lead nowhere does not
    /// stand either, since every later step needs it. The run asks as well behind a child that it
    /// starts otherwise than as a child of the arm, the reading of the Cargo configuration, and
    /// ahead of the lane's receipt, which it writes itself. A copy that does not stand is kept.
    ///
    /// # Errors
    ///
    /// The refusal of [`unstrayed`], which names the copy.
    pub(super) fn stands(&self) -> Result<(), Fault> {
        unstrayed(&self.scratch, &self.worktree, true).inspect_err(|_| self.keep.set(true))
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
            false => Err(self.elsewhere(&head)),
        }
    }

    /// The refusal of a copy whose `HEAD` names `head`.
    fn elsewhere(&self, head: &str) -> Fault {
        refusal(format!(
            "the scratch copy's HEAD names {head} behind a child's run in it, not the judged commit {}",
            self.commit
        ))
    }

    /// `unchanged` holds the copy to the judged commit, its `HEAD` and each entry that the commit
    /// lists, by [`departure`]: a file's bytes, its kind and its execute bit. It is asked behind the
    /// last child of the copy ahead of what the run takes from the copy as the commit's: the
    /// evidence that a receipt step judges, or a target's place. A lane leaves its build in the
    /// worktree, so a file that the commit does not name is passed over; a tracked file that a child
    /// rewrote, a registry among them, is one the receipt step would read under the judged
    /// commit's name.
    ///
    /// # Errors
    ///
    /// The copy's `HEAD` names another commit or cannot be read; a file of the copy is not held as
    /// the commit lists it, or cannot be compared; or the
    /// commit lists an entry that the comparison does not read, a submodule's among them.
    pub(super) fn unchanged(&self) -> Result<(), Fault> {
        match departure(&self.tree(), self.environ, &self.commit, Stands::Stored)? {
            None => Ok(()),
            Some(Departure::Head(head)) => Err(self.elsewhere(&head)),
            Some(Departure::Unread(file, unread)) => Err(refusal(format!(
                "the judged commit lists {file}, which {unread}: the command has not compared the entry with the scratch copy, behind a child's run in it"
            ))),
            Some(Departure::Entry(file)) => Err(refusal(format!(
                "the scratch copy holds {file} otherwise than the judged commit lists it, behind a child's run in it"
            ))),
        }
    }

    /// `kept` marks the copy as one that stays behind the run and returns the refusal that
    /// ends the run: `child`, a child of the run in the copy, was not seen to stop, for `why`,
    /// so a process may still write in the copy, and a removal under it would take the files
    /// from a live writer. The refusal names the directory and how to clear it.
    pub(super) fn kept(&self, child: &str, why: &dyn std::fmt::Display) -> Fault {
        refusal(format!(
            "{child} was not seen to stop: {why}; {}",
            self.stays()
        ))
    }

    /// `stays` marks the copy as one that stays behind the run, since a process may still write
    /// there, and gives the words of a refusal that say so and how the copy is cleared.
    pub(super) fn stays(&self) -> String {
        self.keep.set(true);
        let scratch = &self.scratch.path;
        let (scratch, cleared) = (scratch.display(), clearing(scratch));
        format!(
            "the scratch copy {scratch} is kept, since a process may still write there: {cleared}"
        )
    }

    /// `config` is the Cargo configuration in effect at the worktree's top, read by [`merged`]
    /// under `environ`, within `limit`, by the toolchain that `STABLE` names there or by the
    /// caller's own Cargo. `at` opens the sentence of a refusal, and `ruled` ends it: what a
    /// configuration that was not read leaves open.
    ///
    /// # Errors
    ///
    /// The reading gave no table: behind [`Unread::Running`] the copy stays, by
    /// [`Scratch::stays`], and behind [`Unread::Ended`] it is removed as behind any refusal. Or
    /// the copy does not stand behind that Cargo, by [`Scratch::stands`].
    pub(super) fn config(
        &self,
        environ: &Environ,
        limit: Duration,
        at: &str,
        ruled: &str,
    ) -> Result<Object, Fault> {
        let stable = environ::get(environ, "STABLE").map(OsString::as_os_str);
        let read = merged(environ, self.tree().as_os_str(), stable, limit);
        let config = read.map_err(|unread| {
            let stays = match unread {
                Unread::Running(_) => format!("; {}", self.stays()),
                Unread::Ended(_) => String::new(),
            };
            let why = String::from(unread);
            refusal(format!(
                "{at}: the Cargo configuration in effect for the scratch copy cannot be read, so {ruled}: {why}{stays}"
            ))
        })?;
        self.stands()?;
        Ok(config)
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
    /// could not be removed is not removed again at its drop. A copy that [`Scratch::stays`] or
    /// [`Scratch::stands`] marked stays as it stands.
    ///
    /// # Errors
    ///
    /// The worktree stays listed or the directory stays, or [`removal`] refuses the copy for an
    /// entry that it did not make there or could not read, with nothing removed.
    fn close(mut self) -> Result<(), Fault> {
        self.open = false;
        if self.keep.get() {
            return Ok(());
        }
        self.removed()
    }

    /// The removal of the copy, by [`removal`] with its two directories as they were made.
    fn removed(&self) -> Result<(), Fault> {
        removal(self.top, self.environ, &self.scratch, &self.worktree)
    }
}

/// How a copy that a run left behind is cleared, as the words of its refusal: every condition
/// under which the two removals take the copy alone, since a refusal names the first entry that
/// it met and there can be more, and Git's command with the worktree's path as one word of a
/// POSIX shell. A copy whose worktree's files lead elsewhere gets no such words, by
/// [`unstrayed`].
fn clearing(scratch: &Path) -> String {
    let tree = Text::from_os(scratch.join("tree").as_os_str());
    let tree = crate::shell::join([&tree]);
    format!(
        "once no process of the run is left, nothing is mounted in the copy or in the directory that Git keeps for its worktree, the three are the directories that were made, and the worktree's `.git` and that directory's `gitdir` lead to each other, clear it with `git worktree remove --force --force {tree}` and the directory's removal"
    )
}

/// `directories` makes the worktree's directory in `scratch`, which its caller has just made,
/// and returns both as they were made.
///
/// # Errors
///
/// An entry stands at the worktree's name, or a directory cannot be made or read. What the
/// caller and this call made is removed again where it holds nothing, and the refusal names
/// `scratch` where it stays.
pub(super) fn directories(scratch: PathBuf) -> Result<[Made; 2], Fault> {
    let tree = scratch.join("tree");
    let made = fs::create_dir(&tree).and_then(|()| {
        let read = || Ok([Made::at(scratch.clone())?, Made::at(tree.clone())?]);
        read().inspect_err(|_| drop(fs::remove_dir(&tree)))
    });
    made.map_err(|error| match fs::remove_dir(&scratch) {
        Ok(()) => unmade(&error),
        Err(left) => unmade(&format!("{error}; {} stays: {left}", scratch.display())),
    })
}

/// `unstrayed` asks [`strayed`] for the scratch directory `scratch` and the worktree `worktree`
/// in it, whose names a caller that still `needs` them wants to lead somewhere.
///
/// # Errors
///
/// [`strayed`] names an entry: a directory of another device in the copy or in the directory that
/// Git keeps for the worktree, another entry or, where they are needed, none at the name of one
/// of the three directories, or one that cannot be read. The refusal names the entry, the copy,
/// which is to stay, and how it is cleared. For one of the two files that join the worktree to
/// Git's directory and that leads elsewhere, it names the path that the file holds, with a
/// character that is not printable as its escape, and no removal: Git's goes by those files,
/// and would take what this one leads to.
fn unstrayed(scratch: &Made, worktree: &Worktree, needs: bool) -> Result<(), Fault> {
    let Some(stray) = strayed(Some(scratch), worktree, needs) else {
        return Ok(());
    };
    let shown = scratch.path.display();
    let (entry, stands) = match &stray {
        Stray::Unread(unread) => (unread.path(), format!("cannot be read: {}", unread.error())),
        Stray::Gone(entry) => (
            entry.as_path(),
            "is gone, and the run still needs the directory that it made there".to_owned(),
        ),
        Stray::Parted(entry, named) => {
            let entry = entry.display();
            return Err(refusal(format!(
                "{entry} no longer joins the worktree to the directory that Git keeps for it and names {named:?}: the copy {shown} is kept with nothing removed; find out who wrote that file ahead of any removal, since Git's removal of the worktree would take what the file leads to"
            )));
        }
        Stray::Crossed(entry) => (
            entry.as_path(),
            "stands on another file system, whose files the scratch copy's removal would take".to_owned(),
        ),
        Stray::Moved(entry) => (
            entry.as_path(),
            "is not the directory that the run made there, and the scratch copy's removal would take what that name leads to".to_owned(),
        ),
    };
    let (entry, cleared) = (entry.display(), clearing(&scratch.path));
    Err(refusal(format!(
        "{entry} {stands}: the copy {shown} is kept with nothing removed: {cleared}"
    )))
}

/// `removal` removes the scratch directory `scratch` with the worktree `worktree` in it that
/// the repository at `top` lists. Both removals go through every directory below `scratch` and
/// neither asks what it takes, so [`unstrayed`] asks ahead of them, and nothing is removed
/// where it refuses. The second `--force` removes a locked worktree. Git drops a registration
/// whose directory is gone, so a removal that failed while the directory stood runs once
/// more behind it. Git takes the worktree's path, and the listing is searched for it, by its
/// bytes: a path that is no text names no other worktree, and one of another worktree refuses
/// nothing. The listing ends each record with a NUL, so a path with a line feed reads as one
/// record.
///
/// # Errors
///
/// The refusal of [`unstrayed`]. Or, behind the removals, Git lists no worktrees, the worktree
/// stays listed, the directory that Git kept for it still stands, as where the worktree was moved
/// by Git itself and is listed at another path, or the directory stays.
pub(super) fn removal(
    top: &Path,
    environ: &Environ,
    scratch: &Made,
    worktree: &Worktree,
) -> Result<(), Fault> {
    unstrayed(scratch, worktree, false)?;
    let (scratch, tree) = (&scratch.path, worktree.tree.path.as_os_str());
    let remove = ["worktree", "remove", "--force", "--force"].map(OsStr::new);
    let remove = [&remove[..], &[tree]].concat();
    let first = git_read(top, environ, &remove);
    let cleared = match fs::remove_dir_all(scratch) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    };
    if !matches!(first, Ok(Some(_))) {
        let _ = git_read(top, environ, &remove);
    }
    let list = ["worktree", "list", "--porcelain", "-z"].map(OsStr::new);
    let listed = git_read(top, environ, &list)?;
    let listed = listed.ok_or_else(|| refusal("git worktree list failed"))?;
    let own = |record: &[u8]| record.strip_prefix(b"worktree ") == Some(tree.as_bytes());
    if listed.split(|byte| *byte == 0).any(own) {
        return Err(refusal(format!(
            "the scratch worktree {} stays listed",
            tree.display()
        )));
    }
    if let Some(kept) = worktree.registration.get()
        && kept.found()? == Some(true)
    {
        return Err(refusal(format!(
            "the directory {} that Git keeps for the scratch worktree stays",
            kept.path.display()
        )));
    }
    cleared.map_err(|error| Fault::system(scratch, &error))
}

impl Drop for Scratch<'_> {
    fn drop(&mut self) {
        if self.open && !self.keep.get() {
            let _ = self.removed();
        }
    }
}
