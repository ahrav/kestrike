//! The worktree of one pushed tip and the checks that run in it.
//!
//! The worktree's directory is `kestrike-pre-push-` and eight letters of `a` to `z`, `0` to `9` and `_`,
//! made with mode 0700 under `TMPDIR` when it is set and not empty, else under `/tmp`, and drawn again
//! while a name is taken. On every way out of [`run_checks`] after the directory is made,
//! `git worktree remove --force --force` runs once, the second `--force` removing a worktree that a killed
//! `git worktree add` left locked, and then the directory is removed if it still stands. An add that ends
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
//! directory's owner and root can rename the entry there, so `/tmp` passes. Any user can make a link in
//! such a directory and replace it later, so [`scratch`] also refuses a parent whose path passes through
//! a link that a user other than the real user and root owns in a directory its group or every user can
//! write. In a directory writable only by its owner, the directory owner's trust extends to links in that directory.
//! The tool checks each entry's ownership using the UID that `stat` reports for the entry.
//! [`foreign_entry`] tests the owner of each entry along the path, the filesystem root included.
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

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Stdio};
use std::thread;

use crate::environ::Environ;
use crate::git::{self, GitError};
use crate::hook::{Check, LAUNCHER, TOOLS_TARGET, argument, short};
use crate::ownership::{self, Opened, SHARED, TOOLCHAIN_FILES, ignored, real_uid, status};
use crate::text::{Text, strip_str};

use super::cancel::{self, Unwaited};
use super::lock::{self, Held, Unheld};
use super::place::{self, Place};
use super::{Exit, NAME, fail, say, shown};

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

/// [`walked`] follows Linux's limit of 40 symbolic links per path resolution.
const MAX_LINKS: usize = 40;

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

/// [`steady`] judges the scratch path at most `WALKS` times for one call.
const WALKS: usize = 3;

/// The kernel reserves `u32::MAX` as the invalid user id.
const LARGEST: u32 = u32::MAX - 1;

/// The kernel writes [`OVERFLOW`] as at most five digits and a line feed.
const OVERFLOW_LIMIT: u64 = 16;

/// The kernel keeps at most 340 ranges for one namespace.
const MAP_LINES: usize = 340;

/// The kernel writes each line of [`MAP`] as 33 bytes: three numbers of ten columns, two spaces and a
/// line feed.
const MAP_LIMIT: u64 = 340 * 33;

#[cfg(test)]
#[path = "worktree_tests.rs"]
pub(super) mod tests;

/// How the checks of a tip ended before their last one returned.
enum Ended {
    /// A signal was recorded; the field is the exit code.
    Cancelled(u8),
    /// A signal was recorded and the running check could not be stopped or reaped:
    /// `pre-push-checks: <message>` is printed once the worktree is removed, and the field is the exit code.
    Unstopped(u8, String),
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
/// failed checks' commands. Each check starts in `environ` with the worktree as its working directory and
/// the tool's three streams, leading a process group of its own, and fails on any status but 0.
///
/// When any check satisfies `placed(*check, linux)`, `run_checks` calls `row_lock` for
/// `top.join(TOOLS_TARGET)` before creating the worktree directory. If `row_lock` succeeds,
/// `run_checks` retains the lock through the worktree cleanup attempt.
/// `run_checks` releases the lock if `cancel::gone` returns true for every recorded group leader.
/// Otherwise, it drops its descriptor so that a process holding an inherited descriptor can keep
/// the lock held.
///
/// # Errors
///
/// The exit code where the push ends here: `128 + n` for a recorded signal, after a line that names the
/// running check where it could not be stopped or reaped, 120 for a failed write to
/// standard error, 2 for a parent directory that [`checked`] refuses and for a
/// `git worktree add` that exits nonzero or writes output that is not UTF-8, and 1
/// where the directory cannot be made or removed, if starting or waiting for a check or for
/// `git worktree add` fails, or if Git fails to start for `git worktree remove`.
pub(super) fn run_checks(
    environ: &Environ,
    top: &Path,
    tip: &Text,
    checks: &[Check],
) -> Result<Vec<String>, Exit> {
    let refused = |error: Unusable| match cancel::check() {
        Ok(()) => error.exit(),
        Err(code) => code,
    };
    let linux = cfg!(target_os = "linux");
    if !checks.iter().any(|check| placed(*check, linux)) {
        let tree = make_tree(None).map_err(refused)?;
        return checks_at(environ, top, &tree, tip, checks, None);
    }
    let parent = own(top).map_err(refused)?;
    let target = top.join(TOOLS_TARGET);
    let lock = row_lock(&target, tip)?;
    let mut unit = Unit {
        target,
        lock: lock.as_ref().map_err(String::as_str),
        groups: Vec::new(),
    };
    let ran = make_tree(Some(&parent))
        .map_err(refused)
        .and_then(|tree| checks_at(environ, top, &tree, tip, checks, Some(&mut unit)));
    let Unit {
        target, mut groups, ..
    } = unit;
    let path = target.join(LOCK);
    let left = cancel::lingering(&mut groups).map(|at| {
        let (leader, locked) = groups.swap_remove(at);
        (leader.id(), locked)
    });
    let closed = match (lock, left) {
        (Ok(held), None) => held
            .release()
            .map_err(|error| fail(&format!("{NAME}: {}: {error}", shown(&path)), 1)),
        (Ok(held), Some((group, locked))) => {
            drop(held);
            match cancel::check() {
                Ok(()) => say(&format!(
                    "pre-push: {}: a process of the row's process group {group} may still run, \
                     and the lock {} stays held while it or a process it started holds the lock's \
                     descriptor; a later push that builds into that directory waits for it",
                    short(tip),
                    shown(&locked)
                )),
                Err(_) => Ok(()),
            }
        }
        (Err(_), _) => Ok(()),
    };
    settled(ran, closed)
}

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

fn checks_at(
    environ: &Environ,
    top: &Path,
    tree: &Path,
    tip: &Text,
    checks: &[Check],
    unit: Option<&mut Unit<'_>>,
) -> Result<Vec<String>, Exit> {
    let ran = checks_in(environ, top, tree, tip, checks, unit);
    let removed = remove(environ, tree);
    let cleared = match fs::remove_dir_all(tree) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    };
    if let Err(Ended::Unstopped(code, message)) = &ran {
        let _ = say(&format!("{NAME}: {message}"));
        return Err(*code);
    }
    cancel::check()?;
    let unstarted = !removed?;
    let failures = match ran {
        Ok(failures) => failures,
        Err(Ended::Cancelled(code) | Ended::Stream(code) | Ended::Unstopped(code, _)) => {
            return Err(code);
        }
        Err(Ended::Git(error)) => {
            return Err(fail(
                &format!("pre-push: {error}"),
                if unstarted { 1 } else { 2 },
            ));
        }
        Err(Ended::Fault(message)) => {
            return Err(fail(&format!("{NAME}: {message}"), 1));
        }
    };
    if unstarted {
        return Err(1);
    }
    if let Err(error) = cleared {
        return Err(fail(&format!("{NAME}: {}: {error}", shown(tree)), 1));
    }
    Ok(failures)
}

/// A row with `tools_target` keeps its build in [`TOOLS_TARGET`] under `top`, past the worktree's
/// removal, with Cargo's cache of rustc's answers disabled.
fn checks_in(
    environ: &Environ,
    top: &Path,
    tree: &Path,
    tip: &Text,
    checks: &[Check],
    mut unit: Option<&mut Unit<'_>>,
) -> Result<Vec<String>, Ended> {
    cancel::check().map_err(Ended::Cancelled)?;
    add(environ, tree, tip)?;
    let mut failures = Vec::new();
    for check in checks {
        cancel::check().map_err(Ended::Cancelled)?;
        let row = check.row();
        let argv = row.argv;
        let command = argv.join(" ");
        let said = say(&format!("pre-push: {}: {command}", short(tip)));
        cancel::check().map_err(Ended::Cancelled)?;
        said.map_err(Ended::Stream)?;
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
        let mut started = git::command(environ, program);
        if row.image {
            started.arg(tree);
        }
        started.args(args).current_dir(tree).process_group(0);
        let unit = if row.tools_target {
            unit.as_deref_mut()
        } else {
            None
        };
        let passed = match unit {
            None if row.tools_target => {
                unreachable!("run_checks takes the lock for each tip whose row placed holds for")
            }
            None => {
                let mut child = started
                    .spawn()
                    .map_err(|error| Ended::Fault(format!("{program}: {error}")))?;
                cancel::wait(&mut child, || true).map(|status| status.success())
            }
            Some(unit) => {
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
                started
                    .env("CARGO_TARGET_DIR", place.build())
                    .env("CARGO_BUILD_BUILD_DIR", place.build())
                    .env("CARGO_CACHE_RUSTC_INFO", "0");
                cancel::check().map_err(Ended::Cancelled)?;
                let mut leader = held
                    .spawn(started)
                    .map_err(|error| Ended::Fault(format!("{program}: {error}")))?;
                let passed = cancel::kept(&mut leader);
                unit.groups.push((leader, place.build().join(LOCK)));
                passed
            }
        };
        if !passed.map_err(|unwaited| ended(program, unwaited))? {
            failures.push(command);
        }
    }
    Ok(failures)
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
        Check::HostStop => Some(
            "the host stop controller's cases run on Linux alone, so this host runs none of them; the workspace job runs them",
        ),
        Check::Gameday => Some(
            "the game-day judge's cases run on Linux alone, so this host runs none of them; the workspace job runs them with every case of the crate once its workflow is enabled, and no CI job runs them until then",
        ),
        Check::Replay => {
            Some("the chaos receipt replay runs on Linux alone, so this host does not run it")
        }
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
            "the tip's Cargo.lock is a link, and Cargo would write the file the link names in \
             place of a lockfile in the tip's worktree"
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
fn ended(program: &str, unwaited: Unwaited) -> Ended {
    match unwaited {
        Unwaited::Cancelled(code) => Ended::Cancelled(code),
        Unwaited::Unstopped(code, error) => Ended::Unstopped(code, format!("{program}: {error}")),
        Unwaited::Failed(error) => Ended::Fault(format!("{program}: {error}")),
    }
}

/// A reader of one of Git's output streams: the stream's bytes to its end, or the read's error.
type Reader = thread::JoinHandle<io::Result<Vec<u8>>>;

/// `add` runs `git worktree add --quiet --detach <tree> <tip>`, reading its two output streams to their
/// ends on threads of their own. The leader stays unreaped until it has ended and both streams have
/// reached their ends, so a signal recorded while a process of the add's group holds a stream still stops
/// that group. A successful add whose standard output is not UTF-8 is a refusal.
fn add(environ: &Environ, tree: &Path, tip: &Text) -> Result<(), Ended> {
    let tip = argument(tip);
    let args = [
        OsStr::new("worktree"),
        "add".as_ref(),
        "--quiet".as_ref(),
        "--detach".as_ref(),
        tree.as_os_str(),
        &tip,
    ];
    let mut child = git::git_command(environ)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|error| Ended::Fault(format!("git: {error}")))?;
    let readers = drain(child.stdout.take())
        .and_then(|stdout| drain(child.stderr.take()).map(|stderr| (stdout, stderr)));
    let (stdout, stderr) = match readers {
        Ok(readers) => readers,
        Err(error) => {
            return Err(match cancel::stop(&mut child, false) {
                Ok(()) => Ended::Fault(format!("git: {error}")),
                Err(stopped) => Ended::Fault(format!(
                    "git: {error}; the stop that followed failed: {stopped}"
                )),
            });
        }
    };
    let status = cancel::wait(&mut child, || stdout.is_finished() && stderr.is_finished())
        .map_err(|unwaited| ended("git", unwaited))?;
    let stdout = drained(stdout)?;
    let stderr = drained(stderr)?;
    if status.success() {
        return String::from_utf8(stdout).map(drop).map_err(|error| {
            Ended::Git(GitError::NotUtf8(format!("{}: {error}", git::label(&args))))
        });
    }
    Err(Ended::Git(git::failed(&args, &stderr)))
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

/// `remove` runs `git worktree remove --force --force` on `tree` in its own process group, prints
/// `pre-push: could not remove worktree <tree>: <reason>` when it fails, and returns whether Git started.
/// `remove` converts CRLF and CR in Git's standard error to LF; for an error starting or waiting for Git it
/// formats `GitError::Start(error)`. It trims either reason before printing.
fn remove(environ: &Environ, tree: &Path) -> Result<bool, Exit> {
    let args = [
        OsStr::new("worktree"),
        "remove".as_ref(),
        "--force".as_ref(),
        "--force".as_ref(),
        tree.as_os_str(),
    ];
    let ran = git::git_command(environ)
        .args(args)
        .process_group(0)
        .output();
    let (reason, started) = match ran {
        Ok(output) if output.status.success() => return Ok(true),
        Ok(output) => (
            crate::text::newlines(String::from_utf8_lossy(&output.stderr).into_owned()),
            true,
        ),
        Err(error) => (GitError::Start(error).to_string(), false),
    };
    say(&format!(
        "pre-push: could not remove worktree {}: {}",
        shown(tree),
        strip_str(&reason)
    ))?;
    Ok(started)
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
    Unplaced {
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
#[derive(Clone, Copy)]
enum Open {
    Directory,
    Probe,
    Read,
}

#[cfg(target_os = "linux")]
fn open_at(dir: &File, name: &str, open: Open) -> Option<File> {
    use std::os::fd::{AsRawFd, FromRawFd};

    let name = std::ffi::CString::new(name).ok()?;
    let kind = match open {
        Open::Directory => libc::O_PATH | libc::O_DIRECTORY,
        Open::Probe => libc::O_PATH,
        Open::Read => libc::O_NONBLOCK | libc::O_NOCTTY,
    };
    let flags = kind | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: `name` is NUL-terminated and outlives the call, and `dir` is open for its borrow.
    // Each flag set opens an existing entry, so `openat` takes only `dirfd`, `path`, and `flags`.
    let opened = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags) };
    // SAFETY: a return of 0 or more is a new descriptor that this call alone owns.
    (opened >= 0).then(|| unsafe { File::from_raw_fd(opened) })
}

/// `link_at` returns `None` when `readlinkat` reports 32 bytes because an exact fit and a
/// truncated target produce the same count.
#[cfg(target_os = "linux")]
fn link_at(dir: &File, name: &str) -> Option<String> {
    use std::os::fd::AsRawFd;

    let name = std::ffi::CString::new(name).ok()?;
    let mut text = [0u8; 32];
    let (to, size) = (text.as_mut_ptr().cast(), text.len());
    // SAFETY: `name` is NUL-terminated and outlives the call, `dir` is open for its borrow, and
    // `to` is writable for `size` bytes.
    let read = unsafe { libc::readlinkat(dir.as_raw_fd(), name.as_ptr(), to, size) };
    let read = usize::try_from(read).ok().filter(|read| *read < size)?;
    String::from_utf8(text[..read].to_vec()).ok()
}

/// The opener keeps the same starting directory even if `root` is renamed or replaced. It resolves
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
fn filesystem(file: &File) -> io::Result<bool> {
    use std::os::fd::AsRawFd;

    let mut found = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `found` is writable for one `statfs`, and the descriptor is open for the borrow of `file`.
    let read = unsafe { libc::fstatfs(file.as_raw_fd(), found.as_mut_ptr()) };
    // SAFETY: the zeroed bytes are a valid `statfs`, which a `fstatfs` that returned 0 has filled.
    procfs(read, unsafe { found.assume_init() })
}

#[cfg(target_os = "linux")]
fn filesystem_at(path: &Path) -> io::Result<bool> {
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut found = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `path` is NUL-terminated and outlives the call, and `found` is writable for one `statfs`.
    let read = unsafe { libc::statfs(path.as_ptr(), found.as_mut_ptr()) };
    // SAFETY: the zeroed bytes are a valid `statfs`, which a `statfs` that returned 0 has filled.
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

/// `statfs` on the path of `holder` needs search permission alone. `O_PATH | O_NOFOLLOW` makes
/// the descriptor refer to the link itself, so `fstatfs` queries the link's filesystem.
#[cfg(target_os = "linux")]
fn link_filesystems(holder: &Path, link: &Path) -> [io::Result<bool>; 2] {
    use std::os::unix::fs::OpenOptionsExt;

    let flags = libc::O_PATH | libc::O_NOFOLLOW;
    let link = OpenOptions::new().read(true).custom_flags(flags).open(link);
    [
        filesystem_at(holder),
        link.and_then(|link| filesystem(&link)),
    ]
}

#[cfg(not(target_os = "linux"))]
fn link_filesystems(_: &Path, _: &Path) -> [io::Result<bool>; 2] {
    [Ok(false), Ok(false)]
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

/// `mount_id` returns `None` where the kernel reports no mount id, as Linux before 5.8 does.
///
/// # Errors
///
/// `mount_id` returns an error if `entry` contains a NUL byte, `statx` fails with an error other
/// than `ENOSYS`, or `statx` reports a mount id with an inode number different from `inode`.
#[cfg(target_os = "linux")]
fn mount_id(entry: &Path, inode: u64) -> io::Result<Option<u64>> {
    let path = std::ffi::CString::new(entry.as_os_str().as_bytes())?;
    let flags = libc::AT_SYMLINK_NOFOLLOW | libc::AT_NO_AUTOMOUNT;
    let mask = libc::STATX_INO | libc::STATX_MNT_ID;
    let mut found = std::mem::MaybeUninit::<libc::statx>::zeroed();
    let (path, to) = (path.as_ptr(), found.as_mut_ptr());
    // SAFETY: `path` points at a NUL-terminated string that outlives the call, and `to` is writable
    // for one `statx`.
    let read = unsafe { libc::syscall(libc::SYS_statx, libc::AT_FDCWD, path, flags, mask, to) };
    if read != 0 {
        let error = io::Error::last_os_error();
        let absent = error.raw_os_error() == Some(libc::ENOSYS);
        return if absent { Ok(None) } else { Err(error) };
    }
    // SAFETY: the zeroed bytes are a valid `statx`, and a call that returned 0 has written the
    // mask and each field the mask names.
    let found = unsafe { found.assume_init() };
    mounted(found.stx_mask, found.stx_ino, found.stx_mnt_id, inode)
}

#[cfg(target_os = "linux")]
fn mounted(mask: u32, found: u64, id: u64, inode: u64) -> io::Result<Option<u64>> {
    if mask & libc::STATX_MNT_ID == 0 {
        Ok(None)
    } else if mask & libc::STATX_INO == 0 {
        Err(io::Error::other("statx gave no inode number for the entry"))
    } else if found == inode {
        Ok(Some(id))
    } else {
        Err(io::Error::other("the entry changed while it was read"))
    }
}

#[cfg(not(target_os = "linux"))]
fn mount_id(_: &Path, _: u64) -> io::Result<Option<u64>> {
    Ok(None)
}

/// `remapped` expects `mounts` in [`MOUNTS`] format, including the final newline.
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
        Some((_, kind, _)) if served(kind) && mapping != Mapping::Whole => {
            Some(Exposure::Unplaced { mount: id })
        }
        Some((_, kind, own)) if served(kind) => {
            let maker = maker(own);
            (!maker.is_some_and(|maker| maker == user || maker == 0))
                .then_some(Exposure::Served { mount: id, maker })
        }
        Some(_) => None,
    }
}

/// The result of [`foreign_entry`]'s walk of a path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Walk {
    /// Every entry passed the walk's checks; `device` and `inode` identify the resolved directory.
    Reached { device: u64, inode: u64 },
    /// The path names no directory, for the entry and the [`Gap`] given.
    Missing(PathBuf, Gap),
    /// The first link that [`planted`] holds for, the first directory that [`barred`] holds for, or
    /// the first directory in which the walk looks a name up while [`writable`] holds for its mode.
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

pub(super) fn foreign_entry(
    trusted: Option<&Path>,
    path: &Path,
    user: u32,
    mapping: Mapping,
    mounts: Option<&[u8]>,
) -> Result<Walk, Unusable> {
    walked(
        trusted,
        path,
        user,
        mapping,
        mounts,
        mount_id,
        link_filesystems,
    )
}

/// `walked` resolves the absolute `path` from the root with `lstat` and follows each link through its
/// target. When `lstat` succeeds for `..`, `walked` removes the last component of the resolved path;
/// `/..` stays `/`.
/// `walked` judges each link with [`planted`] and each directory, `/` and the last one included,
/// with [`barred`]. Before it looks up a name other than `..` in a directory, it judges that
/// directory's mode with [`writable`].
/// `walked` tests each entry's mount id from `mount` with [`remapped`], and each link's two
/// filesystems from `links` with [`linked`].
/// `walked` accepts `trusted` and each ancestor of `trusted`.
///
/// # Errors
///
/// [`Unusable::Fault`] for a relative `path`, for an `lstat` error other than an absent path's, for
/// a link that cannot be read, and for a `mount` error other than `EPERM` and `EACCES`.
pub(super) fn walked(
    trusted: Option<&Path>,
    path: &Path,
    user: u32,
    mapping: Mapping,
    mounts: Option<&[u8]>,
    mount: impl Fn(&Path, u64) -> io::Result<Option<u64>>,
    links: impl Fn(&Path, &Path) -> [io::Result<bool>; 2],
) -> Result<Walk, Unusable> {
    let fault = |at: &Path, error: io::Error| Unusable::Fault(format!("{}: {error}", shown(at)));
    if !path.is_absolute() {
        return Err(Unusable::Fault(format!(
            "{}: the walk takes an absolute path",
            shown(path)
        )));
    }
    let top = Path::new("/");
    let mut path = path.to_path_buf();
    let mut followed = 0;
    loop {
        let (mut at, mut mode) = (top.to_path_buf(), 0);
        let mut reached = None;
        let mut names = path.components();
        loop {
            let Some(name) = names.next() else {
                return reached.ok_or_else(|| {
                    Unusable::Fault(format!("{}: the walk judged no directory", shown(&path)))
                });
            };
            if matches!(name, Component::Normal(_)) && writable(mode) {
                return Ok(Walk::Foreign(at, Exposure::Writable));
            }
            at.push(name);
            let found = match fs::symlink_metadata(&at) {
                Ok(found) => found,
                Err(error) if ignored(&error) => return Ok(Walk::Missing(at, Gap::Absent)),
                Err(error) => return Err(fault(&at, error)),
            };
            let above = name == Component::ParentDir;
            if above {
                at.pop();
                at.pop();
            }
            let id = match mount(&at, found.ino()) {
                Ok(id) => id,
                Err(error) => match error.raw_os_error() {
                    Some(code @ (libc::EPERM | libc::EACCES)) => {
                        return Ok(Walk::Foreign(at, Exposure::Denied(code)));
                    }
                    _ => return Err(fault(&at, error)),
                },
            };
            let exposure =
                if let Some(exposure) = id.and_then(|id| remapped(mounts, id, user, mapping)) {
                    Some(exposure)
                } else if found.is_symlink() {
                    linked(&links(at.parent().unwrap_or(top), &at)).or_else(|| {
                        planted(found.uid(), mode, user, mapping).then_some(Exposure::Linked)
                    })
                } else if found.is_dir() && !above && barred(found.uid(), mode, user, mapping) {
                    let last = names.as_path().as_os_str().is_empty() && at != top;
                    Some(if last {
                        Exposure::Owned(found.uid())
                    } else {
                        Exposure::Planted
                    })
                } else {
                    None
                };
            if let Some(exposure) = exposure
                && !trusted.is_some_and(|trusted| trusted.starts_with(&at))
            {
                return Ok(Walk::Foreign(at, exposure));
            }
            if found.is_symlink() {
                break;
            }
            if !found.is_dir() {
                return Ok(Walk::Missing(at, Gap::Other));
            }
            reached = Some(Walk::Reached {
                device: found.dev(),
                inode: found.ino(),
            });
            mode = found.mode();
        }
        if followed == MAX_LINKS {
            return Ok(Walk::Missing(at, Gap::Looped));
        }
        followed += 1;
        let target = fs::read_link(&at).map_err(|error| fault(&at, error))?;
        at.pop();
        path = at.join(target).join(names.as_path());
    }
}

/// Why the run has no directory to make a worktree in.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Unusable {
    /// The scratch parent `parent` is refused for `at`: itself, by [`exposed`], a directory its path is
    /// reached through, by [`writable`], or a link or a directory on the way, by [`foreign_entry`].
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
    /// The [`MOUNTS`] readings before and after each of the [`WALKS`] walks of `parent` differed.
    /// `exit` prints `pre-push: <sentence>` and returns 2.
    Shifting {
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
        match self {
            Self::Exposed {
                parent,
                at,
                exposure,
            } => {
                let (parent, entry) = (shown(parent), shown(at));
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
                         call that reads the mount of {entry} ({}), as a system-call filter does, \
                         so the tool cannot tell whether that mount maps user ids",
                        io::Error::from_raw_os_error(*code)
                    ),
                    Exposure::Owned(_)
                    | Exposure::Writable
                    | Exposure::Mapped
                    | Exposure::Unlisted
                    | Exposure::Served { .. }
                    | Exposure::Unplaced { .. } => {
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
                            _ => "is writable by its group or by other users and has no sticky bit"
                                .to_owned(),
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
                    Exposure::Planted if at == Path::new("/") => {
                        "every path passes through /, so push outside this container, or from a \
                         host or a user namespace whose root directory you or the initial \
                         namespace's root owns"
                            .to_owned()
                    }
                    Exposure::Writable if at == Path::new("/") => {
                        "every path passes through /, so clear its group and other write bits, \
                         or push from a host or a user namespace where only its owner can write /"
                            .to_owned()
                    }
                    Exposure::Planted => format!(
                        "set TMPDIR to a directory outside {entry} that you own and only you can \
                         write"
                    ),
                    Exposure::Procfs | Exposure::Unprobed => {
                        "set TMPDIR to the directory's own path".to_owned()
                    }
                    Exposure::Mapped => "set TMPDIR to a private directory reached only through \
                                         mounts that are not ID-mapped, or push outside this \
                                         container if / is one"
                        .to_owned(),
                    Exposure::Unlisted if at == Path::new("/") => {
                        "push with a view of /proc whose mountinfo lists that mount; inside a \
                         chroot, make its directory a mount first (mount --bind DIR DIR), or push \
                         outside it"
                            .to_owned()
                    }
                    Exposure::Unlisted => {
                        "push with a view of /proc whose mountinfo lists that mount".to_owned()
                    }
                    Exposure::Denied(_) => "push from a sandbox that allows statx".to_owned(),
                    Exposure::Served { .. } | Exposure::Unplaced { .. } if at == Path::new("/") => {
                        "every path passes through /, so push outside this container, or from a \
                         host whose root directory stands on another file system"
                            .to_owned()
                    }
                    Exposure::Served { .. } => {
                        "set TMPDIR to a directory on another file system".to_owned()
                    }
                    Exposure::Unplaced { .. } => {
                        "set TMPDIR to a directory on another file system, or push from the \
                         host's initial user namespace"
                            .to_owned()
                    }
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
                     /proc, or push from a sandbox that lets the tool read one of the two files",
                    shown(parent)
                ),
                2,
            )),
            Self::Shifting { parent } => Ok((
                format!(
                    "pre-push: the scratch directory {} is refused: the mount table in \
                     /proc/self/mountinfo changed while the scratch path was read, {WALKS} times \
                     in a row, so the tool has no reading of the path under one mount table; \
                     run the push again",
                    shown(parent)
                ),
                2,
            )),
            Self::Indistinct { parent, overflow } => {
                let cause = match overflow {
                    Some(id) => format!(
                        "kernel.overflowuid is {id}, and an account that a user namespace or a \
                         mount leaves unmapped reads as that id, as root or you do; push as an \
                         account whose id differs from it, have the administrator set \
                         kernel.overflowuid to another value, or push from a host or a user \
                         namespace that maps your user id and where the two differ"
                    ),
                    None => "this user namespace's map of user ids is not the initial \
                             namespace's one line, and /proc/sys/kernel/overflowuid cannot be \
                             read, so the tool cannot tell which owner root or an unmapped \
                             account reads as; push with a view of /proc that shows that file, \
                             or outside this sandbox"
                        .to_owned(),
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

/// `parent` is `TMPDIR` when it is set and not empty, else `/tmp`, as [`checked`] returns it.
fn parent() -> Result<PathBuf, Unusable> {
    let chosen = std::env::var_os("TMPDIR")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| OsString::from("/tmp"));
    checked(&chosen)
}

/// `checked` reads the mapping from procfs and judges every directory on the path, `/` included.
pub(super) fn checked(chosen: &OsStr) -> Result<PathBuf, Unusable> {
    checked_under(Path::new(PROC), None, chosen)
}

/// `checked_under` pins `root` once and hands that descriptor to the reader of [`checked_with`].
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
    checked_with(kernel(under(top)), trusted, chosen)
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

/// `checked_with` reads [`MOUNTS`], [`OVERFLOW`] and [`MAP`] through `file` and judges `chosen` by
/// [`Reading::owners`] through [`steady`], which rereads [`MOUNTS`] after each walk. When
/// [`Reading::blind`] holds, `checked_with` reports [`Unusable::Blind`]. When [`steady`] returns
/// `None`, `checked_with` reports [`Unusable::Shifting`]. Cancellation and failure to resolve
/// `chosen` to an absolute path take precedence over both reports.
pub(super) fn checked_with(
    file: impl Fn(&str, u64) -> Option<(Vec<u8>, u32)>,
    trusted: Option<&Path>,
    chosen: &OsStr,
) -> Result<PathBuf, Unusable> {
    let user = real_uid();
    let listing = || file(MOUNTS, MOUNTS_LIMIT).map(|(mounts, _)| mounts);
    let first = listing();
    let reading = reading(&file, user);
    if reading.blind() {
        return Err(unread(chosen, |parent| Unusable::Blind { parent }));
    }
    let judge = |mounts: Option<&[u8]>| judged(trusted, chosen, user, reading.owners(), mounts);
    steady(first, listing, judge)
        .unwrap_or_else(|| Err(unread(chosen, |parent| Unusable::Shifting { parent })))
}

/// `steady` calls `judge` with the last reading of [`MOUNTS`], starting from `first`, and then
/// calls `listing`. It returns the judgment when the new reading equals the reading `judge` used,
/// or when the judgment is [`Unusable::Cancelled`]. It returns `None` after [`WALKS`] judgments
/// that each ran between two different readings.
pub(super) fn steady<T>(
    first: Option<Vec<u8>>,
    listing: impl Fn() -> Option<Vec<u8>>,
    judge: impl Fn(Option<&[u8]>) -> Result<T, Unusable>,
) -> Option<Result<T, Unusable>> {
    let mut mounts = first;
    for _ in 0..WALKS {
        let judged = judge(mounts.as_deref());
        let again = listing();
        if again == mounts || matches!(judged, Err(Unusable::Cancelled(_))) {
            return Some(judged);
        }
        mounts = again;
    }
    None
}

/// `judged` makes `chosen` absolute against the working directory and reads, for the real user `user`
/// and `mapping`,
/// the status of each directory in which that path looks a name up, from the root down and through the
/// links along the path, and the owner of each entry [`foreign_entry`] tests.
///
/// # Errors
///
/// [`Unusable::Cancelled`] where a signal is recorded once the statuses are read, whatever the reads
/// gave; else [`Unusable::Exposed`] for the first directory above the path that is [`writable`], for the
/// entry [`foreign_entry`] returns, or for the path itself where [`exposed`] refuses it, and
/// [`Unusable::Fault`] where the working directory or a link on the way cannot be read, or a `stat` or
/// an `lstat` fails with another error than an absent path's.
pub(super) fn judged(
    trusted: Option<&Path>,
    chosen: &OsStr,
    user: u32,
    mapping: Mapping,
    mounts: Option<&[u8]>,
) -> Result<PathBuf, Unusable> {
    let walk = |parent: &Path| foreign_entry(trusted, parent, user, mapping, mounts);
    judged_by(chosen, user, mapping, walk, status)
}

pub(super) fn judged_by(
    chosen: &OsStr,
    user: u32,
    mapping: Mapping,
    walk: impl FnOnce(&Path) -> Result<Walk, Unusable>,
    status: impl FnOnce(&Path) -> Result<Option<fs::Metadata>, crate::ownership::PathError>,
) -> Result<PathBuf, Unusable> {
    let fault = |error: crate::ownership::PathError| Unusable::Fault(error.to_string());
    let read = || {
        let parent = bounded(chosen)?;
        if let Mapping::Indistinct { overflow } = mapping {
            return Err(Unusable::Indistinct { parent, overflow });
        }
        let (at, exposure) = match walk(&parent)? {
            Walk::Missing(at, gap) => return Err(Unusable::Missing { parent, at, gap }),
            Walk::Foreign(at, exposure) => (at, exposure),
            Walk::Reached { device, inode } => {
                let found = status(&parent).map_err(fault)?.filter(|found| {
                    found.is_dir() && (found.dev(), found.ino()) == (device, inode)
                });
                let Some(found) = found else {
                    return Err(Unusable::Fault(format!(
                        "{}: the path resolves to another entry than the directory its names \
                         and links give",
                        shown(&parent)
                    )));
                };
                match exposed(found.uid(), found.mode(), user, mapping) {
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
    };
    let read = read();
    cancel::check().map_err(Unusable::Cancelled)?;
    read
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

/// `make_tree` makes the worktree's directory.
///
/// # Errors
///
/// [`own`] or [`parent`] refuses the directory, cannot read it, or detects a recorded signal, the random bytes cannot be
/// read, a `mkdir` fails with another error than a taken name, or every name drawn is taken; the text
/// names the path where a `mkdir` failed.
fn make_tree(own: Option<&Path>) -> Result<PathBuf, Unusable> {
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
        match DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => return Ok(path),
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
