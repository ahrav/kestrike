//! The worktree of one pushed tip and the checks that run in it.
//!
//! The worktree's directory is `kestrike-pre-push-` and eight letters of `a` to `z`, `0` to `9` and `_`,
//! made with mode 0700 under `TMPDIR` when it is set and not empty, else under `/tmp`, and drawn again
//! while a name is taken. On every way out of [`run_checks`] after the directory is made,
//! `git worktree remove --force --force` runs once, the second `--force` removing a worktree that a killed
//! `git worktree add` left locked, and where it fails the directory is removed if it still stands. Three
//! ways out
//! keep the worktree: a `git worktree add` whose stop failed, which may still write it, and a check
//! whose SIGKILL or the wait behind it failed, or whose `cargo` or compared command had not
//! ended [`cancel::kept`]'s bound after its SIGKILL: a process of the check may still run in the worktree,
//! so [`cleared`] runs neither removal and prints the worktree's path. A worktree that holds a
//! directory of another file system than its own, at whose name another entry stands by then than the
//! directory that was made there, or that cannot be read to tell, stays as well, by [`removals`]. Each
//! check starts only in a worktree that is the one the tool made and that holds its commit, by [`unready`],
//! since its result is reported against that commit. An
//! add that ends
//! after registering a locked worktree whose directory lacks its `.git` file leaves that registration: the
//! removal reads the directory as no working tree and fails, and the tool names the worktree it could not
//! remove.
//!
//! The parent is the run's scratch directory. A
//! user whom a directory's mode gives write access while it has no sticky bit can rename or remove any
//! entry of it, and so can the directory's owner. Such a user could swap the worktree's
//! directory or a directory on the way to it between the steps that name them. [`scratch`] therefore
//! refuses, before the tool reads its standard input, a parent that a user other than the tool's real
//! user and root owns, and a parent or a directory above it whose mode gives its group or every user
//! write access without the sticky bit. The directories above are those in which the parent's path looks
//! a name up, from the root down and through the links on the way. A directory in which the path looks
//! up only `..` is exempt from the mode test: `..` resolves to the directory's parent, and moving the
//! directory takes write access to that parent, which is judged. [`make_tree`] reads those statuses
//! again before each directory it makes. A sticky directory passes, since only an entry's owner, the
//! directory's owner and root can rename the entry there, so `/tmp` passes. Any user can also make an
//! entry there, and a mount shows the walk its own root in place of the entry it covers, which another
//! user can own. So [`scratch`] refuses a directory looked up in a sticky directory that its group or
//! every user can write unless the kernel reports one mount id for the two, by [`other_mount`]; where it
//! reports none, as off Linux, such a directory is refused. Any user can make a link in
//! such a directory and replace it later, so [`scratch`] also refuses a parent whose path passes through
//! a link that a user other than the real user and root owns in a directory its group or every user can
//! write. In a directory writable only by its owner, the directory owner's trust extends to links in that directory.
//! The tool checks each entry's ownership using the UID that `stat` reports for the entry.
//! On Linux, [`finish_walk`] opens each entry of the path once and reads its status, its mount id, its
//! filesystem and a link's text through that descriptor. [`finish_walk`] holds each descriptor
//! through the read of [`MOUNTS`], so the kernel keeps each mount id allocated through the read.
//! [`finish_walk`] tests the owner of each entry along the path, the filesystem root included.
//! A link passes the owner test when the tool's real user or root owns it, and when the directory that holds it gives its group and other users no write access.
//! A path directory passes the owner test if its owner UID matches the tool's real UID or if both the directory and [`OVERFLOW`] report owner UID 0. Root in the initial namespace owns [`OVERFLOW`].
//! The owner of a directory can rename what stands below it between any two steps, so [`scratch`] refuses a parent below a directory that another account owns, and the remedy is a `TMPDIR` outside that directory.
//! Every `TMPDIR` path includes `/`. If another account owns `/`, use a host or user namespace where root or the real user owns `/`.
//! The kernel reports every unmapped owner as the overflow id. [`mapping`] reads [`OVERFLOW`] and [`MAP`] to interpret that id.
//! [`scratch`] refuses the scratch directory under any map when the overflow id equals 0 or the real user's id: an unmapped owner's reported id then matches a trusted id. [`scratch`] also refuses the directory when the map leaves the real user's id unmapped.
//! With a partial map, an owner's reported id equal to the overflow id counts as unmapped ahead of the comparison with the user's id and root's.
//! Root is unmapped when [`OVERFLOW`], which the initial namespace's root owns, reads as owned by the overflow id and no range of the map covers that id, as in a namespace that maps the pushing user alone.
//! Root and every other unmapped account then read as one owner. A directory with that owner passes the owner test inside a directory that gives its group and other users no write access, so `/`, `/home` and `/tmp` pass on the path to a user-owned `TMPDIR`.
//! [`scratch`] rejects that `/tmp` as the scratch directory itself.
//!
//! [`scratch`] defers a missing path and a non-directory to [`make_tree`], which makes a worktree's
//! directory only under a directory that the walk of the same call reached, and otherwise ends the push
//! with exit 1.
//!
//! Cargo and rustup search the ancestors of their working directory for configuration. For a row with
//! `tools_target`, [`refusal`] fails the row before Cargo starts when [`Place::faults`] names a path: a
//! directory on the way to the worktree or to the build directory, or a Cargo or rustup entry above the
//! worktree. The failure line names the paths. The check covers configuration another user plants above
//! the worktree. The check trusts the tip's files and the pusher's environment.
//!
//! A tip that runs Cargo gets its worktree under [`own`] because Cargo searches its working directory and its ancestors for configuration.
//!
//! `git worktree add` and `git worktree remove` each lead a process group of their own, so a signal sent to
//! the tool's process group reaches them only through the tool. A recorded cancellation signal causes the
//! tool to stop `git worktree add` as it would a running check, also after Git exits while a process of
//! its group still holds one of its output streams. A process that holds such a stream from outside the
//! group gets no signal, and the tool waits for the stream's end with no limit unless a signal is
//! recorded. The tool waits for `git worktree remove` to finish.
//!
//! An add stopped before it writes the worktree's `gitdir` file can leave an entry under the common
//! `.git/worktrees` directory that holds only its `locked` file; Git lists no such worktree, the removal
//! names a tree Git does not know, and the entry stays.

use std::cell::{Cell, LazyCell, RefCell};
use std::collections::HashMap;
#[cfg(target_os = "linux")]
use std::ffi::{CStr, CString};
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
#[cfg(target_os = "linux")]
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::thread;
use std::time::Instant;

use crate::environ::Environ;
use crate::git::{self, GitError};
use crate::hook::{Check, LAUNCHER, Plan, TOOLS_TARGET, argument, short};
use crate::ownership::{self, Opened, SHARED, TOOLCHAIN_FILES, ignored, real_uid};
use crate::text::{Text, escaped, strip_str};
#[cfg(target_os = "linux")]
use crate::verify_receipts::{Departure, Stands, departure};

use super::cancel::{self, Lingering, Unwaited};
use super::clock::{Monotonic, took};
use super::devices::{Made, Stray, Worktree, strayed};
use super::lock::{self, Held, Unheld};
use super::piped::Piped;
use super::place::{self, Place};
use super::{Exit, NAME, fail, failed, say, selected, shown};

#[path = "comparison.rs"]
mod comparison;

const PREFIX: &str = "kestrike-pre-push-";
/// The link that names the image this process runs, also after a build has replaced the file at the
/// image's path.
const SELF_IMAGE: &str = "/proc/self/exe";
const LETTERS: &[u8; 37] = b"abcdefghijklmnopqrstuvwxyz0123456789_";
const NAME_LENGTH: usize = 8;
const NAME_ATTEMPTS: usize = 10_000;

pub(super) const OWN: &str = "pre-push.d";

pub(super) const LOCK: &str = "pre-push.lock";

/// The most bytes of one configuration file that [`differs`] compares.
const CONFIGURATION_LIMIT: u64 = 1 << 20;

/// The sticky bit of a directory's mode: only an entry's owner, the directory's owner and root can rename
/// or remove the entry.
const STICKY: u32 = 0o1000;

/// [`finish_walk`] follows Linux's limit of 40 symbolic links per path resolution.
const MAX_LINKS: usize = 40;

#[cfg(target_os = "linux")]
const LINK_TEXT_LIMIT: usize = 65_536;

/// The kernel refuses a path of `PATH_MAX` bytes or more with `ENAMETOOLONG`.
const PATH_LIMIT: usize = libc::PATH_MAX.unsigned_abs() as usize;

const PROC: &str = "/proc";

/// [`OVERFLOW`], under [`PROC`], holds the id the kernel reports for unmapped owners. The initial
/// namespace's root owns the file.
const OVERFLOW: &str = "sys/kernel/overflowuid";

/// [`OVERFLOW_GROUP`], under [`PROC`], holds the id the kernel reports for unmapped groups.
const OVERFLOW_GROUP: &str = "sys/kernel/overflowgid";

/// [`MAP`], under [`PROC`], holds the id ranges the process's user namespace maps.
const MAP: &str = "self/uid_map";

/// [`MOUNTS`], under [`PROC`], holds one line for each mount of the process's mount namespace: the
/// mount's id first, its options sixth.
const MOUNTS: &str = "self/mountinfo";

const MOUNTS_LIMIT: u64 = 1 << 22;

/// [`finish_walk`] holds at most `HELD` entries of one path open at once.
const HELD: usize = 256;

/// The kernel reserves `u32::MAX` as the invalid user id.
const LARGEST: u32 = u32::MAX - 1;

/// The kernel writes [`OVERFLOW`] as at most five digits and a line feed.
const OVERFLOW_LIMIT: u64 = 16;

/// The kernel keeps at most 340 ranges for one namespace.
const MAP_LINES: usize = 340;

/// The kernel writes each line of [`MAP`] as 33 bytes: three numbers of ten columns, two spaces and a
/// line feed.
const MAP_LIMIT: u64 = 340 * 33;

/// `admit` reads the base commit from the argument behind this option.
const BASE_OPTION: &str = "--base";

/// The root of the contract validator's tool, which the contract row's launcher builds and starts.
const VALIDATOR: &str = "crates/kestrike-tools/src/tools/chaos_validate_contract.rs";

/// Git reads a path behind this magic as a name, byte for byte.
const LITERAL: &str = ":(literal)";

#[cfg(test)]
#[path = "worktree_tests.rs"]
pub(super) mod tests;

/// How the checks of a tip ended before their last one returned.
pub(super) enum Ended {
    /// A signal was recorded; the field is the exit code.
    Cancelled(u8),
    /// The running check could not be stopped, or its end was not seen within the bound of its wait:
    /// `pre-push-checks: <message>` is printed, the worktree stays, and the first field is the exit
    /// code, `128 + n` for a recorded signal and else 1.
    Unstopped(u8, String),
    /// `git worktree add` could not be stopped: as [`Ended::Unstopped`], with [`unadded_line`] in the
    /// place of [`kept_line`], since Git may not have registered the worktree.
    Unadded(u8, String),
    /// A failed write to standard error; the field is the exit code.
    Stream(u8),
    /// `git worktree add` exited nonzero or wrote standard output that is not UTF-8: once the worktree is
    /// removed, `pre-push: <error>` is printed, and the exit is 2, or 1 where Git could not start for the
    /// removal.
    Git(GitError),
    /// A check or `git worktree add` could not be started or waited on: `pre-push-checks: <message>` is
    /// printed once the worktree is removed, and the exit is 1.
    Fault(String),
}

/// `run_checks` adds a detached worktree of `tip`, runs each of `checks` in it in order, and returns the
/// failed checks' entries. A row refused before its
/// `cargo` starts gives its command, `: ` and the refusal's reason.
/// Each check starts in `environ` with the worktree as its working directory and
/// its own process group. Contract and judge rows capture standard output and compare it with
/// each selecting ref's base.
/// For an admission with a planned base, `--base` and that commit follow its command.
///
/// When any check satisfies `placed(*check, linux)`, `run_checks` calls `row_lock` for
/// `top.join(TOOLS_TARGET)` before creating the worktree directory. If `row_lock` succeeds,
/// `run_checks` retains the lock through the worktree cleanup attempt.
/// `run_checks` releases the lock if `cancel::lingering` finds the group of every recorded leader gone.
/// Otherwise, it drops its descriptor so that a process holding an inherited descriptor can keep
/// the lock held. A `cargo` that has not ended at the bound of [`cancel::kept`] is such a leader: the row
/// ends with the recorded signal's code and its worktree stays. The probe still runs: for that
/// `cargo`'s group where every earlier group of the row was found gone, for one second at most.
/// If that `cargo` ends during the probe, its group is gone and no other group of the row
/// still answers, `run_checks` releases the lock.
/// Otherwise, the lock stays held while that `cargo` or a process it started holds the lock's
/// descriptor.
///
/// # Errors
///
/// The exit code where the push ends here: `128 + n` for a recorded signal, after a line that names the
/// running check and one that names its worktree where the check could not be stopped or its end was
/// not seen, 1 after a line that names a leader whose reap failed, 120 for a failed write to
/// standard error, 2 for a parent directory that [`checked`] refuses and for a
/// `git worktree add` that exits nonzero or writes output that is not UTF-8, and 1
/// where the directory cannot be made or removed, where the one that Git keeps for the worktree
/// cannot be read behind the add, if starting or waiting for a check or for
/// `git worktree add` fails, or if Git fails to start for `git worktree remove`.
pub(super) fn run_checks(
    plan: &Plan,
    top: &Path,
    tip: &Text,
    checks: &[Check],
) -> Result<Vec<String>, Exit> {
    let environ = plan.environ();
    let refused = |error: Unusable| match cancel::check() {
        Ok(()) => error.exit(),
        Err(code) => code,
    };
    let linux = cfg!(target_os = "linux");
    let cleanup = |added: &Worktree, ran: Result<Ran, Ended>, end: &dyn Fn()| {
        let (remove, clear) = removals(environ, added, tip);
        swept(ran, &added.tree.path, tip, say, remove, clear, end)
    };
    if !checks.iter().any(|check| placed(*check, linux)) {
        let parent = checks
            .contains(&Check::Contract)
            .then(|| own(top))
            .transpose()
            .map_err(refused)?;
        let tree = make_tree(parent.as_deref()).map_err(refused)?;
        let ran = checks_in(plan, top, &tree, tip, checks, None);
        return cleanup(&tree, ran, &|| ());
    }
    let parent = own(top).map_err(refused)?;
    let target = top.join(TOOLS_TARGET);
    let lock = row_lock(&target, tip)?;
    let mut unit = Unit {
        target,
        lock: lock.as_ref().map_err(String::as_str),
        groups: Vec::new(),
    };
    let made = make_tree(Some(&parent)).map_err(refused).map(|tree| {
        let ran = checks_in(plan, top, &tree, tip, checks, Some(&mut unit));
        (tree, ran)
    });
    let Unit {
        target, mut groups, ..
    } = unit;
    let ended = |end: &dyn Fn()| {
        let (tree, ran) = made?;
        cleanup(&tree, ran, end)
    };
    finished(
        lock,
        &mut groups,
        ended,
        &target.join(LOCK),
        tip,
        say,
        cancel::lingering,
    )
}

/// `cleanup` removes the row's worktree and calls the supplied callback once both removals have
/// returned, or at once for a worktree it keeps, ahead of each line it writes. The callback ends the
/// row's hold of `lock`: `lingering` reads which leaders of `groups` may still have a process in
/// their group, and [`released`] unlocks or closes the tool's descriptor. If `cleanup` returns
/// without calling the callback, the hold ends then.
/// [`closed`] then reports how the hold ended, and [`settled`] gives the row's result.
pub(super) fn finished(
    lock: Result<impl Release, String>,
    groups: &mut [(Child, PathBuf)],
    cleanup: impl FnOnce(&dyn Fn()) -> Result<Vec<String>, Exit>,
    path: &Path,
    tip: &Text,
    say: impl Fn(&str) -> Result<(), Exit>,
    lingering: impl FnOnce(&mut [(Child, PathBuf)]) -> Lingering,
) -> Result<Vec<String>, Exit> {
    let hold = LazyCell::new(|| {
        let found = lingering(groups);
        released(lock, groups, found)
    });
    let ran = cleanup(&|| {
        LazyCell::force(&hold);
    });
    let ended = LazyCell::force(&hold);
    settled(ran, closed(ended, path, tip, say))
}

/// `tracked` waits for the row's `leader` with `wait` and records it in `groups` beside `locked`,
/// the lock file of its build directory, whatever the wait returns: the group probe reads every
/// leader the row started. `wait` leaves the leader unreaped, so the leader's process id names its
/// group until that probe.
pub(super) fn tracked<T>(
    groups: &mut Vec<(Child, PathBuf)>,
    mut leader: Child,
    locked: PathBuf,
    wait: impl FnOnce(&mut Child) -> Result<T, Unwaited>,
) -> Result<T, Unwaited> {
    let passed = wait(&mut leader);
    groups.push((leader, locked));
    passed
}

pub(super) struct Released {
    /// The result of the unlock where `released` made one, and `Ok(())` where it closed the tool's
    /// descriptor with no unlock or the row held no lock.
    pub(super) unlocked: io::Result<()>,
    /// Where the row held the lock and `found.left` names a leader: that leader's process ID and the
    /// lock file of its build directory.
    pub(super) left: Option<(u32, PathBuf)>,
    /// The process ID of each leader whose reap failed, and the error.
    pub(super) unreaped: Vec<(u32, io::Error)>,
}

/// `release` unlocks the row's lock for every holder of its descriptor,
/// and a drop closes the tool's descriptor alone.
pub(super) trait Release {
    fn release(self) -> io::Result<()>;
}

impl Release for Held {
    fn release(self) -> io::Result<()> {
        Held::release(self)
    }
}

/// When `lock` holds a [`Held`] and `found.left` is `None`, `released` unlocks and returns the unlock's
/// result. When `lock` holds a [`Held`] and `found.left` names a leader, `released` drops the tool's
/// descriptor, so the lock stays held while a process of that leader's group holds the descriptor it
/// inherited. When `lock` holds a refusal, `released` reports no leader.
fn released(
    lock: Result<impl Release, String>,
    groups: &[(Child, PathBuf)],
    found: Lingering,
) -> Released {
    let left = found.left.map(|at| {
        let (leader, locked) = &groups[at];
        (leader.id(), locked.clone())
    });
    let (unlocked, left) = match (lock, left) {
        (Ok(held), None) => (held.release(), None),
        (Ok(held), Some(left)) => {
            drop(held);
            (Ok(()), Some(left))
        }
        (Err(_), _) => (Ok(()), None),
    };
    Released {
        unlocked,
        left,
        unreaped: found.unreaped,
    }
}

/// `closed` reports `ended` for the lock file `path` through `say`: one line for
/// each leader whose reap failed, one for an unlock that failed, and, when `unlocked` is `Ok(())`,
/// `left` is `Some`, and `cancel::check()` succeeds, one that names the lock and that leader's group.
///
/// # Errors
///
/// When a reap fails, `closed` attempts every reap line before checking `unlocked` and `left`, and
/// returns an error: a recorded signal's code takes precedence over the code of the first failed
/// reap-line write (120 in production). If `say` writes every reap line, `closed` returns the
/// recorded signal's code or, absent a signal, 1. `closed` ignores the result of any subsequent
/// unlock or group line.
/// When every reap succeeds and `unlocked` is `Ok(())`, `closed` returns the group's write result
/// if it attempts the line and `Ok(())` otherwise. For an unlock that failed it returns a recorded
/// signal's code, else the code of the line's failed write, else 1.
/// `closed` reads the signal record behind the reap lines, behind the write of an unlock's line and
/// ahead of the group's line. [`settled`] places a signal recorded later first.
pub(super) fn closed(
    ended: &Released,
    path: &Path,
    tip: &Text,
    say: impl Fn(&str) -> Result<(), Exit>,
) -> Result<(), Exit> {
    let mut written = Ok(());
    for (leader, error) in &ended.unreaped {
        written = written.and(say(&format!(
            "{NAME}: the reap of the row's process {leader} failed: {error}"
        )));
    }
    let reaped = if ended.unreaped.is_empty() {
        Ok(())
    } else {
        Err(failed(written, 1))
    };
    let closed = match (&ended.unlocked, &ended.left) {
        (Err(error), _) => Err(failed(say(&format!("{NAME}: {}: {error}", shown(path))), 1)),
        (Ok(()), Some((group, locked))) => match cancel::check() {
            Ok(()) => say(&format!(
                "pre-push: {}: a process of the row's process group {group} may still run, \
                 and the lock {} stays held while it or a process it started holds the lock's \
                 descriptor; a later push that builds into that directory waits for it",
                short(tip),
                shown(locked)
            )),
            Err(_) => Ok(()),
        },
        (Ok(()), None) => Ok(()),
    };
    reaped.and(closed)
}

/// `settled` returns the exit code of a recorded signal first, then the error of `ran`, then the
/// error of `closed`, and otherwise the failures of `ran`.
pub(super) fn settled(
    ran: Result<Vec<String>, Exit>,
    closed: Result<(), Exit>,
) -> Result<Vec<String>, Exit> {
    cancel::check()?;
    let failures = ran?;
    closed.map(|()| failures)
}

struct Unit<'a> {
    target: PathBuf,
    lock: Result<&'a Held, &'a str>,
    /// Each `cargo` the row started, kept unreaped, with the lock file of the resolved build
    /// directory that `cargo` was given.
    groups: Vec<(Child, PathBuf)>,
}

/// `kept_line` names the worktree `tree` of `tip` that [`cleared`] leaves in place, and the command
/// that removes it, by [`stays_line`].
pub(super) fn kept_line(tree: &Path, tip: &Text) -> String {
    let since = "a process of the check may still run in it";
    stays_line(tree, tip, since)
}

/// `stays_line` names the worktree `tree` of `tip` that stays, why, as `since` says it, and the
/// command that removes it, with the path as one word of a POSIX shell. Ahead of the command stands
/// every condition under which it takes the worktree alone, since `since` names the first entry
/// that was met and there can be more. For a path that is no UTF-8 the line names the command
/// without the path, which no text of the line can carry as it stands. A worktree whose files lead
/// elsewhere gets [`parted_line`] in the place of this one.
fn stays_line(tree: &Path, tip: &Text, since: &str) -> String {
    let path = shown(tree);
    let stays = format!(
        "pre-push: {}: the worktree {path} stays, since {since}; once no process of a check runs in \
         it, nothing is mounted in it or in the directory that Git keeps for it, both are the \
         directories that were made, and the worktree's .git and that directory's gitdir lead to \
         each other, remove it with git worktree remove --force --force",
        short(tip)
    );
    match tree.to_str() {
        Some(_) => format!("{stays} -- {}", crate::shell::join([&path])),
        None => format!("{stays} and the worktree's path as one argument"),
    }
}

/// `parted_line` names the worktree `tree` of `tip` that stays since one of the two files that join
/// it to the directory that Git keeps for it leads elsewhere, as `since` says with the file and the
/// path that it names. The line says that the tool asked Git for no removal and made none itself,
/// names no command, and says to find out who wrote the file ahead of any removal by hand.
fn parted_line(tree: &Path, tip: &Text, since: &str) -> String {
    format!(
        "pre-push: {}: the worktree {} stays, since {since}; the tool asked Git for no removal and \
         made none itself: find out who wrote that file ahead of any removal by hand",
        short(tip),
        shown(tree)
    )
}

/// `unadded_line` names the worktree `tree` of `tip` that [`cleared`] leaves in place behind a
/// `git worktree add` that could not be stopped, and the guide's paragraph that says how to clear it.
pub(super) fn unadded_line(tree: &Path, tip: &Text) -> String {
    format!(
        "pre-push: {}: the worktree {} stays, since the git worktree add that could not be stopped \
         may still write it; once that add has ended, clear the worktree as docs/agents/ci.md says \
         under Pre-push checks for a git worktree add that could not be stopped",
        short(tip),
        shown(tree)
    )
}

/// How the checks of a tip ended where their worktree is removed.
enum Removable {
    Ran(Vec<String>),
    Ended(u8),
    Git(GitError),
    Fault(String),
}

/// `cleared` reads how the checks of `tip` ended before it removes their worktree `tree`: `remove`
/// unregisters the worktree and `clear` removes its directory, in that order. Where the checks ended
/// as [`Ended::Unstopped`], a process of the check may still run in the worktree, so `cleared` calls
/// neither and writes the check's line and [`kept_line`] through `say`. It then returns the exit code
/// of a signal recorded by then, else the code of a write that failed, else the code the checks ended
/// with. [`Ended::Unadded`] ends the same way, with [`unadded_line`] in the place of [`kept_line`].
/// `remove` returns whether Git could be started and waited for, which also holds of a removal
/// that [`removals`] left out with no Git started, and the line of a removal that failed or was
/// left out; a `false` ends the push at 1. `cleared` calls `end`
/// once both removals have returned, or first for a worktree it keeps, and writes each line after
/// that call. `cleared` reads the signal record once both removals have returned, ahead of `end`,
/// and attempts to write any removal warning. A recorded cancellation takes precedence over a
/// warning-write error.
pub(super) fn cleared(
    ran: Result<Vec<String>, Ended>,
    tree: &Path,
    tip: &Text,
    say: impl Fn(&str) -> Result<(), Exit>,
    remove: impl FnOnce() -> (bool, Option<String>),
    clear: impl FnOnce() -> io::Result<()>,
    end: impl Fn(),
) -> Result<Vec<String>, Exit> {
    let kept = |message: String, named: String, code| {
        end();
        let said = say(&format!("{NAME}: {message}"));
        let named = say(&named);
        Err(failed(said.and(named), code))
    };
    let ran = match ran {
        Err(Ended::Unstopped(code, message)) => return kept(message, kept_line(tree, tip), code),
        Err(Ended::Unadded(code, message)) => return kept(message, unadded_line(tree, tip), code),
        Ok(failures) => Removable::Ran(failures),
        Err(Ended::Cancelled(code) | Ended::Stream(code)) => Removable::Ended(code),
        Err(Ended::Git(error)) => Removable::Git(error),
        Err(Ended::Fault(message)) => Removable::Fault(message),
    };
    let (started, unremoved) = remove();
    let cleared = match clear() {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    };
    let recorded = cancel::check();
    end();
    let warned = unremoved.map_or(Ok(()), |line| say(&line));
    recorded?;
    warned?;
    let unstarted = !started;
    let failures = match ran {
        Removable::Ran(failures) => failures,
        Removable::Ended(code) => return Err(code),
        Removable::Git(error) => {
            let written = say(&format!("pre-push: {error}"));
            return Err(failed(written, if unstarted { 1 } else { 2 }));
        }
        Removable::Fault(message) => {
            return Err(failed(say(&format!("{NAME}: {message}")), 1));
        }
    };
    if unstarted {
        return Err(1);
    }
    if let Err(error) = cleared {
        let written = say(&format!("{NAME}: {}: {error}", shown(tree)));
        return Err(failed(written, 1));
    }
    Ok(failures)
}

/// `Ran` pairs a tip's check failures with the pending end line of its last row.
pub(super) type Ran = (Vec<String>, Option<String>);

pub(super) fn swept(
    ran: Result<Ran, Ended>,
    tree: &Path,
    tip: &Text,
    say: impl Fn(&str) -> Result<(), Exit>,
    remove: impl FnOnce() -> (bool, Option<String>),
    clear: impl FnOnce() -> io::Result<()>,
    end: &dyn Fn(),
) -> Result<Vec<String>, Exit> {
    let (ran, last) = match ran {
        Ok((failures, last)) => (Ok(failures), Cell::new(last)),
        Err(ended) => (Err(ended), Cell::new(None)),
    };
    let written = Cell::new(Ok(()));
    let ended = || {
        end();
        if let Some(line) = last.take().filter(|_| cancel::check().is_ok()) {
            written.set(say(&line));
        }
    };
    let ran = cleared(ran, tree, tip, &say, remove, clear, ended);
    settled(ran, written.get())
}

/// A row with `tools_target` keeps its build in [`TOOLS_TARGET`] under `top`, past the worktree's
/// removal, with Cargo's cache of rustc's answers disabled.
fn checks_in(
    plan: &Plan,
    top: &Path,
    added: &Worktree,
    tip: &Text,
    checks: &[Check],
    mut unit: Option<&mut Unit<'_>>,
) -> Result<Ran, Ended> {
    cancel::check().map_err(Ended::Cancelled)?;
    let environ = plan.environ();
    add(environ, added, tip)?;
    let tree = &added.tree.path;
    let mut failures = Vec::new();
    let mut pending: Option<String> = None;
    let with_judges = checks.contains(&Check::Judges);
    for check in checks {
        cancel::check().map_err(Ended::Cancelled)?;
        if let Some(line) = pending.take() {
            say(&line).map_err(Ended::Stream)?;
        }
        let row = check.row();
        let argv = row.argv;
        let based: Vec<OsString> = match plan.admission_base(tip) {
            Some(base) if *check == Check::Admit => vec![BASE_OPTION.into(), argument(base)],
            _ => Vec::new(),
        };
        let mut command = argv.join(" ");
        for word in &based {
            command = format!("{command} {}", word.to_string_lossy());
        }
        let said = say(&format!("pre-push: {}: {command}", short(tip)));
        cancel::check().map_err(Ended::Cancelled)?;
        said.map_err(Ended::Stream)?;
        let clock = Monotonic(Instant::now());
        let (program, args) = if row.image {
            let tool = argv
                .strip_prefix(&LAUNCHER[..])
                .filter(|tool| !tool.is_empty())
                .expect("an image row's argument vector is the launcher and a tool's name");
            (&SELF_IMAGE, tool)
        } else {
            argv.split_first().expect("every check has a program")
        };
        if let Some(line) = unrunnable(*check, cfg!(target_os = "linux")) {
            say(&format!("pre-push: {}: {line}", short(tip))).map_err(Ended::Stream)?;
            continue;
        }
        let paired = matches!(check, Check::Contract | Check::Judges);
        let mut piped = None;
        if let Some(why) = unready(environ, added, tip)? {
            failures.push(format!("{command}: {why}"));
            continue;
        }
        let output = paired
            .then(|| comparison::capture(tree))
            .transpose()
            .map_err(|error| Ended::Fault(format!("{command}: {error}")))?;
        let set = |started: &mut Command| -> io::Result<()> {
            if let Some(file) = &output {
                started.stdout(file.try_clone()?);
            }
            if *check == Check::Judges {
                judge_profile(started);
            } else if with_judges && row.tools_target {
                workspace_profile(started);
            }
            if row.image {
                started.arg(tree);
            }
            started
                .args(args)
                .args(&based)
                .current_dir(tree)
                .process_group(0);
            Ok(())
        };
        let code = match (row.tools_target, unit.as_deref_mut()) {
            (true, None) => {
                unreachable!("run_checks takes the lock for each tip whose row placed holds for")
            }
            (false, _) => {
                if paired && let Err(reason) = private_build(top, tree, tip)? {
                    failures.push(format!("{command}: {reason}"));
                    continue;
                }
                let started = git::spawned(environ, program, &set);
                let mut child =
                    started.map_err(|error| Ended::Fault(format!("{program}: {error}")))?;
                if paired {
                    cancel::comparison(&mut child).map(Some)
                } else {
                    cancel::wait(&mut child, || true).map(|status| status.code())
                }
            }
            (true, Some(unit)) => {
                let held = match unit.lock {
                    Ok(held) => held,
                    Err(reason) => {
                        failures.push(format!("{command}: {reason}"));
                        continue;
                    }
                };
                let place = Place::read(top, tree, &unit.target).map_err(|error| {
                    Ended::Fault(format!("{}: {}", shown(error.path()), error.error()))
                })?;
                if let Some(reason) = refusal(&place, tree, &unit.target, host_reading())? {
                    failures.push(format!("{command}: {reason}"));
                    continue;
                }
                if !held.names(&place.build().join(LOCK)) {
                    failures.push(format!(
                        "{command}: the lock this push holds is no longer the file {} of the \
                         build directory, which changed while the push waited or ran; push again",
                        shown(&place.build().join(LOCK))
                    ));
                    continue;
                }
                copy_lock(top, tree)?;
                configured(&place, tree, tip)?;
                // A check that holds the lock starts behind a hook, which searches the child's
                // `PATH` itself.
                let mut started = Command::new(program);
                started.env_clear();
                crate::environ::give(&mut started, environ);
                set(&mut started).map_err(|error| Ended::Fault(format!("{command}: {error}")))?;
                if !paired {
                    let (reader, writer) = Piped::new()
                        .map_err(|error| Ended::Fault(format!("{command}: {error}")))?;
                    started.stdout(writer);
                    piped = Some(RefCell::new(reader));
                }
                started
                    .env("CARGO_TARGET_DIR", place.build())
                    .env("CARGO_BUILD_BUILD_DIR", place.build())
                    .env("CARGO_CACHE_RUSTC_INFO", "0");
                cancel::check().map_err(Ended::Cancelled)?;
                let leader = held
                    .spawn(started, true)
                    .map_err(|error| Ended::Fault(format!("{program}: {error}")))?;
                let locked = place.build().join(LOCK);
                match &piped {
                    None => {
                        tracked(&mut unit.groups, leader, locked, cancel::kept_comparison).map(Some)
                    }
                    Some(piped) => {
                        let read = || piped.borrow_mut().pass();
                        let done = || piped.borrow_mut().drained();
                        let wait = |leader: &mut Child| cancel::kept(leader, read, done);
                        let passed = tracked(&mut unit.groups, leader, locked, wait);
                        piped.borrow_mut().close(&mut Monotonic(Instant::now()));
                        let passed = piped.borrow().judged(passed);
                        passed.map(|passed| Some(i32::from(!passed)))
                    }
                }
            }
        };
        let code = code.map_err(|unwaited| ended(program, unwaited))?;
        let piped = piped.map(RefCell::into_inner);
        let line = format!("pre-push: {}: {}", short(tip), took(&command, &clock));
        if paired {
            say(&line).map_err(Ended::Stream)?;
        } else {
            pending = Some(line);
        }
        if let Some(file) = output {
            let held = failures.len();
            let read = comparison::text(file);
            let report = read
                .as_ref()
                .map_err(String::clone)
                .and_then(|text| comparison::report(*check, text, code));
            let listed = *check == Check::Contract && report.is_ok();
            match report {
                Ok(report) => {
                    for pair in plan.comparisons(tip, *check) {
                        let source = if pair.new_ref {
                            "new ref, origin/main merge base"
                        } else {
                            "remote base"
                        };
                        let Some(base) = &pair.base else {
                            failures.push(format!(
                                "{command}: {}: {source} unavailable",
                                pair.reference
                            ));
                            continue;
                        };
                        let label =
                            format!("{command}: {}: {source} {}", pair.reference, short(base));
                        say(&format!("pre-push: {}: {label}", short(tip)))
                            .map_err(Ended::Stream)?;
                        let arms = Arms {
                            tip_tree: tree,
                            tip,
                            base,
                        };
                        let reasons =
                            base_results(plan.environ(), top, &arms, *check, &report, &label)?;
                        let mut by = String::new();
                        if *check == Check::Judges && !reasons.is_empty() {
                            by = format!("{}: ", selected::clause(plan, tip, *check, Some(base)));
                            cancel::check().map_err(Ended::Cancelled)?;
                        }
                        failures.extend(
                            reasons
                                .into_iter()
                                .map(|reason| format!("{label}: {by}{reason}")),
                        );
                    }
                }
                Err(error) => failures.push(format!("{command}: tip {}: {error}", short(tip))),
            }
            if failures.len() > held
                && !listed
                && let Ok(text) = &read
            {
                super::said(io::stdout().as_fd(), text).map_err(Ended::Stream)?;
            }
            continue;
        }
        if let Some(piped) = &piped {
            piped.sent().map_err(Ended::Stream)?;
        }
        if code != Some(0) {
            let mut failure = command;
            if let Some(piped) = piped {
                let by = selected::clause(plan, tip, *check, None);
                cancel::check().map_err(Ended::Cancelled)?;
                failure = format!("{failure}: {by}; {}", piped.failed());
            }
            failures.push(match advice(*check) {
                Some(advice) => format!("{failure}: {advice}"),
                None => failure,
            });
        }
    }
    Ok((failures, pending))
}

/// `unready` says why no check is to start in the worktree `added` of `commit`, and `None` where one
/// can: the worktree is the one that the tool made, by [`strayed`], and holds the commit, by
/// [`departed`]. An earlier check can have moved the worktree and left a link at its name, through
/// which the tool's own files for the next one would go, or have left another commit or other files
/// there, which the next one would judge under the name of this one. The first question is asked once
/// more behind the comparison, which passes through such a link and starts Git in the worktree.
///
/// The comparison waits for each of its Git children with no look at a signal, unlike the hook's
/// other reads of Git: a signal to the hook alone ends the hook behind the last of them.
///
/// # Errors
///
/// A signal is recorded.
fn unready(environ: &Environ, added: &Worktree, commit: &Text) -> Result<Option<String>, Ended> {
    let moved = || strayed(None, added, true).map(|stray| reason(&stray));
    let left = || departed(environ, &added.tree.path, commit);
    let why = moved().or_else(left).or_else(moved);
    cancel::check().map_err(Ended::Cancelled)?;
    Ok(why)
}

/// `departed` says how the worktree `tree` has left `commit`, by [`departure`], or that this cannot be
/// read, and `None` where it holds the commit. A file that the commit does not name is passed over, as
/// a build that a check left is.
#[cfg(target_os = "linux")]
fn departed(environ: &Environ, tree: &Path, commit: &Text) -> Option<String> {
    let short = short(commit);
    let compared = departure(tree, environ, &commit.to_string(), Stands::CheckedOut);
    Some(match compared {
        Ok(None) => return None,
        Ok(Some(Departure::Head(head))) => {
            format!("the HEAD of its worktree names {head} by now, and not {short}")
        }
        Ok(Some(Departure::Entry(file))) => {
            format!("its worktree holds {file} otherwise than {short} lists it by now")
        }
        Ok(Some(Departure::Unread(file, why))) => format!(
            "{short} lists {file}, which {why}, so its worktree is not known to hold the commit"
        ),
        Err(unread) => format!(
            "its worktree cannot be compared with {short}: {}",
            unread.reason()
        ),
    })
}

/// The comparison opens each file below held directories by Linux's own calls. On another host the
/// hook starts the contract check alone, by [`unrunnable`], with no comparison ahead of it.
#[cfg(not(target_os = "linux"))]
fn departed(_: &Environ, _: &Path, _: &Text) -> Option<String> {
    None
}

/// The launcher and the base Cargo run both build in a private worktree. Only a fresh target
/// directory can establish that the arm started from its own sources.
fn private_build(top: &Path, tree: &Path, revision: &Text) -> Result<Result<(), String>, Ended> {
    let target = tree.join(TOOLS_TARGET);
    match fs::create_dir(tree.join("target")) {
        Ok(()) => (),
        Err(error) => return Ok(Err(format!("cannot create an isolated target: {error}"))),
    }
    fs::create_dir(&target).map_err(|e| Ended::Fault(format!("{}: {e}", shown(&target))))?;
    let place = Place::read(top, tree, &target)
        .map_err(|e| Ended::Fault(format!("{}: {}", shown(e.path()), e.error())))?;
    if let Some(reason) = refusal(&place, tree, &target, host_reading())? {
        return Ok(Err(reason));
    }
    configured(&place, tree, revision)?;
    Ok(Ok(()))
}

/// Match the workspace lane so Cargo can reuse the library test build across commands.
/// These defaults apply to dependencies without their own package settings.
fn workspace_profile(cargo: &mut Command) {
    cargo
        .env("CARGO_PROFILE_DEV_OPT_LEVEL", "1")
        .env("CARGO_PROFILE_DEV_DEBUG", "line-tables-only");
}

/// The comparison needs one captured outcome per case even when the pusher requests quiet output.
fn judge_profile(cargo: &mut Command) {
    workspace_profile(cargo);
    cargo
        .env("CARGO_TERM_QUIET", "false")
        .env_remove("RUST_TEST_NOCAPTURE");
}

/// One comparison's commits: `tip_tree` is the worktree for `tip`.
struct Arms<'a> {
    tip_tree: &'a Path,
    tip: &'a Text,
    base: &'a Text,
}

fn alone(check: Check) -> &'static str {
    if check == Check::Contract {
        "each finding at the tip counts as new"
    } else {
        "each failing case at the tip leaves the comparison incomplete"
    }
}

/// Whether `listing`, the whole output of a `git ls-tree -z --full-tree`, holds a record at `path`.
fn lists(listing: &str, path: &str) -> bool {
    let mut records = listing.split_terminator('\0');
    records.any(|record| record.split_once('\t').is_some_and(|(_, at)| at == path))
}

fn in_history(environ: &Environ, base: &Text, tip: &Text) -> Result<Result<bool, String>, Ended> {
    let (base, tip) = (argument(base), argument(tip));
    let args = [
        OsStr::new("merge-base"),
        "--is-ancestor".as_ref(),
        &base,
        &tip,
    ];
    let started = git::git_spawned(environ, |git| {
        git.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .process_group(0);
        Ok(())
    });
    let mut child = started.map_err(|error| Ended::Fault(format!("git: {error}")))?;
    let status = cancel::wait(&mut child, || true).map_err(|unwaited| ended("git", unwaited))?;
    Ok(match status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(format!("{} ended with {status}", git::label(&args))),
    })
}

/// `predates_validator` reads `listing`, the whole standard output of a `git ls-tree -z --full-tree`
/// of one commit at `ledger` and at [`VALIDATOR`]. It returns `Ok(true)` when `listing` consists of
/// a single regular-file record for `ledger`. It returns `Ok(false)` for every other well-formed
/// listing.
///
/// # Errors
///
/// `predates_validator` rejects truncated or malformed records. Each record requires a mode, a
/// kind and a full object id, followed by a tab, one of the two paths and a terminating NUL.
/// `predates_validator` rejects duplicate paths.
pub(super) fn predates_validator(listing: &str, ledger: &str) -> Result<bool, String> {
    let records = match listing.strip_suffix('\0') {
        Some(records) => records.split('\0').collect(),
        None if listing.is_empty() => Vec::new(),
        None => return Err("the listing ends short of a record's NUL".into()),
    };
    let (mut regular, mut validator) = (None, false);
    for record in records {
        let form = || format!("unexpected record {record:?}");
        let (meta, path) = record.split_once('\t').ok_or_else(form)?;
        let fields: Vec<&str> = meta.split(' ').collect();
        let file = match fields.as_slice() {
            ["100644" | "100755", "blob", id] if git::is_object_id(id) => true,
            ["120000", "blob", id] | ["040000", "tree", id] | ["160000", "commit", id]
                if git::is_object_id(id) =>
            {
                false
            }
            _ => return Err(form()),
        };
        let repeated = if path == ledger {
            regular.replace(file).is_some()
        } else if path == VALIDATOR {
            std::mem::replace(&mut validator, true)
        } else {
            return Err(form());
        };
        if repeated {
            return Err(format!("two records of {path}"));
        }
    }
    Ok(regular == Some(true) && !validator)
}

/// `listed` gives `read` the tree of `commit` at `paths`, listed with one
/// `git ls-tree -z --full-tree`, whose standard output goes to `file`, a new one.
///
/// # Errors
///
/// The inner error is a reason that refuses the row: Git exits other than 0, as it does where
/// this clone lacks a tree of `commit`, the output is unreadable, or `read` refuses
/// the listing. The outer error ends the push: `file` cannot be handed on, Git cannot
/// start, or the wait for Git gives no status.
fn listed<T>(
    environ: &Environ,
    file: File,
    commit: &Text,
    paths: &[&str],
    read: impl FnOnce(&str) -> Result<T, String>,
) -> Result<Result<T, String>, Ended> {
    let words = ["ls-tree", "-z", "--full-tree"].map(OsString::from);
    let paths = paths.iter().map(|path| format!("{LITERAL}{path}").into());
    let args: Vec<OsString> = words
        .into_iter()
        .chain([argument(commit), "--".into()])
        .chain(paths)
        .collect();
    let label = git::label(&args);
    let started = git::git_spawned(environ, |git| {
        git.args(&args)
            .stdin(Stdio::null())
            .stdout(file.try_clone()?)
            .process_group(0);
        Ok(())
    });
    let mut child = started.map_err(|error| Ended::Fault(format!("git: {error}")))?;
    let status = cancel::wait(&mut child, || true).map_err(|unwaited| ended("git", unwaited))?;
    if !status.success() {
        return Ok(Err(format!("{label} ended with {status}")));
    }
    Ok(comparison::text(file)
        .and_then(|listing| read(&listing))
        .map_err(|reason| format!("{label}: {reason}")))
}

fn base_results(
    environ: &Environ,
    top: &Path,
    arms: &Arms<'_>,
    check: Check,
    tip: &comparison::Report,
    label: &str,
) -> Result<Vec<String>, Ended> {
    cancel::check().map_err(Ended::Cancelled)?;
    let clock = Monotonic(Instant::now());
    let Arms {
        tip_tree,
        tip: head,
        base,
    } = *arms;
    let skipped = |why: &str| -> Result<Vec<String>, Ended> {
        say(&format!("pre-push: {label}: {why}, so {}", alone(check))).map_err(Ended::Stream)?;
        Ok(tip.refusals(&comparison::Report::empty(check)))
    };
    match in_history(environ, base, head)? {
        Ok(true) => (),
        Ok(false) => return skipped("the tip's history ends short of this commit"),
        Err(reason) => return Ok(vec![reason]),
    }
    let made = make_tree(tip_tree.parent()).map_err(|error| Ended::Stream(error.exit()))?;
    let tree = &made.tree.path;
    let run = || {
        // The markers are read of the two commits: what stands in a worktree can be a file that the
        // checkout left there and that the commit does not hold.
        let marker = check
            .row()
            .held
            .expect("each compared row names its marker file");
        let held = |listing: &str| Ok(lists(listing, marker));
        let (paths, contract) = ([marker, VALIDATOR], check == Check::Contract);
        let paths = if contract { &paths[..] } else { &paths[..1] };
        // The listings write into two files that are made in the new directory ahead of its first
        // child, and unlinked there: Git runs between the two, and can leave another directory at
        // the name by the second. Both listings end, and both files are closed, ahead of the add:
        // a network file system keeps an unlinked file that is still open as an entry of its
        // directory, and Git adds a worktree to an empty directory alone.
        let read = {
            let output = || {
                comparison::capture(tree).map_err(|error| Ended::Fault(format!("{label}: {error}")))
            };
            let (of_base, of_tip) = (output()?, output()?);
            let of_base = listed(environ, of_base, base, paths, |listing| {
                let predates = contract && predates_validator(listing, marker)?;
                Ok((held(listing)?, predates))
            })?;
            match of_base {
                Err(reason) => Err(reason),
                Ok((_, true)) => Ok(Some(format!(
                    "this commit's tree holds {marker} and no entry at {VALIDATOR}"
                ))),
                Ok((true, _)) => Ok(None),
                Ok((false, _)) => listed(environ, of_tip, head, &[marker], held)?.map(|adds| {
                    adds.then(|| format!("the tip adds {marker} to this commit's tree"))
                }),
            }
        };
        match add(environ, &made, base) {
            Err(Ended::Git(error)) => {
                return Ok(vec![format!("checkout failed: {error}")]);
            }
            added => added?,
        }
        match read {
            Err(reason) => return Ok(vec![reason]),
            Ok(Some(why)) => return skipped(&why),
            Ok(None) => (),
        }
        // The question stands behind each Git child of the base's worktree, directly ahead of what
        // is built and written there.
        if let Some(why) = unready(environ, &made, base)? {
            return Ok(vec![why]);
        }
        if let Err(reason) = private_build(top, tree, base)? {
            return Ok(vec![reason]);
        }
        let file =
            comparison::capture(tree).map_err(|error| Ended::Fault(format!("{label}: {error}")))?;
        let argv = check.row().argv;
        let started = git::spawned(environ, argv[0], |cmd| {
            cmd.args(&argv[1..])
                .current_dir(tree)
                .process_group(0)
                .stdout(file.try_clone()?);
            if check == Check::Judges {
                judge_profile(cmd);
                let target = tree.join(TOOLS_TARGET);
                cmd.env("CARGO_TARGET_DIR", &target)
                    .env("CARGO_BUILD_BUILD_DIR", &target)
                    .env("CARGO_CACHE_RUSTC_INFO", "0");
            }
            Ok(())
        });
        let mut child = started.map_err(|error| Ended::Fault(format!("{label}: {error}")))?;
        let code = cancel::comparison(&mut child).map_err(|why| ended(label, why))?;
        say(&format!("pre-push: {}", took(label, &clock))).map_err(Ended::Stream)?;
        let read =
            comparison::text(file).and_then(|text| comparison::report(check, &text, Some(code)));
        let failures = match read {
            Ok(report) => {
                let kind = if check == Check::Contract {
                    "findings"
                } else {
                    "failing cases"
                };
                say(&format!(
                    "pre-push: {label}: {kind}: tip {}, base {}",
                    tip.count(),
                    report.count()
                ))
                .map_err(Ended::Stream)?;
                for item in tip.standing(&report) {
                    say(&format!("pre-push: {label}: on the base as well: {item}"))
                        .map_err(Ended::Stream)?;
                }
                tip.refusals(&report)
            }
            Err(error) => vec![error],
        };
        Ok(failures)
    };
    let (remove, clear) = removals(environ, &made, base);
    cleared(run(), tree, base, say, remove, clear, || ()).map_err(Ended::Stream)
}

fn configured(place: &Place, tree: &Path, tip: &Text) -> Result<(), Ended> {
    for at in place.lineage() {
        for name in TOOLCHAIN_FILES.iter().filter(|name| **name != ".cargo") {
            let entry = at.join(name);
            let line = if at == place.top() {
                differs(&entry, &tree.join(name)).then(|| {
                    format!(
                        "the working copy's {name} differs from the tip's; the row's build reads \
                         the working copy's configuration beside the tip's"
                    )
                })
            } else {
                let stands = match fs::symlink_metadata(&entry) {
                    Ok(_) => true,
                    Err(error) => !ignored(&error),
                };
                stands.then(|| {
                    format!(
                        "{} stands above the tip's worktree, where the row's Cargo and rustup \
                         look for configuration",
                        shown(&entry)
                    )
                })
            };
            if let Some(line) = line {
                let said = say(&format!("pre-push: {}: {line}", short(tip)));
                cancel::check().map_err(Ended::Cancelled)?;
                said.map_err(Ended::Stream)?;
            }
        }
    }
    Ok(())
}

fn unrunnable(check: Check, linux: bool) -> Option<&'static str> {
    match check {
        _ if linux => None,
        Check::SelectTests => {
            Some("the test selection's check runs on Linux alone, so this host does not run it")
        }
        Check::Admit => Some(
            "the admission runs on Linux alone, so this host does not run it; run the announced admission command at the same tip on Linux, keeping its base argument",
        ),
        Check::HostStop => Some(
            "the host stop controller's cases run on Linux alone, so this host runs none of them; the workspace job runs them",
        ),
        Check::Gameday => Some(
            "the game-day judge's cases run on Linux alone, so this host runs none of them; the workspace job runs them with every case of the crate once its workflow is enabled, and no CI job runs them until then",
        ),
        Check::Suite => {
            Some("the suite tool's cases run on Linux alone, so this host runs none of them")
        }
        Check::TlaCheck => Some(
            "the hook runs the TLC runner library's cases on Linux alone, so this host runs none of them",
        ),
        Check::CellStarts => Some(
            "the hook runs the cell start scan's cases on Linux alone, so this host runs none of them",
        ),
        Check::Replay => {
            Some("the chaos receipt replay runs on Linux alone, so this host does not run it")
        }
        Check::Judges => {
            Some("the chaos judges' cases run on Linux alone, so this host runs none of them")
        }
        Check::Reconcile => {
            Some("the Verus reconciliation runs on Linux alone, so this host does not run it")
        }
        Check::Links => Some("the links check runs on Linux alone, so this host does not run it"),
        Check::LinksSelfTest => Some(
            "the links check's cases run on Linux alone, so this host runs none of them; the workspace job runs them with every case of the crate once its workflow is enabled, and no CI job runs them until then",
        ),
        Check::Contract => None,
    }
}

/// `advice` is what a failed run of `check` asks of the writer. Where the check's command exits other
/// than 0, the sentence follows the command in the push's list of failures.
fn advice(check: Check) -> Option<&'static str> {
    match check {
        Check::TlaCheck => Some(
            "check the TLC registry, model inputs and recorded answers against the runner and judge",
        ),
        _ => None,
    }
}

/// `placed` identifies rows that run Cargo on this host.
fn placed(check: Check, linux: bool) -> bool {
    check.row().tools_target && unrunnable(check, linux).is_none()
}

/// Checkouts whose `target` paths resolve to the same directory contend for the same lock. A lock
/// refusal carries a reason and fails the row; every other failure carries the push's exit code.
fn row_lock(target: &Path, tip: &Text) -> Result<Result<Held, String>, Exit> {
    let path = target.join(LOCK);
    let waiting = || {
        say(&format!(
            "pre-push: {}: waiting for the lock {}, which another push that builds into its \
             directory, or a process such a push started, holds",
            short(tip),
            shown(&path)
        ))
    };
    match lock::take(&path, waiting) {
        Ok(held) => Ok(Ok(held)),
        Err(Unheld::Refused(reason)) => Ok(Err(reason)),
        Err(Unheld::Cancelled(code)) => Err(code),
        Err(Unheld::Unsaid(code)) => Err(cancel::check().map_or_else(|signal| signal, |()| code)),
        Err(Unheld::Fault(message)) => Err(fail(&format!("{NAME}: {message}"), 1)),
    }
}

/// `refusal` is why a `tools_target` row fails before Cargo starts, or `None`. `lstat` decides the
/// kind of the tip's root `Cargo.toml` and `Cargo.lock`, so a link there fails the row whatever file it
/// names: from the worktree a link can name a file of the working copy. A regular root manifest that
/// declares no workspace still lets Cargo search the directories above the worktree for a workspace
/// root.
///
/// # Errors
///
/// [`Place::faults`] fails, or an `lstat` of the manifest or of the lockfile fails with an error for
/// which [`ignored`] is false.
fn refusal(
    place: &Place,
    tree: &Path,
    target: &Path,
    reading: Reading,
) -> Result<Option<String>, Ended> {
    if let Mapping::Indistinct { overflow } = reading.mapping {
        let named = overflow.map_or_else(
            || "/proc/sys/kernel/overflowuid cannot be read".to_owned(),
            |id| format!("kernel.overflowuid is {id}, the id root or you read as"),
        );
        return Ok(Some(format!(
            "the row cannot tell which owner root or an unmapped account reads as in this user \
             namespace ({named}), so it cannot judge the directories above the tip's worktree; \
             push from a host or a user namespace that maps your user id and where the ids differ"
        )));
    }
    if reading.blind() {
        return Ok(Some(
            "the row can read neither /proc/self/uid_map nor /proc/sys/kernel/overflowuid, so it \
             cannot tell whether a directory above the tip's worktree that reads as owned by 0 is \
             root's; push from a sandbox that lets the tool read one of the two files"
                .to_owned(),
        ));
    }
    let faults = place
        .faults(real_uid(), reading)
        .map_err(|error| Ended::Fault(format!("{}: {}", shown(error.path()), error.error())))?;
    if let Some(sentence) = place::sentence(place.top(), &faults) {
        return Ok(Some(sentence));
    }
    if place.nested() {
        return Ok(Some(format!(
            "the worktree {} stands inside the build directory {}, where Cargo records a source \
             file by its path; make {} a directory of its own beside {OWN}",
            shown(tree),
            shown(place.build()),
            shown(target)
        )));
    }
    let kind = |name: &str| {
        let path = tree.join(name);
        match fs::symlink_metadata(&path) {
            Ok(found) => Ok(Some(found)),
            Err(error) if ignored(&error) => Ok(None),
            Err(error) => Err(Ended::Fault(format!("{}: {error}", shown(&path)))),
        }
    };
    let manifest = kind("Cargo.toml")?;
    if manifest.as_ref().is_some_and(fs::Metadata::is_symlink) {
        return Ok(Some(
            "the tip's Cargo.toml is a link, and Cargo would read the file the link names in \
             place of a manifest the tip holds"
                .to_owned(),
        ));
    }
    if !manifest.is_some_and(|found| found.is_file()) {
        return Ok(Some(
            "the tip holds no Cargo.toml at its top, and Cargo would build the workspace of the \
             checkout above the worktree"
                .to_owned(),
        ));
    }
    if kind("Cargo.lock")?.is_some_and(|found| found.is_symlink()) {
        return Ok(Some(
            "the tip's Cargo.lock is a link, and Cargo would read the file the link names in \
             place of a lockfile the tip holds"
                .to_owned(),
        ));
    }
    let bytes = place.build().as_os_str().as_bytes();
    if std::str::from_utf8(bytes).is_err() {
        return Ok(Some(format!(
            "the path of the build directory {} is no UTF-8 text, which Cargo requires of a build \
             directory; link {} to a directory whose path is UTF-8",
            shown(place.build()),
            shown(target)
        )));
    }
    if bytes.contains(&b'{') || bytes.contains(&b'}') {
        return Ok(Some(format!(
            "{} holds a brace, which Cargo reads in a build directory as a template",
            shown(place.build())
        )));
    }
    Ok(None)
}

/// Exclusive creation preserves the tip's tracked `Cargo.lock`.
///
/// # Errors
///
/// For a lockfile I/O error, `Ended::Fault` identifies the affected path.
fn copy_lock(top: &Path, tree: &Path) -> Result<(), Ended> {
    let fault = |path: &Path, error: &io::Error| Ended::Fault(format!("{}: {error}", shown(path)));
    let source = top.join("Cargo.lock");
    let opened =
        ownership::open_regular(&source).map_err(|error| fault(error.path(), error.error()))?;
    let Opened::File(mut file) = opened else {
        return Ok(());
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| fault(&source, &error))?;
    let target = tree.join("Cargo.lock");
    let mut copy = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
    {
        Ok(copy) => copy,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(()),
        Err(error) => return Err(fault(&target, &error)),
    };
    copy.write_all(&bytes)
        .map_err(|error| fault(&target, &error))
}

/// `differs` reads up to one byte past [`CONFIGURATION_LIMIT`] through the same descriptor to detect oversized files.
/// An unreadable file, a non-regular entry and an oversized file each count as differing.
fn differs(ours: &Path, theirs: &Path) -> bool {
    let read = |path: &Path| match ownership::open_regular(path) {
        Ok(Opened::Absent) => Some(None),
        Ok(Opened::File(file)) => {
            let mut bytes = Vec::new();
            let read = file
                .take(CONFIGURATION_LIMIT + 1)
                .read_to_end(&mut bytes)
                .ok()?;
            (u64::try_from(read).ok()? <= CONFIGURATION_LIMIT).then_some(Some(bytes))
        }
        Ok(Opened::Other) | Err(_) => None,
    };
    match (read(ours), read(theirs)) {
        (Some(ours), Some(theirs)) => ours != theirs,
        _ => true,
    }
}

/// `ended` is how a run of `program` ended where [`cancel::wait`] gave no status.
pub(super) fn ended(program: &str, unwaited: Unwaited) -> Ended {
    match unwaited {
        Unwaited::Cancelled(code) => Ended::Cancelled(code),
        Unwaited::Unstopped(code, error) => Ended::Unstopped(code, format!("{program}: {error}")),
        Unwaited::Failed(error) => Ended::Fault(format!("{program}: {error}")),
    }
}

/// A reader of one of Git's output streams: the stream's bytes to its end, or the read's error.
type Reader = thread::JoinHandle<io::Result<Vec<u8>>>;

/// `add` runs `git -c core.sparseCheckout=false worktree add --quiet --detach <tree> <tip>`, reading
/// its two output streams to their ends on threads of their own. The option has Git check out each
/// file of the commit also where the caller's checkout is sparse: Git gives a new worktree the
/// sparse patterns of the one that it is added from, and the comparison of [`departed`] asks for
/// each file that the commit lists. The leader stays unreaped until it has ended and both streams have
/// reached their ends, so a signal recorded while a process of the add's group holds a stream still stops
/// that group. A successful add whose standard output is not UTF-8 is a refusal. Behind a successful
/// add the directory that Git keeps for the worktree is read, by [`Worktree::registered`], ahead of the
/// first check in it.
fn add(environ: &Environ, added: &Worktree, tip: &Text) -> Result<(), Ended> {
    let tip = argument(tip);
    let args = [
        OsStr::new("-c"),
        "core.sparseCheckout=false".as_ref(),
        "worktree".as_ref(),
        "add".as_ref(),
        "--quiet".as_ref(),
        "--detach".as_ref(),
        added.tree.path.as_os_str(),
        &tip,
    ];
    let started = git::git_spawned(environ, |git| {
        git.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        Ok(())
    });
    let mut child = started.map_err(|error| Ended::Fault(format!("git: {error}")))?;
    let readers = drain(child.stdout.take())
        .and_then(|stdout| drain(child.stderr.take()).map(|stderr| (stdout, stderr)));
    let (stdout, stderr) = match readers {
        Ok(readers) => readers,
        Err(error) => return Err(undrained(&error, cancel::stop(&mut child, false))),
    };
    let status = cancel::wait(&mut child, || stdout.is_finished() && stderr.is_finished())
        .map_err(unadded)?;
    let stdout = drained(stdout)?;
    let stderr = drained(stderr)?;
    if status.success() {
        // An add that passed has registered the worktree, whatever its output reads as.
        let registered = added.registered().map(drop);
        String::from_utf8(stdout).map_err(|error| {
            Ended::Git(GitError::NotUtf8(format!("{}: {error}", git::label(&args))))
        })?;
        return registered.map_err(|unread| {
            let (path, error) = (shown(unread.path()), unread.error());
            Ended::Fault(format!("{path}: {error}"))
        });
    }
    Err(Ended::Git(git::failed(&args, &stderr)))
}

pub(super) fn unadded(unwaited: Unwaited) -> Ended {
    match ended("git", unwaited) {
        Ended::Unstopped(code, message) => Ended::Unadded(code, message),
        ended => ended,
    }
}

/// `undrained` is how the add ends whose reader failed to start with `error`, where the stop of Git
/// that followed gave `stopped`. Behind a stop that failed, Git may still write the worktree, so the
/// add ends as [`Ended::Unadded`] with exit 1 and the worktree stays.
pub(super) fn undrained(error: &io::Error, stopped: io::Result<()>) -> Ended {
    match stopped {
        Ok(()) => Ended::Fault(format!("git: {error}")),
        Err(stopped) => Ended::Unadded(
            1,
            format!("git: {error}; the stop that followed failed: {stopped}"),
        ),
    }
}

/// `drain` reads `stream` to its end on a thread of its own.
///
/// # Errors
///
/// The stream is missing, or the thread cannot start.
fn drain(stream: Option<impl Read + Send + 'static>) -> io::Result<Reader> {
    let mut stream = stream.ok_or_else(|| io::Error::other("a captured stream is missing"))?;
    thread::Builder::new().spawn(move || {
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).map(|_| bytes)
    })
}

/// `drained` joins a reader of `drain` that has finished.
///
/// # Errors
///
/// The read failed, or the reader panicked.
fn drained(reader: Reader) -> Result<Vec<u8>, Ended> {
    match reader.join() {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(error)) => Err(Ended::Fault(format!("git: {error}"))),
        Err(_) => Err(Ended::Fault(
            "git: a reader of Git's output panicked".to_owned(),
        )),
    }
}

/// `remove` runs `git worktree remove --force --force` on `tree` in its own process group. It returns
/// whether Git started and the wait for its output returned and, when the removal fails, the line
/// `pre-push: could not remove worktree <tree>: <reason>`.
/// `remove` converts CRLF and CR in Git's standard error to LF; for an error starting or waiting for Git it
/// formats `GitError::Start(error)`. It trims either reason.
fn remove(environ: &Environ, tree: &Path) -> (bool, Option<String>) {
    let args = [
        OsStr::new("worktree"),
        "remove".as_ref(),
        "--force".as_ref(),
        "--force".as_ref(),
        tree.as_os_str(),
    ];
    let started = git::git_spawned(environ, |git| {
        git.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        Ok(())
    });
    let ran = started.and_then(Child::wait_with_output);
    let (reason, started) = match ran {
        Ok(output) if output.status.success() => return (true, None),
        Ok(output) => (
            crate::text::newlines(String::from_utf8_lossy(&output.stderr).into_owned()),
            true,
        ),
        Err(error) => (GitError::Start(error).to_string(), false),
    };
    let line = format!(
        "pre-push: could not remove worktree {}: {}",
        shown(tree),
        strip_str(&reason)
    );
    (started, Some(line))
}

/// `reason` is what `stray` says of a worktree, in the words of the tool's lines. An entry's name can
/// hold a line feed, and each of those lines is one, so a character of the name that is not printable
/// is written as its escape.
fn reason(stray: &Stray) -> String {
    let shown = |path: &Path| escaped(&shown(path).to_string());
    match stray {
        Stray::Crossed(entry) => format!(
            "{} stands on another file system, whose files the removal would take",
            shown(entry)
        ),
        Stray::Moved(entry) => format!(
            "another entry stands at {} than the directory that was made there, and the removal \
             would take what that name leads to",
            shown(entry)
        ),
        Stray::Gone(entry) => format!("nothing stands at {} by now", shown(entry)),
        Stray::Parted(entry, named) => format!(
            "{} no longer joins the worktree to the directory that Git keeps for it and names {}",
            shown(entry),
            shown(named)
        ),
        Stray::Unread(unread) => {
            let (path, error) = (shown(unread.path()), unread.error());
            format!("{path} cannot be read: {error}")
        }
    }
}

/// `removals` returns the two removals of the worktree `added` of `tip` that [`cleared`] runs: Git's,
/// by [`remove`], and the recursive one of the directory behind it. Neither asks what it takes, so the
/// first asks [`strayed`] ahead of both. The second runs only behind a first whose question passed
/// and whose Git failed, and only on the directory that was made: a worktree that Git has removed
/// leaves its name to the next one that is made. A look at that name that fails is the second's
/// error, since it shows no removal. Where a directory of another device stands in the
/// worktree, as one of a file system that a
/// check mounted there does, or in the directory that Git keeps for it, where another entry stands at
/// the name of either than the directory that
/// was made there, as where a check moved it and left a link through which Git's removal would go, and
/// where one of the two cannot be read to tell, neither removes a file. The worktree stays whole
/// and registered, and the first returns [`stays_line`] with that entry as the line that
/// `cleared` writes, or [`parted_line`] where one of the two files that join the worktree to Git's
/// directory leads elsewhere. A worktree that stays leaves the exit of the hook as it is: the results of
/// the checks decide it.
pub(super) fn removals<'a>(
    environ: &'a Environ,
    added: &'a Worktree,
    tip: &'a Text,
) -> (
    impl FnOnce() -> (bool, Option<String>),
    impl FnOnce() -> io::Result<()>,
) {
    let tree = &added.tree.path;
    let failed = Rc::new(Cell::new(false));
    let left = Rc::clone(&failed);
    let first = move || {
        let Some(stray) = strayed(None, added, false) else {
            let (started, unremoved) = remove(environ, tree);
            left.set(unremoved.is_some());
            return (started, unremoved);
        };
        let line = match &stray {
            Stray::Parted(..) => parted_line(tree, tip, &reason(&stray)),
            _ => stays_line(tree, tip, &reason(&stray)),
        };
        (true, Some(line))
    };
    let second = move || {
        let look = || added.tree.found().map_err(|unread| unread.into_error());
        match failed.get() && look()? == Some(true) {
            true => fs::remove_dir_all(tree),
            false => Ok(()),
        }
    };
    (first, second)
}

/// Why a scratch parent is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Exposure {
    /// The path's last directory reads as owned by the user id in the field, and
    /// [`Mapping::foreign`] holds for that id. The walk gives `/` as [`Exposure::Planted`].
    Owned(u32),
    /// The directory's mode gives its group or every user write access, and it has no sticky bit.
    Writable,
    /// A link on the way that [`planted`] holds for.
    Linked,
    /// A directory on the way that [`barred`] holds for.
    Planted,
    /// A directory looked up in a sticky directory that its group or every user can write, where
    /// [`other_mount`] holds for the two.
    Crossed,
    /// The kernel may resolve a procfs link along the path to a target that differs from the path in
    /// the link text.
    Procfs,
    /// [`linked`] returns `Unprobed` when at least one filesystem query fails and every successful
    /// query reports a filesystem other than procfs.
    Unprobed,
    /// When [`MOUNTS`] lists `idmapped` for the entry's mount, the owner reported through that mount
    /// can differ from the owner the filesystem stores.
    Mapped,
    /// [`remapped`] requires a newline-terminated [`MOUNTS`] listing with exactly one line for the
    /// entry's mount id and a sixth field followed later on that line by `-` and the filesystem's
    /// type. It returns `Unlisted` otherwise.
    Unlisted,
    /// The kernel answered the entry's `statx` call with the error number in the field, `EPERM` or
    /// `EACCES`, so the entry's mount is unread.
    Denied(i32),
    Served {
        mount: u64,
        maker: Option<u32>,
    },
    /// A FUSE mount under a map of user ids that is read and is not the initial namespace's one line:
    /// the listing gives the maker's id as the mount's user namespace shows it.
    Unplaced {
        mount: u64,
    },
    /// A FUSE mount where [`MAP`] cannot be read or parsed, so the tool cannot tell whether the pusher's
    /// ids are the host's, in the initial user namespace too.
    Unmapped {
        mount: u64,
    },
}

/// [`OVERFLOW`] and [`MAP`] identify how unmapped owners appear in the process's user namespace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mapping {
    /// [`mapping`] returns `Unread` when reading or parsing [`MAP`] fails.
    Unread,
    /// [`Reading::owners`] gives `Unverified` for `Unread` on Linux unless the owner of [`OVERFLOW`]
    /// reads as 0.
    Unverified,
    /// The map is the single line `0 0 4294967295`, the map of the initial namespace.
    Whole,
    /// The map covers every id from 0 to [`LARGEST`] in two or more lines, and the owner of
    /// [`OVERFLOW`] reads as 0.
    Covering,
    /// An entry with an unmapped owner id reports `overflow` as its owner id.
    Partial { overflow: u32, root: Root },
    /// An entry with an unmapped owner id reports `overflow` as its owner id. Root's entries or the
    /// real user's report the same id.
    /// `overflow` is `None` when [`OVERFLOW`] supplies no id.
    Indistinct { overflow: Option<u32> },
}

/// The owner of the opened [`OVERFLOW`] file shows how the initial namespace's root appears.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Root {
    Zero,
    /// The file's owner reads as the overflow id, which the map excludes.
    Overflow,
    /// The file's owner reads as another id, or as an overflow id that the map covers.
    Other,
}

impl Mapping {
    fn unmapped(self, owner: u32) -> Option<bool> {
        match self {
            Self::Unread | Self::Unverified | Self::Whole | Self::Covering => None,
            Self::Partial { overflow, root } => {
                (owner == overflow).then_some(root == Root::Overflow)
            }
            Self::Indistinct { overflow } => overflow.is_none_or(|id| id == owner).then_some(false),
        }
    }

    pub(super) fn foreign(self, owner: u32, user: u32) -> bool {
        let zero = match self {
            Self::Unread | Self::Whole | Self::Covering => true,
            Self::Partial { root, .. } => root == Root::Zero,
            Self::Unverified | Self::Indistinct { .. } => false,
        };
        self.unmapped(owner).is_some() || !(owner == user || owner == 0 && zero)
    }
}

/// What the host stop row reads of the process's user namespace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Reading {
    pub(super) mapping: Mapping,
    /// The reported owner of the opened [`OVERFLOW`] file, which the initial namespace's root owns, or
    /// `None` if the read fails or the bytes contain invalid UTF-8.
    pub(super) root: Option<u32>,
    /// The ID read from [`OVERFLOW_GROUP`], if available.
    pub(super) group: Option<u32>,
}

impl Reading {
    /// On Linux, when both [`MAP`] and [`OVERFLOW`] are unread, a reported owner of 0 is ambiguous: it
    /// may represent the initial namespace's root or another owner.
    pub(super) fn blind(self) -> bool {
        cfg!(target_os = "linux") && self.mapping == Mapping::Unread && self.root.is_none()
    }

    /// `foreign` is the row's owner test of a directory outside the checkout. Under
    /// [`Mapping::Unread`] on Linux an owner that reads as 0 is root's only where the owner of
    /// [`OVERFLOW`] also reads as 0.
    pub(super) fn foreign(self, owner: u32, user: u32) -> bool {
        self.owners().foreign(owner, user)
    }

    pub(super) fn owners(self) -> Mapping {
        let unverified =
            cfg!(target_os = "linux") && self.mapping == Mapping::Unread && self.root != Some(0);
        if unverified {
            Mapping::Unverified
        } else {
            self.mapping
        }
    }

    pub(super) fn indistinct_group(self, group: u32) -> bool {
        cfg!(target_os = "linux") && self.group.is_none_or(|overflow| overflow == group)
    }
}

/// A foreign owner can grant itself write and search permission on the scratch parent, so any mode
/// leaves the parent exposed.
pub(super) fn exposed(owner: u32, mode: u32, user: u32, mapping: Mapping) -> Option<Exposure> {
    if mapping.foreign(owner, user) {
        Some(Exposure::Owned(owner))
    } else {
        writable(mode).then_some(Exposure::Writable)
    }
}

/// `writable` holds for a mode with a group or other write bit and no sticky bit, the mode test of the
/// scratch parent and of each directory above it.
pub(super) fn writable(mode: u32) -> bool {
    mode & SHARED != 0 && mode & STICKY == 0
}

/// `other_mount` holds unless `above` and `level`, the mount ids read for a directory and for a
/// directory looked up in it, are one id. `None` is an id that the kernel did not report, which shows
/// no common mount.
fn other_mount(above: Option<u64>, level: Option<u64>) -> bool {
    above.is_none() || above != level
}

/// `owner` identifies the link's owner; `holder` is the parent directory's mode.
pub(super) fn planted(owner: u32, holder: u32, user: u32, mapping: Mapping) -> bool {
    holder & SHARED != 0 && mapping.foreign(owner, user)
}

/// `owner` identifies the directory's owner; `holder` is the parent directory's mode.
/// `barred` holds for a directory whose owner is foreign. An owner that reads as the unmapped
/// overflow id passes under two conditions: root reads as that id too, and `holder` has neither a
/// group nor an other write bit.
pub(super) fn barred(owner: u32, holder: u32, user: u32, mapping: Mapping) -> bool {
    match mapping.unmapped(owner) {
        Some(root) => holder & SHARED != 0 || !root,
        None => mapping.foreign(owner, user),
    }
}

/// `mapping` reads the overflow id from `overflow` and the mapped ranges from `map`. `owner` is the
/// owner of [`OVERFLOW`] and `user` the real user's id.
pub(super) fn mapping(overflow: &str, map: Option<&str>, owner: u32, user: u32) -> Mapping {
    let overflow = overflow_id(overflow);
    if overflow.is_some_and(|id| id == 0 || id == user) {
        return Mapping::Indistinct { overflow };
    }
    let Some((ranges, initial)) = map.and_then(ranges) else {
        return Mapping::Unread;
    };
    let mapped: u64 = ranges.iter().map(|(_, length)| u64::from(*length)).sum();
    let whole = mapped > u64::from(LARGEST);
    let covers = |id: u32| {
        ranges
            .iter()
            .any(|(first, length)| id >= *first && id - first < *length)
    };
    match overflow {
        None if initial => Mapping::Whole,
        Some(_) if initial && owner == 0 => Mapping::Whole,
        Some(_) if whole && owner == 0 => Mapping::Covering,
        Some(id) if whole || covers(user) => Mapping::Partial {
            overflow: id,
            root: match owner {
                0 => Root::Zero,
                _ if owner == id && !covers(id) => Root::Overflow,
                _ => Root::Other,
            },
        },
        _ => Mapping::Indistinct { overflow },
    }
}

fn overflow_id(text: &str) -> Option<u32> {
    text.strip_suffix('\n')
        .and_then(number)
        .filter(|id| *id <= LARGEST)
}

fn number(text: &str) -> Option<u32> {
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let plain = text == "0" || !text.starts_with('0');
    (digits && plain).then(|| text.parse().ok()).flatten()
}

/// Each line of `map` holds a range's first id inside the namespace, its first id outside and its
/// length. The kernel requires nonoverlapping ranges in both id spaces. The returned flag is true
/// when the map is the one line `0 0 4294967295`.
fn ranges(map: &str) -> Option<(Vec<(u32, u32)>, bool)> {
    if map.is_empty() {
        return Some((Vec::new(), false));
    }
    let (mut inside, mut outside) = (Vec::new(), Vec::new());
    for (count, line) in map.strip_suffix('\n')?.split('\n').enumerate() {
        if count >= MAP_LINES {
            return None;
        }
        let mut fields = line.split(' ').filter(|field| !field.is_empty());
        let mut field = || fields.next().and_then(number);
        let (first, lower, length) = (field()?, field()?, field()?);
        if fields.next().is_some() {
            return None;
        }
        inside.push((first, length));
        outside.push((lower, length));
    }
    let initial = inside == [(0, u32::MAX)] && outside == inside;
    (disjoint(&mut inside) && disjoint(&mut outside)).then_some((inside, initial))
}

fn disjoint(ranges: &mut [(u32, u32)]) -> bool {
    ranges.sort_unstable();
    let mut free = 0;
    ranges.iter().all(|(first, length)| {
        let (first, length) = (u64::from(*first), u64::from(*length));
        let apart = length > 0 && first >= free;
        free = first + length;
        apart && free <= u64::from(LARGEST) + 1
    })
}

pub(super) fn host_reading() -> Reading {
    row_reading(kernel(under(pinned(Path::new(PROC)))), real_uid())
}

fn row_reading(file: impl Fn(&str, u64) -> Option<(Vec<u8>, u32)>, user: u32) -> Reading {
    let group = file(OVERFLOW_GROUP, OVERFLOW_LIMIT)
        .and_then(|(bytes, _)| String::from_utf8(bytes).ok())
        .and_then(|text| overflow_id(&text));
    Reading {
        group,
        ..reading(file, user)
    }
}

fn reading(file: impl Fn(&str, u64) -> Option<(Vec<u8>, u32)>, user: u32) -> Reading {
    let text = |name, limit| {
        let (bytes, owner) = file(name, limit)?;
        Some((String::from_utf8(bytes).ok()?, owner))
    };
    let overflow = text(OVERFLOW, OVERFLOW_LIMIT);
    let root = overflow
        .as_ref()
        .filter(|(text, _)| overflow_id(text).is_some())
        .map(|(_, owner)| *owner);
    let (overflow, owner) = overflow.unwrap_or_default();
    let map = text(MAP, MAP_LIMIT).map(|(map, _)| map);
    Reading {
        mapping: mapping(&overflow, map.as_deref(), owner, user),
        root,
        group: None,
    }
}

/// [`on_procfs`] checks the same descriptor that [`content`] reads, so replacing the path cannot
/// redirect the read.
fn kernel(open: impl Fn(&str) -> Option<File>) -> impl Fn(&str, u64) -> Option<(Vec<u8>, u32)> {
    move |name, limit| {
        let file = open(name).filter(on_procfs)?;
        content(file, limit)
    }
}

/// `pinned` accepts `root` only as the root directory of a procfs, whose inode number is 1.
/// `O_NOFOLLOW` leaves a final symlink unresolved, so `O_DIRECTORY` rejects it.
#[cfg(target_os = "linux")]
fn pinned(root: &Path) -> Option<File> {
    use std::os::unix::fs::OpenOptionsExt;

    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let top = OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(root)
        .ok()?;
    let root = on_procfs(&top) && top.metadata().is_ok_and(|found| found.ino() == 1);
    root.then_some(top)
}

#[cfg(not(target_os = "linux"))]
fn pinned(_: &Path) -> Option<File> {
    None
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    Directory,
    Probe,
    Read,
}

#[cfg(target_os = "linux")]
impl Open {
    /// The flags of the `openat` for this kind: each leaves a last name that is a link unfollowed.
    fn flags(self) -> libc::c_int {
        let kind = match self {
            Self::Directory => libc::O_PATH | libc::O_DIRECTORY,
            Self::Probe => libc::O_PATH,
            Self::Read => libc::O_NONBLOCK | libc::O_NOCTTY,
        };
        kind | libc::O_NOFOLLOW | libc::O_CLOEXEC
    }
}

/// `opened` resolves a relative `name` from `dir`, or from the working directory when `dir` is
/// `None`. An absolute `name` starts at the filesystem root. `Open::Probe` returns a descriptor
/// for a final symlink; `Open::Directory` and `Open::Read` reject it.
#[cfg(target_os = "linux")]
fn opened(dir: Option<BorrowedFd<'_>>, name: &CStr, open: Open) -> io::Result<OwnedFd> {
    let dir = dir.map_or(libc::AT_FDCWD, |dir| dir.as_raw_fd());
    // SAFETY: `name` is NUL-terminated and outlives the call, and a descriptor in `dir` is open
    // for its borrow. Each flag set opens an existing entry, so `openat` takes only `dirfd`,
    // `path`, and `flags`.
    let fd = unsafe { libc::openat(dir, name.as_ptr(), open.flags()) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a return of 0 or more is a new descriptor that this call alone owns.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

#[cfg(target_os = "linux")]
fn open_at(dir: &File, name: &str, open: Open) -> Option<File> {
    let name = CString::new(name).ok()?;
    opened(Some(dir.as_fd()), &name, open).ok().map(File::from)
}

/// `link_text` resolves a relative `name` from `dir` and an absolute `name` from the filesystem
/// root. It reads the link text from `dir` itself when `name` is empty. `link_text` returns
/// `ENAMETOOLONG` when `readlinkat` fills the buffer of `limit` bytes because an exact fit and a
/// truncated text produce the same count.
#[cfg(target_os = "linux")]
fn link_text(dir: BorrowedFd<'_>, name: &CStr, limit: usize) -> io::Result<Vec<u8>> {
    link_bytes(limit, link_read(dir, name))
}

/// `link_read` is the read of the link `name` of `dir` into a buffer, as a count of bytes.
#[cfg(target_os = "linux")]
fn link_read(dir: BorrowedFd<'_>, name: &CStr) -> impl FnOnce(&mut [u8]) -> io::Result<usize> {
    move |text| {
        let (to, size) = (text.as_mut_ptr().cast(), text.len());
        // SAFETY: `name` is NUL-terminated and outlives the call, `dir` is open for its borrow, and
        // `to` is writable for `size` bytes.
        let read = unsafe { libc::readlinkat(dir.as_raw_fd(), name.as_ptr(), to, size) };
        usize::try_from(read).map_err(|_| io::Error::last_os_error())
    }
}

/// `walked_link` is the text that `read` gives for a link of the walk: [`LINK_TEXT_LIMIT`] bytes at
/// most.
#[cfg(target_os = "linux")]
fn walked_link(read: impl FnOnce(&mut [u8]) -> io::Result<usize>) -> io::Result<Vec<u8>> {
    link_bytes(LINK_TEXT_LIMIT + 1, read)
}

#[cfg(target_os = "linux")]
fn link_bytes(
    limit: usize,
    read: impl FnOnce(&mut [u8]) -> io::Result<usize>,
) -> io::Result<Vec<u8>> {
    let mut text = vec![0u8; limit];
    let read = read(&mut text)?;
    if read >= limit {
        return Err(io::Error::from_raw_os_error(libc::ENAMETOOLONG));
    }
    text.truncate(read);
    Ok(text)
}

/// `link_at` returns the text of the link `name` of `dir` where it holds fewer than 32 bytes of
/// UTF-8.
#[cfg(target_os = "linux")]
fn link_at(dir: &File, name: &str) -> Option<String> {
    let name = CString::new(name).ok()?;
    let text = link_text(dir.as_fd(), &name, 32).ok()?;
    String::from_utf8(text).ok()
}

/// The reader that `under` returns keeps the same starting directory even if `top` is renamed or replaced. It resolves
/// each component with `O_NOFOLLOW`, using the numeric PID read from that directory's `self` link
/// for `self`.
#[cfg(target_os = "linux")]
fn under(top: Option<File>) -> impl Fn(&str) -> Option<File> {
    let own = top.as_ref().and_then(|top| link_at(top, "self"));
    move |name| below(top.as_ref()?, name, own.as_deref(), procfs_file)
}

#[cfg(target_os = "linux")]
fn procfs_file(file: &File) -> bool {
    on_procfs(file) && file.metadata().is_ok_and(|found| found.is_file())
}

#[cfg(target_os = "linux")]
fn below(top: &File, name: &str, own: Option<&str>, kept: impl Fn(&File) -> bool) -> Option<File> {
    let mut parts = name.split('/').peekable();
    let mut at = None;
    while let Some(part) = parts.next() {
        let part = if part == "self" {
            own.filter(|own| number(own).is_some())?
        } else {
            part
        };
        let dir = at.as_ref().unwrap_or(top);
        if parts.peek().is_some() {
            at = Some(open_at(dir, part, Open::Directory)?);
        } else {
            open_at(dir, part, Open::Probe).filter(&kept)?;
            return open_at(dir, part, Open::Read).filter(&kept);
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
fn under(_: Option<File>) -> impl Fn(&str) -> Option<File> {
    |_| None
}

/// For a regular `file`, `content` returns the bytes read from the current offset and the owner UID
/// if the read succeeds within `limit` bytes.
fn content(file: File, limit: u64) -> Option<(Vec<u8>, u32)> {
    let owner = file.metadata().ok().filter(fs::Metadata::is_file)?.uid();
    let mut bytes = Vec::new();
    let read = file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (u64::try_from(read).ok()? <= limit).then_some((bytes, owner))
}

#[cfg(target_os = "linux")]
fn procfs(read: libc::c_int, found: libc::statfs) -> io::Result<bool> {
    if read == 0 {
        Ok(i128::from(found.f_type) == i128::from(libc::PROC_SUPER_MAGIC))
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn filesystem(file: &File) -> io::Result<bool> {
    let mut found = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `found` is writable for one `statfs`, and the descriptor is open for the borrow of `file`.
    let read = unsafe { libc::fstatfs(file.as_raw_fd(), found.as_mut_ptr()) };
    // SAFETY: the zeroed bytes are a valid `statfs`, which a `fstatfs` that returned 0 has filled.
    procfs(read, unsafe { found.assume_init() })
}

#[cfg(target_os = "linux")]
fn on_procfs(file: &File) -> bool {
    filesystem(file).unwrap_or(false)
}

#[cfg(not(target_os = "linux"))]
fn on_procfs(_: &File) -> bool {
    false
}

/// `on_procfs[0]` describes the holder's filesystem; `on_procfs[1]` describes the link's own
/// filesystem.
pub(super) fn linked(on_procfs: &[io::Result<bool>; 2]) -> Option<Exposure> {
    if on_procfs.iter().any(|read| matches!(read, Ok(true))) {
        Some(Exposure::Procfs)
    } else {
        on_procfs
            .iter()
            .any(Result::is_err)
            .then_some(Exposure::Unprobed)
    }
}

#[cfg(target_os = "linux")]
fn mount_id(held: BorrowedFd<'_>) -> io::Result<Option<u64>> {
    mount_id_with(held.as_raw_fd(), statx)
}

/// The mount id is kernel data. `DONT_SYNC` lets FUSE supply cached attributes for this request.
/// If the mount-ID lookup on `held` returns `ENOSYS`, `mount_id_with` probes syscall availability
/// with a null path and no flag on the working directory, a second descriptor: a kernel that has
/// the call answers that probe with another error, so a filter that answers `ENOSYS` for the
/// entry's descriptor or for the request's flags alone does not read as a kernel without the call.
#[cfg(target_os = "linux")]
fn mount_id_with(
    held: libc::c_int,
    mut query: impl FnMut(
        libc::c_int,
        Option<&CStr>,
        libc::c_int,
        libc::c_uint,
    ) -> io::Result<libc::statx>,
) -> io::Result<Option<u64>> {
    let flags = libc::AT_EMPTY_PATH | libc::AT_STATX_DONT_SYNC;
    match query(held, Some(c""), flags, libc::STATX_MNT_ID) {
        Ok(found) => Ok((found.stx_mask & libc::STATX_MNT_ID != 0).then_some(found.stx_mnt_id)),
        Err(error) if error.raw_os_error() == Some(libc::ENOSYS) => {
            let unavailable = query(libc::AT_FDCWD, None, 0, 0)
                .is_err_and(|error| error.raw_os_error() == Some(libc::ENOSYS));
            if unavailable { Ok(None) } else { Err(error) }
        }
        Err(error) => Err(error),
    }
}

// `syscall` takes each argument as a `c_long`, and `statx` passes it two pointers that way.
#[cfg(target_os = "linux")]
const _: () = assert!(
    size_of::<libc::c_long>() >= size_of::<*const libc::c_char>(),
    "this target's c_long is narrower than a pointer, so `syscall` would get a cut address"
);

// The x32 kernel reads 64-bit argument registers, and an x32 `c_long` holds 32 bits.
#[cfg(all(
    target_os = "linux",
    target_arch = "x86_64",
    target_pointer_width = "32"
))]
compile_error!(
    "the tools pass pointers to `syscall` as `c_long` words, which x32 makes narrower than the \
     kernel's argument registers"
);

/// `statx` calls the kernel's `statx` for `name` at the descriptor `dir`, which the caller holds
/// open across the call or gives as `AT_FDCWD`.
#[cfg(target_os = "linux")]
pub(crate) fn statx(
    dir: libc::c_int,
    name: Option<&CStr>,
    flags: libc::c_int,
    mask: libc::c_uint,
) -> io::Result<libc::statx> {
    let mut found = std::mem::MaybeUninit::<libc::statx>::zeroed();
    let path = name.map_or(std::ptr::null(), CStr::as_ptr);
    let to = found.as_mut_ptr();
    type Word = libc::c_long;
    // SAFETY: `path` is either null for the availability probe or a borrowed NUL-terminated string.
    // `dir` is an integer the kernel reads as a descriptor, and `to` is writable for one `statx`.
    // The arguments are long words for musl's `syscall`; the zero sixth word is unused by the
    // kernel's `statx`.
    let read = unsafe {
        libc::syscall(
            libc::SYS_statx,
            Word::from(dir),
            path as usize as Word,
            Word::from(flags),
            mask as Word,
            to as usize as Word,
            0 as Word,
        )
    };
    if read != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the zeroed bytes are a valid `statx`, and a call that returned 0 wrote the mask and
    // each field the mask names.
    Ok(unsafe { found.assume_init() })
}

/// `remapped` expects `mounts` in [`MOUNTS`] format, including the final newline. It uses line
/// feeds as record boundaries. A filesystem that emits an unescaped line feed followed by a
/// record-shaped continuation can make that continuation look like a genuine record, so the listing
/// alone does not show that a mount is attached: [`Walker::attached`] shows that by the mount's path.
pub(super) fn remapped(
    mounts: Option<&[u8]>,
    id: u64,
    user: u32,
    mapping: Mapping,
) -> Option<Exposure> {
    let mut listed = mounts
        .and_then(|text| text.strip_suffix(b"\n"))
        .into_iter()
        .flat_map(|text| text.split(|byte| *byte == b'\n'))
        .filter_map(|line| {
            let mut fields = line.split(|byte| *byte == b' ');
            let first = std::str::from_utf8(fields.next()?).ok().and_then(number);
            (first.map(u64::from) == Some(id)).then(|| {
                let options = fields.nth(4).filter(|options| !options.is_empty())?;
                let mut behind = fields.skip_while(|field| *field != b"-").skip(1);
                let kind = behind.next().filter(|kind| !kind.is_empty())?;
                Some((options, kind, behind.nth(1)))
            })
        });
    let named = |options: &[u8], name: &[u8]| {
        options
            .split(|byte| *byte == b',')
            .any(|option| option == name)
    };
    let maker = |options: Option<&[u8]>| {
        let mut ids = options?
            .split(|byte| *byte == b',')
            .filter_map(|option| option.strip_prefix(b"user_id="));
        let id = ids.next().filter(|_| ids.next().is_none())?;
        std::str::from_utf8(id).ok().and_then(number)
    };
    let served = |kind: &[u8]| {
        [&b"fuse"[..], b"fuseblk"].iter().any(|name| {
            kind.strip_prefix(*name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(b"."))
        })
    };
    match listed.next().flatten().filter(|_| listed.next().is_none()) {
        None => Some(Exposure::Unlisted),
        Some((options, ..)) if named(options, b"idmapped") => Some(Exposure::Mapped),
        Some((_, kind, _)) if served(kind) && mapping != Mapping::Whole => Some(match mapping {
            Mapping::Unread | Mapping::Unverified => Exposure::Unmapped { mount: id },
            _ => Exposure::Unplaced { mount: id },
        }),
        Some((_, kind, own)) if served(kind) => {
            let maker = maker(own);
            (!maker.is_some_and(|maker| maker == user || maker == 0))
                .then_some(Exposure::Served { mount: id, maker })
        }
        Some(_) => None,
    }
}

/// The result of [`finish_walk`] of a path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Walk {
    /// Every entry passed the walk's checks. The fields come from the walk's first status of the
    /// directory it reached. Where [`writable`] held for a status that a `..` step read for that
    /// directory, `mode` also holds each group and other write bit read and drops the sticky bit.
    Reached {
        device: u64,
        inode: u64,
        owner: u32,
        mode: u32,
    },
    /// The path names no directory, for the entry and the [`Gap`] given.
    Missing(PathBuf, Gap),
    /// The first link that [`planted`] holds for, the first directory that [`barred`] holds for, the
    /// first directory in which the walk looks up a name other than `..` while [`writable`] holds for
    /// its mode, or the first directory looked up in a sticky directory that others can write while
    /// [`other_mount`] holds for the two.
    Foreign(PathBuf, Exposure),
}

/// Why a path names no directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Gap {
    /// The entry is absent by [`ignored`].
    Absent,
    /// The walk encounters a regular file, socket, FIFO, block device, or character device.
    Other,
    /// The entry is the link read after [`MAX_LINKS`] others.
    Looped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Directory,
    Link,
    /// A regular file, socket, FIFO, block device, or character device.
    Other,
}

/// The status of one held entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Status {
    pub(super) kind: Kind,
    pub(super) owner: u32,
    pub(super) mode: u32,
    pub(super) device: u64,
    pub(super) inode: u64,
}

impl Status {
    fn identity(self) -> (u64, u64) {
        (self.device, self.inode)
    }

    fn of(found: &fs::Metadata) -> Self {
        let kind = if found.is_dir() {
            Kind::Directory
        } else if found.is_symlink() {
            Kind::Link
        } else {
            Kind::Other
        };
        Self {
            kind,
            owner: found.uid(),
            mode: found.mode(),
            device: found.dev(),
            inode: found.ino(),
        }
    }
}

/// Each read takes the entry token returned by `open`. The Linux backend holds all entry data
/// to the object named by that token's descriptor. The path backend uses saved status and
/// resolves link text by name.
pub(super) trait Entries {
    type Held;

    /// `open` holds the entry `name` of the directory `above`, or the path `name` when `above`
    /// is `None`. It returns a link as the link itself.
    fn open(&self, above: Option<&Self::Held>, name: &OsStr) -> io::Result<Self::Held>;

    fn status(&self, held: &Self::Held) -> io::Result<Status>;

    /// `mount` returns the id of the mount that `held` stands on, or `None` when the kernel
    /// reports none.
    fn mount(&self, held: &Self::Held) -> io::Result<Option<u64>>;

    fn procfs(&self, entry: &Self::Held) -> io::Result<bool>;

    /// `target` returns the text of the link `link`.
    fn target(&self, link: &Self::Held) -> io::Result<PathBuf>;

    /// `mount_at` returns the id of the mount that the entry which the absolute `path` names now
    /// stands on, a last name that is a link read as the link itself. This form opens the path as
    /// `open` does.
    fn mount_at(&self, path: &Path) -> io::Result<Option<u64>> {
        let held = self.open(None, path.as_os_str())?;
        self.mount(&held)
    }
}

#[cfg(target_os = "linux")]
pub(super) struct Kernel;

#[cfg(target_os = "linux")]
pub(super) struct Entry {
    file: File,
    opened: Open,
}

#[cfg(target_os = "linux")]
impl Entries for Kernel {
    type Held = Entry;

    /// The first open asks for a directory, which mounts an automount point at `name` and
    /// returns the mounted root. On `ENOTDIR` the second open returns the link or the file; a
    /// directory from it is an error of [`Kernel::status`].
    fn open(&self, above: Option<&Entry>, name: &OsStr) -> io::Result<Entry> {
        let name = CString::new(name.as_bytes())?;
        let above = above.map(|above| above.file.as_fd());
        directory_or_entry(|kind| opened(above, &name, kind).map(File::from))
    }

    /// A directory that the second open of [`directory_or_entry`] returned stands behind a
    /// directory attempt that answered `ENOTDIR`: its status is an error. The walk reads the
    /// entry's mount id before it asks for the status.
    fn status(&self, held: &Entry) -> io::Result<Status> {
        let found = Status::of(&held.file.metadata()?);
        if found.kind == Kind::Directory && held.opened == Open::Probe {
            return Err(io::Error::other(
                "the open that asks for a directory answered ENOTDIR for a directory, as a \
                 failed automount does",
            ));
        }
        Ok(found)
    }

    fn mount(&self, held: &Entry) -> io::Result<Option<u64>> {
        mount_id(held.file.as_fd())
    }

    fn procfs(&self, entry: &Entry) -> io::Result<bool> {
        filesystem(&entry.file)
    }

    fn target(&self, link: &Entry) -> io::Result<PathBuf> {
        let text = walked_link(link_read(link.file.as_fd(), c""))?;
        Ok(PathBuf::from(OsString::from_vec(text)))
    }

    /// The open of the last name asks for no directory, so it mounts nothing at an automount
    /// point. A path of [`PATH_LIMIT`] bytes or more, which the kernel takes as no one name, is
    /// opened name by name from a descriptor of `/` that this call opens, and through none the
    /// walk holds: the walk's links can lead to a path longer than the one it was given.
    fn mount_at(&self, path: &Path) -> io::Result<Option<u64>> {
        let named = |name: &OsStr| CString::new(name.as_bytes());
        if path.as_os_str().len() < PATH_LIMIT {
            let entry = opened(None, &named(path.as_os_str())?, Open::Probe)?;
            return mount_id(entry.as_fd());
        }
        let mut names = names(path);
        let mut entry = opened(None, c"/", Open::Directory)?;
        while let Some(name) = names.pop() {
            let kind = if names.is_empty() {
                Open::Probe
            } else {
                Open::Directory
            };
            entry = opened(Some(entry.as_fd()), &named(&name)?, kind)?;
        }
        mount_id(entry.as_fd())
    }
}

/// `directory_or_entry` asks `open` for a directory and, behind `ENOTDIR` alone, for the entry as
/// itself. The returned `Entry` records which open supplied the descriptor, and
/// [`Kernel::status`] refuses a directory that the second open returned.
#[cfg(target_os = "linux")]
fn directory_or_entry(mut open: impl FnMut(Open) -> io::Result<File>) -> io::Result<Entry> {
    let (file, opened) = match open(Open::Directory) {
        Err(error) if error.raw_os_error() == Some(libc::ENOTDIR) => {
            (open(Open::Probe)?, Open::Probe)
        }
        opened => (opened?, Open::Directory),
    };
    Ok(Entry { file, opened })
}

#[cfg(not(target_os = "linux"))]
use ByPath as Kernel;

/// The path backend saves each lookup's status for the walk and reads link targets by name.
#[cfg(any(test, not(target_os = "linux")))]
struct ByPath;

#[cfg(any(test, not(target_os = "linux")))]
impl Entries for ByPath {
    type Held = (PathBuf, Status);

    fn open(&self, above: Option<&Self::Held>, name: &OsStr) -> io::Result<Self::Held> {
        let mut path = above.map_or_else(|| PathBuf::from(name), |above| above.0.join(name));
        let found = Status::of(&fs::symlink_metadata(&path)?);
        if name == ".." {
            path.pop();
            path.pop();
        }
        Ok((path, found))
    }

    fn status(&self, held: &Self::Held) -> io::Result<Status> {
        Ok(held.1)
    }

    fn mount(&self, _: &Self::Held) -> io::Result<Option<u64>> {
        Ok(None)
    }

    fn procfs(&self, _: &Self::Held) -> io::Result<bool> {
        Ok(false)
    }

    fn target(&self, link: &Self::Held) -> io::Result<PathBuf> {
        fs::read_link(&link.0)
    }
}

#[cfg(test)]
pub(super) fn foreign_entry(
    trusted: Option<&Path>,
    path: &Path,
    user: u32,
    mapping: Mapping,
    listing: impl FnOnce() -> Option<Vec<u8>>,
) -> Result<Walk, Unusable> {
    walked(trusted, path, user, mapping, &Kernel, listing)
}

#[cfg(test)]
pub(super) fn walked<E: Entries>(
    trusted: Option<&Path>,
    path: &Path,
    user: u32,
    mapping: Mapping,
    entries: &E,
    listing: impl FnOnce() -> Option<Vec<u8>>,
) -> Result<Walk, Unusable> {
    finish_walk(
        trusted,
        path,
        user,
        mapping,
        entries,
        (|| None, listing, |walk, _| walk),
    )
}

/// `finish_walk` resolves the absolute `path` from the root. On Linux it opens each name through the entry it
/// holds for the directory above and follows each link through the text of the link it holds.
/// A name that `finish_walk` looks up a second time in one directory resolves to the entry it holds
/// for that name. For `..`, `finish_walk` opens `..` in the directory it stands in and steps to the
/// entry it holds for the directory above when their device, inode and any two reported mount IDs match;
/// `/..` stays `/`.
/// `finish_walk` judges each link with [`planted`] and each directory, `/` and the last one included,
/// with [`barred`]. Before it looks up a name other than `..` in a directory, it judges that
/// directory's mode with [`writable`]. A directory it reaches by such a name in a directory with a group
/// or other write bit must stand on that directory's mount, by [`other_mount`].
/// It tests each link's two filesystems with [`linked`].
/// A status that a fresh `..` reads counts for the held directory above: its group and other write
/// bits join the mode that [`planted`], [`barred`] and the mount compare read for that directory, and its
/// [`writable`] result refuses the next lookup of a name other than `..` there and the
/// directory where the path ends there.
/// `finish_walk` calls `crossing` each time an entry it opened stands on a mount it has not read yet,
/// ahead of its next open. Where `crossing` gives a listing, a mount that the listing refuses or
/// lacks ends the walk at that entry, so the walk opens no entry below a mount it has not judged by
/// a listing read behind the open of the mount's first entry. Where `crossing` gives `None`, the
/// mount is left to the final read.
/// `finish_walk` calls `listing` after the last open, while the walk holds all its entries. Their
/// mount IDs stay allocated through this read. The final read governs every pass and any mount
/// refusal still pending after the crossings. Behind that read, where no mount is refused,
/// `finish_walk` opens the path of each mount it recorded by name and requires the recorded mount id
/// there, with every entry still held.
/// `finish_walk` accepts `trusted` and each ancestor of `trusted`.
/// `finish_walk` holds one entry for `/`, for each name it looks up in a directory and for each `..`
/// it opens, [`HELD`] at most, and drops them all after the final judgment.
///
/// # Errors
///
/// [`Unusable::Fault`] for a relative `path`, for an open or a status error other than an absent
/// path's, for a link that cannot be read, for a mount error other than `EPERM` and `EACCES`,
/// for a `..` whose identity differs from the held directory above, for a path that
/// needs more than [`HELD`] entries, and for a recorded mount whose path names another mount behind
/// the final listing.
fn finish_walk<E: Entries, T>(
    trusted: Option<&Path>,
    path: &Path,
    user: u32,
    mapping: Mapping,
    entries: &E,
    (mut crossing, listing, finish): (
        impl FnMut() -> Option<Vec<u8>>,
        impl FnOnce() -> Option<Vec<u8>>,
        impl FnOnce(Result<Walk, Unusable>, Option<u64>) -> T,
    ),
) -> T {
    if !path.is_absolute() {
        let error = Unusable::Fault(format!("{}: the walk takes an absolute path", shown(path)));
        return finish(Err(error), None);
    }
    let mut walker = Walker {
        entries,
        trusted,
        user,
        mapping,
        holds: Vec::new(),
        ended_at: None,
        seen: HashMap::new(),
        mounts: Vec::new(),
        leaf_mount: None,
        crossing: &mut crossing,
        stopped_on_mount: false,
    };
    let end = walker.stepped(path).or_else(|end| end);
    let listed = listing();
    let refused = walker.mounts.iter().find_map(|(id, at)| {
        remapped(listed.as_deref(), *id, user, mapping)
            .map(|exposure| Walk::Foreign(at.clone(), exposure))
    });
    let answer = if walker.stopped_on_mount {
        end
    } else {
        refused.map_or(end, Ok)
    };
    let answer = answer.and_then(|walk| match walk {
        Walk::Foreign(..) => Ok(walk),
        Walk::Reached { .. } | Walk::Missing(..) => walker.attached().map(|()| walk),
    });
    let result = finish(answer, walker.leaf_mount);
    drop(walker);
    result
}

/// How a walk ends before its last name.
type End = Result<Walk, Unusable>;

fn names(path: &Path) -> Vec<OsString> {
    let looked_up =
        |name: &Component<'_>| matches!(name, Component::ParentDir | Component::Normal(_));
    let mut names: Vec<_> = path
        .components()
        .filter(looked_up)
        .map(|name| name.as_os_str().to_owned())
        .collect();
    names.reverse();
    names
}

struct Hold<H> {
    held: H,
    found: Status,
    mount: Option<u64>,
    /// The group and other write bits of every status read for the entry.
    shared: u32,
    /// [`writable`] held for a status read for the entry.
    writable: bool,
}

struct Walker<'a, E: Entries> {
    entries: &'a E,
    trusted: Option<&'a Path>,
    user: u32,
    mapping: Mapping,
    /// Each entry the walk opened, in the order of the opens.
    holds: Vec<Hold<E::Held>>,
    /// An entry whose mount or status read ended the walk stays held through the listing read too.
    ended_at: Option<E::Held>,
    /// The index in `holds` of the entry opened for a name in the directory at an index.
    seen: HashMap<(usize, OsString), usize>,
    /// Each mount id read for an entry that `trusted` leaves to the walk's checks, beside the
    /// first such entry's path.
    mounts: Vec<(u64, PathBuf)>,
    leaf_mount: Option<u64>,
    /// The reader of the mount listing at a crossing; `None` leaves the mount to the final read.
    crossing: &'a mut dyn FnMut() -> Option<Vec<u8>>,
    stopped_on_mount: bool,
}

impl<E: Entries> Walker<'_, E> {
    fn covered(&self, at: &Path) -> bool {
        self.trusted.is_some_and(|trusted| trusted.starts_with(at))
    }

    /// `hold` returns the index of the entry for `name` in the directory at `above`, and whether
    /// this call opened it. `at` names the entry in the results.
    fn hold(
        &mut self,
        above: Option<usize>,
        name: &OsStr,
        at: &Path,
        mounted_at: &Path,
    ) -> Result<(usize, bool), End> {
        let key = above.map(|above| (above, name.to_owned()));
        if let Some(entry) = key.as_ref().and_then(|key| self.seen.get(key)) {
            return Ok((*entry, false));
        }
        let fault = |error: io::Error| Err(Unusable::Fault(format!("{}: {error}", shown(at))));
        if self.holds.len() >= HELD {
            return Err(Err(Unusable::Fault(format!(
                "{}: the scratch path leads through more than {HELD} entries, the most one walk \
                 holds; set TMPDIR to a directory on a shorter path",
                shown(at)
            ))));
        }
        let dir = above.map(|above| &self.holds[above].held);
        let held = match self.entries.open(dir, name) {
            Ok(held) => held,
            Err(error) if ignored(&error) => {
                return Err(Ok(Walk::Missing(at.to_path_buf(), Gap::Absent)));
            }
            Err(error) => return Err(fault(error)),
        };
        let mount = match self.crossed(&held, mounted_at) {
            Ok(mount) => mount,
            Err(end) => {
                self.ended_at = Some(held);
                return Err(end);
            }
        };
        let found = match self.entries.status(&held) {
            Ok(found) => found,
            Err(error) => {
                self.ended_at = Some(held);
                return Err(fault(error));
            }
        };
        self.holds.push(Hold {
            held,
            found,
            mount,
            shared: found.mode & SHARED,
            writable: writable(found.mode),
        });
        let entry = self.holds.len() - 1;
        if let Some(key) = key {
            self.seen.insert(key, entry);
        }
        Ok((entry, true))
    }

    /// `attached` opens the path of each recorded mount again by name and requires there the mount id
    /// that the walk read through the entry it holds. A mount that was detached behind the walk's open
    /// stands at no path, and its id names no other mount while the walk holds the entry, so the name
    /// then gives another id, whatever text the listing holds for the held one.
    ///
    /// # Errors
    ///
    /// [`Unusable::Fault`] for a path whose open or mount read fails and for one that names an entry on
    /// another mount.
    fn attached(&self) -> Result<(), Unusable> {
        for (id, at) in &self.mounts {
            let named = self
                .entries
                .mount_at(at)
                .map_err(|error| Unusable::Fault(format!("{}: {error}", shown(at))))?;
            if named != Some(*id) {
                return Err(Unusable::Fault(format!(
                    "{}: the path names an entry on another mount than the one the walk read it on, \
                     as where a mount was placed or detached on the path while it was read",
                    shown(at)
                )));
            }
        }
        Ok(())
    }

    /// `crossed` reads the id of the mount that the opened entry `held` stands on, ahead of the
    /// entry's status, and records a mount the walk has not read yet beside `at`. It reads the
    /// listing at that crossing and ends the walk where the listing refuses the mount or lacks it:
    /// the walk ends ahead of its own status read of the entry and of any open below it. The read
    /// of the mount id can itself reach the server of the mount's filesystem.
    fn crossed(&mut self, held: &E::Held, at: &Path) -> Result<Option<u64>, End> {
        let id = match self.entries.mount(held) {
            Ok(id) => id,
            Err(error) => match error.raw_os_error() {
                Some(code @ (libc::EPERM | libc::EACCES)) => {
                    return Err(Ok(Walk::Foreign(at.to_path_buf(), Exposure::Denied(code))));
                }
                _ => return Err(Err(Unusable::Fault(format!("{}: {error}", shown(at))))),
            },
        };
        if let Some(id) = id
            && !self.covered(at)
            && !self.mounts.iter().any(|(known, _)| *known == id)
        {
            self.mounts.push((id, at.to_path_buf()));
            if let Some(listed) = (self.crossing)()
                && let Some(exposure) = remapped(Some(&listed), id, self.user, self.mapping)
            {
                self.stopped_on_mount = true;
                return Err(Ok(Walk::Foreign(at.to_path_buf(), exposure)));
            }
        }
        Ok(id)
    }

    /// `stepped` returns `Walk::Reached` for the directory that `path` resolves to, or the
    /// [`End`] that stops the walk. `chain` holds the index of each directory from the root down
    /// to the one the walk stands in.
    fn stepped(&mut self, path: &Path) -> Result<Walk, End> {
        let top = Path::new("/");
        let mut at = top.to_path_buf();
        let (root, _) = self.hold(None, top.as_os_str(), &at, &at)?;
        let owner = self.holds[root].found.owner;
        if !self.covered(&at) && barred(owner, 0, self.user, self.mapping) {
            return Err(Ok(Walk::Foreign(at, Exposure::Planted)));
        }
        let mut chain = vec![root];
        let mut rest = names(path);
        let mut followed = 0;
        while let Some(name) = rest.pop() {
            let here = chain[chain.len() - 1];
            let holder = self.holds[here].found.mode | self.holds[here].shared;
            if name == ".." {
                let parent_at = at.parent().unwrap_or(top);
                let (entry, fresh) = self.hold(Some(here), &name, &at.join(&name), parent_at)?;
                at.pop();
                let parent_index = chain.len().saturating_sub(2);
                if fresh {
                    let parent = chain[parent_index];
                    let above = &self.holds[parent];
                    let reached = &self.holds[entry];
                    let changed_mount =
                        matches!((reached.mount, above.mount), (Some(a), Some(b)) if a != b);
                    if reached.found.identity() != above.found.identity() || changed_mount {
                        return Err(Err(Unusable::Fault(format!(
                            "{}: the entry changed while it was read",
                            shown(&at)
                        ))));
                    }
                    let (shared, unsafe_mode) = (reached.shared, reached.writable);
                    self.holds[parent].shared |= shared;
                    self.holds[parent].writable |= unsafe_mode;
                }
                chain.truncate(parent_index + 1);
                continue;
            }
            if self.holds[here].writable {
                return Err(Ok(Walk::Foreign(at, Exposure::Writable)));
            }
            at.push(&name);
            let (entry, fresh) = self.hold(Some(here), &name, &at, &at)?;
            let found = self.holds[entry].found;
            let judged = !self.covered(&at);
            match found.kind {
                Kind::Link => {
                    let probed = (fresh && judged).then(|| {
                        let (directory, link) = (&self.holds[here].held, &self.holds[entry].held);
                        linked(&[self.entries.procfs(directory), self.entries.procfs(link)])
                    });
                    let foreign = judged && planted(found.owner, holder, self.user, self.mapping);
                    let exposure = probed.flatten().or(foreign.then_some(Exposure::Linked));
                    if let Some(exposure) = exposure {
                        return Err(Ok(Walk::Foreign(at, exposure)));
                    }
                    if followed == MAX_LINKS {
                        return Err(Ok(Walk::Missing(at, Gap::Looped)));
                    }
                    followed += 1;
                    let target = match self.entries.target(&self.holds[entry].held) {
                        Ok(target) => target,
                        Err(error) => {
                            return Err(Err(Unusable::Fault(format!("{}: {error}", shown(&at)))));
                        }
                    };
                    at.pop();
                    if target.is_absolute() {
                        chain.truncate(1);
                        at = top.to_path_buf();
                    }
                    rest.extend(names(&target));
                }
                Kind::Directory => {
                    if judged && barred(found.owner, holder, self.user, self.mapping) {
                        let exposure = if rest.is_empty() {
                            Exposure::Owned(found.owner)
                        } else {
                            Exposure::Planted
                        };
                        return Err(Ok(Walk::Foreign(at, exposure)));
                    }
                    let (above, level) = (self.holds[here].mount, self.holds[entry].mount);
                    if judged && holder & SHARED != 0 && other_mount(above, level) {
                        return Err(Ok(Walk::Foreign(at, Exposure::Crossed)));
                    }
                    chain.push(entry);
                }
                Kind::Other => return Err(Ok(Walk::Missing(at, Gap::Other))),
            }
        }
        let leaf = &self.holds[chain[chain.len() - 1]];
        self.leaf_mount = leaf.mount;
        let found = leaf.found;
        let mode = if leaf.writable {
            (found.mode | leaf.shared) & !STICKY
        } else {
            found.mode
        };
        Ok(Walk::Reached {
            device: found.device,
            inode: found.inode,
            owner: found.owner,
            mode,
        })
    }
}

/// Why the run has no directory to make a worktree in.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Unusable {
    /// The scratch parent `parent` is refused for `at`: itself, by [`exposed`], a directory its path is
    /// reached through, by [`writable`], or a link or a directory on the way, by [`finish_walk`].
    /// `pre-push: <sentence>` names both and the cause, and the exit is 2.
    Exposed {
        parent: PathBuf,
        at: PathBuf,
        exposure: Exposure,
    },
    /// An entry with an unmapped owner id reports `overflow` as its owner id.
    Indistinct {
        parent: PathBuf,
        overflow: Option<u32>,
    },
    /// `root` identifies the expected procfs mount point for user ID and mount mapping lookups.
    Unmounted {
        parent: PathBuf,
        root: PathBuf,
    },
    Blind {
        parent: PathBuf,
    },
    /// `at` identifies where directory lookup for `parent` failed; `gap` gives the reason.
    Missing {
        parent: PathBuf,
        at: PathBuf,
        gap: Gap,
    },
    /// A signal was recorded by the time the statuses were read; the field is the exit code, and nothing
    /// is printed.
    Cancelled(u8),
    /// A failed step of the tool's own; `pre-push-checks: <text>` is printed, and the exit is 1.
    Fault(String),
    /// [`own`] refuses the entry `at` for `state`. `exit` prints `pre-push: <sentence>` and returns 2.
    Taken {
        at: PathBuf,
        state: Taken,
    },
}

/// The state of an entry that [`own`] refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Taken {
    Link,
    Other,
    Owned,
    Writable,
}

/// Only its owner and root can replace an entry of a directory whose mode has no group or other write
/// bit.
fn own(top: &Path) -> Result<PathBuf, Unusable> {
    let read = || {
        let fault =
            |at: &Path, error: io::Error| Unusable::Fault(format!("{}: {error}", shown(at)));
        let target = top.join(TOOLS_TARGET);
        let beside = target.parent().unwrap_or(top);
        let at = beside.join(OWN);
        fs::create_dir_all(&target).map_err(|error| fault(&target, error))?;
        match DirBuilder::new().mode(0o700).create(&at) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
                return Err(fault(&at, error));
            }
            _ => {}
        }
        let found = fs::symlink_metadata(&at).map_err(|error| fault(&at, error))?;
        match taken(
            found.is_symlink(),
            found.is_dir(),
            found.uid(),
            found.mode(),
            real_uid(),
        ) {
            Some(state) => Err(Unusable::Taken { at, state }),
            None => Ok(at),
        }
    };
    let read = read();
    cancel::check().map_err(Unusable::Cancelled)?;
    read
}

pub(super) fn taken(
    link: bool,
    directory: bool,
    owner: u32,
    mode: u32,
    user: u32,
) -> Option<Taken> {
    if link {
        Some(Taken::Link)
    } else if !directory {
        Some(Taken::Other)
    } else if owner != user {
        Some(Taken::Owned)
    } else {
        (mode & SHARED != 0).then_some(Taken::Writable)
    }
}

impl Unusable {
    /// `exit` prints the line of `self`, where it has one, and returns its exit code.
    fn exit(&self) -> Exit {
        match self.line() {
            Ok((line, code)) => fail(&line, code),
            Err(code) => code,
        }
    }

    /// `line` returns `Err(code)` for a recorded signal; otherwise it returns `Ok((line, code))`, where
    /// `exit` prints `line` and returns `code`.
    pub(super) fn line(&self) -> Result<(String, Exit), Exit> {
        self.line_for("push")
    }

    /// `line_for` is [`Unusable::line`] with `act` as the verb of each advice that sends the run to
    /// another place: `push` for the pre-push checks, and the verb [`scratch_refusal`] gets for a
    /// tool that makes its own scratch directory.
    fn line_for(&self, act: &str) -> Result<(String, Exit), Exit> {
        match self {
            Self::Exposed {
                parent,
                at,
                exposure,
            } => {
                let (parent, entry) = (shown(parent), shown(at));
                // The directory that others can write: the one above a crossing, the entry elsewhere.
                let open = match exposure {
                    Exposure::Crossed => at.parent().unwrap_or(at),
                    _ => at,
                };
                let named = match exposure {
                    Exposure::Linked => format!(
                        "the scratch directory {parent} is reached through the link {entry}, which \
                         another user owns"
                    ),
                    Exposure::Procfs => format!(
                        "the scratch directory {parent} is reached through the link {entry}, which \
                         stands on procfs, where the kernel can follow a link to a place its \
                         text does not name"
                    ),
                    Exposure::Unprobed => format!(
                        "the scratch directory {parent} is reached through the link {entry}, whose \
                         filesystem cannot be read, so the tool cannot tell whether the link \
                         stands on procfs"
                    ),
                    Exposure::Planted => format!(
                        "the scratch directory {parent} is reached through the directory {entry}, \
                         which another user owns"
                    ),
                    Exposure::Denied(code) => format!(
                        "the scratch directory {parent} is refused: the kernel refused the statx \
                         call that reads the mount of {entry} ({}), as a system-call filter does \
                         and as a file system does that admits another account alone, so the tool \
                         cannot tell whether that mount maps user ids",
                        io::Error::from_raw_os_error(*code)
                    ),
                    Exposure::Owned(_)
                    | Exposure::Writable
                    | Exposure::Crossed
                    | Exposure::Mapped
                    | Exposure::Unlisted
                    | Exposure::Served { .. }
                    | Exposure::Unplaced { .. }
                    | Exposure::Unmapped { .. } => {
                        let cause = match exposure {
                            Exposure::Served { mount, maker } => {
                                let made = maker.map_or_else(
                                    || "whose line there names no user id that made it".to_owned(),
                                    |maker| format!("which the user id {maker} made"),
                                );
                                format!(
                                    "stands on the FUSE mount {mount} of /proc/self/mountinfo, \
                                     {made}; the server of a FUSE mount chooses the owners it \
                                     reports, so the tool takes one only where you or root made it"
                                )
                            }
                            Exposure::Unplaced { mount } => format!(
                                "stands on the FUSE mount {mount} of /proc/self/mountinfo; the \
                                 listing gives the id of the mount's maker in the user \
                                 namespace of the mount, and outside the initial user namespace \
                                 the tool cannot tell which account that id names"
                            ),
                            Exposure::Unmapped { mount } => format!(
                                "stands on the FUSE mount {mount} of /proc/self/mountinfo; the \
                                 listing gives the id of the mount's maker in the user \
                                 namespace of the mount, and the tool cannot read \
                                 /proc/self/uid_map as a map of user ids, so it cannot tell which \
                                 account that id names"
                            ),
                            Exposure::Owned(id) => format!(
                                "reads as owned by the user id {id}, which is neither your id \
                                 nor one the tool takes for root's"
                            ),
                            Exposure::Mapped => {
                                "stands on an ID-mapped mount, where a directory of another \
                                 account can read as yours or root's"
                                    .to_owned()
                            }
                            Exposure::Unlisted => {
                                "stands on a mount that /proc/self/mountinfo does not list once, \
                                 so the tool cannot tell whether the mount maps user ids"
                                    .to_owned()
                            }
                            Exposure::Writable => {
                                "is writable by its group or by other users and has no sticky bit"
                                    .to_owned()
                            }
                            Exposure::Crossed => format!(
                                "is not shown to stand on the mount of {}, the sticky directory \
                                 above it that its group or other users can write, where a mount \
                                 can cover an entry of another user",
                                shown(open)
                            ),
                            Exposure::Linked
                            | Exposure::Procfs
                            | Exposure::Unprobed
                            | Exposure::Planted
                            | Exposure::Denied(_) => {
                                unreachable!(
                                    "the arm above holds each exposure with a line of its own"
                                )
                            }
                        };
                        if parent == entry {
                            format!("the scratch directory {parent} {cause}")
                        } else {
                            format!(
                                "the scratch directory {parent} is reached through {entry}, which \
                                 {cause}"
                            )
                        }
                    }
                };
                let advice = match exposure {
                    Exposure::Planted if at == Path::new("/") => format!(
                        "every path passes through /, so {act} outside this container, or from a \
                         host or a user namespace whose root directory you or the initial \
                         namespace's root owns"
                    ),
                    Exposure::Writable | Exposure::Crossed if open == Path::new("/") => format!(
                        "every path passes through /, so clear its group and other write bits, \
                         or {act} from a host or a user namespace where only its owner can write /"
                    ),
                    Exposure::Planted | Exposure::Crossed => format!(
                        "set TMPDIR to a directory outside {} that you own and only you can write",
                        shown(open)
                    ),
                    Exposure::Procfs | Exposure::Unprobed => {
                        "set TMPDIR to the directory's own path".to_owned()
                    }
                    Exposure::Mapped => format!(
                        "set TMPDIR to a private directory reached only through mounts that are \
                         not ID-mapped, or {act} outside this container if / is one"
                    ),
                    Exposure::Unlisted if at == Path::new("/") => format!(
                        "{act} with a view of /proc whose mountinfo lists that mount; inside a \
                         chroot, make its directory a mount first (mount --bind DIR DIR), or {act} \
                         outside it"
                    ),
                    Exposure::Unlisted => {
                        format!("{act} with a view of /proc whose mountinfo lists that mount")
                    }
                    Exposure::Denied(_) if at == Path::new("/") => format!(
                        "every path passes through /, so {act} from a sandbox that allows statx"
                    ),
                    Exposure::Denied(_) => format!(
                        "{act} from a sandbox that allows statx, or set TMPDIR to a directory on \
                         another file system"
                    ),
                    Exposure::Unmapped { .. } if at == Path::new("/") => format!(
                        "every path passes through /, so {act} with a view of /proc that shows \
                         /proc/self/uid_map, or from a host whose root directory stands on \
                         another file system"
                    ),
                    Exposure::Unmapped { .. } => format!(
                        "set TMPDIR to a directory on another file system, or {act} with a view \
                         of /proc that shows /proc/self/uid_map"
                    ),
                    Exposure::Served { .. } | Exposure::Unplaced { .. } if at == Path::new("/") => {
                        format!(
                            "every path passes through /, so {act} outside this container, or \
                             from a host whose root directory stands on another file system"
                        )
                    }
                    Exposure::Served { .. } => {
                        "set TMPDIR to a directory on another file system".to_owned()
                    }
                    Exposure::Unplaced { .. } => format!(
                        "set TMPDIR to a directory on another file system, or {act} from the \
                         host's initial user namespace"
                    ),
                    Exposure::Owned(_) => "set TMPDIR to a private directory, one that you own \
                                           and only you can write"
                        .to_owned(),
                    Exposure::Writable if parent != entry => format!(
                        "clear those write bits of {entry} or give it the sticky bit, or set \
                         TMPDIR to a private directory that is not reached through it"
                    ),
                    Exposure::Linked => "set TMPDIR to a directory that you own and only you can \
                                         write, by a path that passes through no such link"
                        .to_owned(),
                    Exposure::Writable => {
                        "set TMPDIR to a directory that you own and only you can write".to_owned()
                    }
                };
                Ok((format!("pre-push: {named}; {advice}"), 2))
            }
            Self::Unmounted { parent, root } => {
                let (parent, root) = (shown(parent), shown(root));
                Ok((
                    format!(
                        "pre-push: the scratch directory {parent} is refused: {root} stands and \
                         is no root directory of a procfs, so the tool cannot read how user ids \
                         and mounts are mapped here; mount procfs at {root}"
                    ),
                    2,
                ))
            }
            Self::Blind { parent } => Ok((
                format!(
                    "pre-push: the scratch directory {} is refused: the tool can read neither \
                     /proc/self/uid_map nor /proc/sys/kernel/overflowuid, so it cannot tell \
                     whether a directory that reads as owned by 0 is root's; mount procfs at \
                     /proc, or {act} from a sandbox that lets the tool read one of the two files",
                    shown(parent)
                ),
                2,
            )),
            Self::Indistinct { parent, overflow } => {
                let cause = match overflow {
                    Some(id) => format!(
                        "kernel.overflowuid is {id}, and an account that a user namespace or a \
                         mount leaves unmapped reads as that id, as root or you do; {act} as an \
                         account whose id differs from it, have the administrator set \
                         kernel.overflowuid to another value, or {act} from a host or a user \
                         namespace that maps your user id and where the two differ"
                    ),
                    None => format!(
                        "this user namespace's map of user ids is not the initial namespace's \
                         one line, and /proc/sys/kernel/overflowuid cannot be read, so the tool \
                         cannot tell which owner root or an unmapped account reads as; {act} with \
                         a view of /proc that shows that file, or outside this sandbox"
                    ),
                };
                Ok((
                    format!(
                        "pre-push: the scratch directory {} is refused: {cause}",
                        shown(parent)
                    ),
                    2,
                ))
            }
            Self::Missing { parent, at, gap } => {
                let (parent, entry) = (shown(parent), shown(at));
                let found = match gap {
                    Gap::Absent => format!("{entry} does not exist"),
                    Gap::Other => format!("{entry} is no directory"),
                    Gap::Looped => {
                        format!(
                            "the path follows more than {MAX_LINKS} links, the last read {entry}"
                        )
                    }
                };
                Ok((
                    format!("{NAME}: the scratch directory {parent} names no directory: {found}"),
                    1,
                ))
            }
            Self::Cancelled(code) => Err(*code),
            Self::Fault(text) => Ok((format!("{NAME}: {text}"), 1)),
            Self::Taken { at, state } => {
                let state = match state {
                    Taken::Link => "is a link",
                    Taken::Other => "is no directory",
                    Taken::Owned => "is owned by another user",
                    Taken::Writable => "is writable by its group or by other users",
                };
                Ok((
                    format!(
                        "pre-push: the worktree directory {} {state}; remove it with no push of this \
                         checkout running, and the next push makes it",
                        shown(at)
                    ),
                    2,
                ))
            }
        }
    }
}

/// `parent` is the directory that [`chosen`] names for the value of `TMPDIR`, as [`checked`] returns
/// it.
fn parent() -> Result<PathBuf, Unusable> {
    checked(&chosen(std::env::var_os("TMPDIR")))
}

/// `chosen` is `tmpdir` when it is set and not empty, else `/tmp`.
fn chosen(tmpdir: Option<OsString>) -> OsString {
    tmpdir
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| OsString::from("/tmp"))
}

/// `checked` reads the mapping from procfs and judges every directory on the path, `/` included.
pub(super) fn checked(chosen: &OsStr) -> Result<PathBuf, Unusable> {
    checked_under(Path::new(PROC), None, chosen)
}

/// `checked_under` pins `root` once and hands that descriptor to the reader of [`checked_by`].
/// On Linux, if pinning fails and `fs::symlink_metadata(root)` succeeds, `checked_under` reports
/// [`Unusable::Unmounted`] unless cancellation or failure to resolve `chosen` to an absolute path
/// takes precedence.
pub(super) fn checked_under(
    root: &Path,
    trusted: Option<&Path>,
    chosen: &OsStr,
) -> Result<PathBuf, Unusable> {
    let top = pinned(root);
    if cfg!(target_os = "linux") && top.is_none() && fs::symlink_metadata(root).is_ok() {
        let root = root.to_path_buf();
        return Err(unread(chosen, |parent| Unusable::Unmounted {
            parent,
            root,
        }));
    }
    let open = under(top);
    let listing = open(MOUNTS).filter(on_procfs);
    let last = || content(listing?, MOUNTS_LIMIT).map(|(mounts, _)| mounts);
    checked_by(kernel(open), last, trusted, chosen)
}

fn unread(chosen: &OsStr, refusal: impl FnOnce(PathBuf) -> Unusable) -> Unusable {
    let parent = bounded(chosen);
    match (cancel::check(), parent) {
        (Err(code), _) => Unusable::Cancelled(code),
        (Ok(()), Ok(parent)) => refusal(parent),
        (Ok(()), Err(fault)) => fault,
    }
}

fn bounded(chosen: &OsStr) -> Result<PathBuf, Unusable> {
    let parent = std::path::absolute(chosen).map_err(|error| Unusable::Fault(error.to_string()))?;
    if parent.as_os_str().len() >= PATH_LIMIT {
        let long = io::Error::from_raw_os_error(libc::ENAMETOOLONG);
        return Err(Unusable::Fault(format!("{}: {long}", shown(&parent))));
    }
    Ok(parent)
}

/// `checked_with` is [`checked_by`] with the final listing read through `file` as each other is.
#[cfg(test)]
pub(super) fn checked_with(
    file: impl Fn(&str, u64) -> Option<(Vec<u8>, u32)>,
    trusted: Option<&Path>,
    chosen: &OsStr,
) -> Result<PathBuf, Unusable> {
    let last = || file(MOUNTS, MOUNTS_LIMIT).map(|(mounts, _)| mounts);
    checked_by(&file, last, trusted, chosen)
}

/// `checked_by` reads [`OVERFLOW`] and [`MAP`] through `file` and judges `chosen` by
/// [`Reading::owners`]. It reads [`MOUNTS`] through `file` at each mount the walk crosses, where a
/// listing that cannot be read counts as one that lists no mount, and through `last` after the walk.
/// When [`Reading::blind`] holds, `checked_by` reports [`Unusable::Blind`]. Cancellation and failure
/// to resolve `chosen` to an absolute path take precedence over that report.
fn checked_by(
    file: impl Fn(&str, u64) -> Option<(Vec<u8>, u32)>,
    last: impl FnOnce() -> Option<Vec<u8>>,
    trusted: Option<&Path>,
    chosen: &OsStr,
) -> Result<PathBuf, Unusable> {
    let user = real_uid();
    let reading = reading(&file, user);
    if reading.blind() {
        return Err(unread(chosen, |parent| Unusable::Blind { parent }));
    }
    let crossing = || {
        let listed = file(MOUNTS, MOUNTS_LIMIT).map(|(mounts, _)| mounts);
        Some(listed.unwrap_or_default())
    };
    judged_with_listings(trusted, chosen, user, reading.owners(), crossing, last)
}

#[cfg(test)]
pub(super) fn judged(
    trusted: Option<&Path>,
    chosen: &OsStr,
    user: u32,
    mapping: Mapping,
    listing: impl FnOnce() -> Option<Vec<u8>>,
) -> Result<PathBuf, Unusable> {
    judged_with_listings(trusted, chosen, user, mapping, || None, listing)
}

/// Makes `chosen` absolute, walks its entries, and confirms the final directory's identity while
/// the walked entries are still held. An unresolved path or an absolute path of `PATH_LIMIT`
/// bytes or more faults before the walk. An indistinct owner map refuses at that point too.
/// During the walk a lookup can report a missing entry, an exposure or a fault. Final resolution
/// faults if it fails or names a different directory. Unsafe owner or mode refuses the directory.
/// A recorded signal takes precedence over all results.
fn judged_with_listings(
    trusted: Option<&Path>,
    chosen: &OsStr,
    user: u32,
    mapping: Mapping,
    crossing: impl FnMut() -> Option<Vec<u8>>,
    listing: impl FnOnce() -> Option<Vec<u8>>,
) -> Result<PathBuf, Unusable> {
    judge_absolute(chosen, mapping, |parent| {
        let path = parent.clone();
        let finish = |walk, mount| judgment(parent, user, mapping, walk, mount, resolved);
        finish_walk(
            trusted,
            &path,
            user,
            mapping,
            &Kernel,
            (crossing, listing, finish),
        )
    })
}

/// `resolved` follows `path` through its links and reads the status and mount ID of the entry it
/// names, whatever its kind. [`judgment`] accepts a directory alone.
#[cfg(target_os = "linux")]
fn resolved(path: &Path) -> io::Result<Option<(Status, Option<u64>)>> {
    use std::os::unix::fs::OpenOptionsExt;

    match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH)
        .open(path)
    {
        Ok(file) => Ok(Some((
            Status::of(&file.metadata()?),
            mount_id(file.as_fd())?,
        ))),
        Err(error) if ignored(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(not(target_os = "linux"))]
fn resolved(path: &Path) -> io::Result<Option<(Status, Option<u64>)>> {
    match fs::metadata(path) {
        Ok(found) => Ok(Some((Status::of(&found), None))),
        Err(error) if ignored(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

fn judge_absolute(
    chosen: &OsStr,
    mapping: Mapping,
    judge: impl FnOnce(PathBuf) -> Result<PathBuf, Unusable>,
) -> Result<PathBuf, Unusable> {
    let read = bounded(chosen).and_then(|parent| match mapping {
        Mapping::Indistinct { overflow } => Err(Unusable::Indistinct { parent, overflow }),
        _ => judge(parent),
    });
    cancel::check().map_err(Unusable::Cancelled)?;
    read
}

#[cfg(test)]
pub(super) fn judged_by(
    chosen: &OsStr,
    user: u32,
    mapping: Mapping,
    walk: impl FnOnce(&Path) -> Result<Walk, Unusable>,
    status: impl FnOnce(&Path) -> Result<Option<fs::Metadata>, crate::ownership::PathError>,
) -> Result<PathBuf, Unusable> {
    judge_absolute(chosen, mapping, |parent| {
        let walked = walk(&parent);
        judgment(parent, user, mapping, walked, None, |path| {
            status(path)
                .map(|entry| entry.map(|found| (Status::of(&found), None)))
                .map_err(|error| io::Error::new(error.error().kind(), error.error().to_string()))
        })
    })
}

fn judgment(
    parent: PathBuf,
    user: u32,
    mapping: Mapping,
    walk: Result<Walk, Unusable>,
    mount: Option<u64>,
    resolve: impl FnOnce(&Path) -> io::Result<Option<(Status, Option<u64>)>>,
) -> Result<PathBuf, Unusable> {
    let (at, exposure) = match walk? {
        Walk::Missing(at, gap) => return Err(Unusable::Missing { parent, at, gap }),
        Walk::Foreign(at, exposure) => (at, exposure),
        Walk::Reached {
            device,
            inode,
            owner,
            mode,
        } => {
            let found = resolve(&parent)
                .map_err(|error| Unusable::Fault(format!("{}: {error}", shown(&parent))))?;
            let Some((found, _)) = found.filter(|(found, id)| {
                found.kind == Kind::Directory && found.identity() == (device, inode) && *id == mount
            }) else {
                return Err(Unusable::Fault(format!(
                    "{}: the path resolves to another entry than the directory its names and links give",
                    shown(&parent)
                )));
            };
            match exposed(owner, mode, user, mapping)
                .or_else(|| exposed(found.owner, found.mode, user, mapping))
            {
                Some(exposure) => (parent.clone(), exposure),
                None => return Ok(parent),
            }
        }
    };
    Err(Unusable::Exposed {
        parent,
        at,
        exposure,
    })
}

/// `scratch` refuses the run where [`parent`] refuses the directory its worktrees go under. The tool
/// calls it before it reads its standard input, so a refused directory ends the push before a byte of
/// the ref lines is read.
///
/// # Errors
///
/// The exit code: `128 + n` for a recorded signal, 2 for a parent that [`checked`] refuses, after the
/// line that names it, 1 where a status cannot be read, and 120 where the line cannot be written.
pub(super) fn scratch() -> Result<(), Exit> {
    match parent() {
        Ok(_) | Err(Unusable::Missing { .. }) => Ok(()),
        Err(unusable) => Err(unusable.exit()),
    }
}

/// `scratch_refusal` judges the directory [`chosen`] names for `tmpdir` by [`checked`], the rule of
/// [`scratch`], for a tool that makes a scratch directory of its own there. It returns `None` for a
/// directory the rule admits, and otherwise the sentence of [`Unusable::line`] behind the name of
/// the pre-push checks, with `act` as the verb of an advice that sends the run to another place. A
/// path that names no directory is a refusal: the caller makes its directory in one that stands.
/// Its callers are the tools `native-install` and `start-form-overlays` and the command `row` of the
/// receipt verifier, which holds the one temporary directory of a run to it; Linux alone builds the
/// three.
#[cfg(target_os = "linux")]
pub(crate) fn scratch_refusal(tmpdir: Option<OsString>, act: &str) -> Option<String> {
    let unusable = checked(&chosen(tmpdir)).err()?;
    Some(match unusable.line_for(act) {
        Ok((line, _)) => match line.split_once(": ") {
            Some((_, sentence)) => sentence.to_owned(),
            None => line,
        },
        Err(code) => format!("a signal ended the read of the scratch directory at exit {code}"),
    })
}

/// `make_tree` makes the worktree's directory and returns it as it was made. A directory whose
/// status cannot be read is removed again, where that succeeds.
///
/// # Errors
///
/// [`own`] or [`parent`] refuses the directory, cannot read it, or detects a recorded signal, the random bytes cannot be
/// read, a `mkdir` fails with another error than a taken name, the status of the new directory
/// cannot be read, or every name drawn is taken; the text
/// names the path where a `mkdir` or that status failed.
fn make_tree(own: Option<&Path>) -> Result<Worktree, Unusable> {
    let parent = match own {
        Some(own) => own.to_path_buf(),
        None => parent()?,
    };
    let random = |error: io::Error| Unusable::Fault(format!("/dev/urandom: {error}"));
    let mut source = File::open("/dev/urandom").map_err(random)?;
    for _ in 0..NAME_ATTEMPTS {
        let mut name = PREFIX.as_bytes().to_vec();
        name.extend(letters(&mut source).map_err(random)?);
        let path = parent.join(OsStr::from_bytes(&name));
        let made = DirBuilder::new().mode(0o700).create(&path);
        let read = || Made::at(path.clone()).inspect_err(|_| drop(fs::remove_dir(&path)));
        match made.and_then(|()| read()) {
            Ok(made) => return Ok(Worktree::new(made)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(Unusable::Fault(format!("{}: {error}", shown(&path)))),
        }
    }
    Err(Unusable::Fault(format!(
        "{}: no usable temporary directory name found",
        shown(&parent)
    )))
}

/// `letters` draws [`NAME_LENGTH`] letters of [`LETTERS`] uniformly from `random`, passing over each byte
/// at or above the largest multiple of the letters' count.
fn letters(random: &mut impl Read) -> io::Result<[u8; NAME_LENGTH]> {
    let span = u8::try_from(LETTERS.len()).expect("the letters fit a byte");
    let mut drawn = [0u8; NAME_LENGTH];
    let mut filled = 0;
    let mut bytes = [0u8; 32];
    while filled < NAME_LENGTH {
        random.read_exact(&mut bytes)?;
        for &byte in &bytes {
            if filled < NAME_LENGTH && byte < span * (u8::MAX / span) {
                drawn[filled] = LETTERS[usize::from(byte % span)];
                filled += 1;
            }
        }
    }
    Ok(drawn)
}
