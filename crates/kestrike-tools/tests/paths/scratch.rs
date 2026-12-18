//! `Scratch` is the checked scratch directory of the tools crate's test code, for the suites that
//! make theirs through it: a directory the test process made itself, with mode 0700, which it
//! tries to remove by name on drop. The drop ignores a failed removal, so a case that must show
//! its tree removed looks for the name behind the drop.
//!
//! The entries `new` and `within` check the lineage of the parent they make the directory in:
//! every directory from the root down to the parent belongs to this user or root, and group and
//! others rename no entry in it but their own. The check reads the lineage from the root down, a
//! directory only behind every directory above it, and refuses at the first one its rule does not
//! pass, before it reads anything below. What it shows holds while the owners it trusts rename no
//! member of the lineage and relax no mode: under that condition only this user and root rename
//! the scratch's entry or one above it. The check reads the owner and the mode bits of each
//! directory as this process sees them, and nothing else of it: it reads no uid map. It trusts
//! three owner ids: this user's, the one [`root_id`] returns, and 0, which in a user namespace is
//! that namespace's root even where it does not denote the initial root. In a user namespace every
//! unmapped account reads as the overflow id. Where that id is this user's, 0 or the one
//! [`root_id`] returns, as it is where the namespace leaves the initial root unmapped, the check
//! does not tell such an account from a trusted one.
//! [`shared_above`] reads the same lineage in the same order by the stricter rule of the library's
//! `shared_directories`, for a suite that holds its scratch root to that rule. That rule is
//! stricter about the write bits. It reads owner ids the same way and trusts this user's and 0,
//! so it does not show that two owner ids name two accounts.
//!
//! Two builds compile this text. The library's unit tests include it from `src/paths_tests.rs`,
//! which re-exports its names, and the `tools` test executable includes it from
//! `tests/paths/helper.rs`, a module that holds no case, and re-exports it in `tests/paths/mod.rs`,
//! so both builds name the type `crate::paths::tests::Scratch`. The text names no path of either
//! crate: each includer supplies `SHARED` of the library's `ownership` module by `super::`, and the
//! text reads the real user id itself. The `tools` executable has the two checking entries alone:
//! the items this text marks `pub(super)`, `Scratch::unchecked` among them, end at the module that
//! includes it.
//! The library's unit tests add `Scratch::made` and `Scratch::under` in `src/paths_tests.rs`, which
//! check no lineage and trust the parent their caller passes.

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::SHARED;

/// `Scratch` is a directory the test process created itself, with mode 0700, and tries to remove on
/// drop: the drop ignores a failed removal. A name that already exists is left as it is and the
/// next name is tried.
///
/// Every value holds a directory that this process made by [`private_dir`]: the second field is
/// private, so this text alone builds a value, and it keeps the path at which the directory was
/// made. On drop a value removes by that path, whatever a holder writes into `.0`. The drop holds
/// no descriptor of the directory: a case that renames its own directory away leaves to the drop
/// whatever then stands at that path.
pub(crate) struct Scratch(pub(crate) PathBuf, PathBuf);

fn real_uid() -> u32 {
    rustix::process::getuid().as_raw()
}

/// `root_id` returns the id under which this process reads the initial user namespace's root: the
/// owner of the kernel's overflow file, which that root owns, or 0 where the file gives no status.
/// In a user namespace that maps this user alone, the directories of root read as the overflow id,
/// and directories owned by other unmapped accounts report the same ID. `exposed` trusts that owner
/// ID but still flags group- or other-writable members that lack the sticky bit.
pub(super) fn root_id() -> u32 {
    fs::metadata("/proc/sys/kernel/overflowuid").map_or(0, |status| status.uid())
}

/// `judged` returns the first member of `parent`'s lineage, from the root down to `parent`, that
/// `refused` holds for. It takes a resolved path and reads each member's own status, following no
/// link and passing over no member: it reads a member only behind every member above it, and it
/// reads nothing below the member it returns or panics at. What it returns holds while the owners
/// that `refused` passes rename no member of the lineage and relax no mode; the walk shows no
/// more. A member above `parent` that is absent or no directory stands in a resolved path only
/// where the lineage changed behind the resolution, and the account that changed it can put a
/// directory of its own there next.
///
/// # Panics
///
/// `judged` panics, naming the member, at the first member from the root whose status does not
/// read or that is no directory.
fn judged(parent: &Path, refused: impl Fn(&fs::Metadata) -> bool) -> Option<&Path> {
    let lineage: Vec<&Path> = parent.ancestors().collect();
    lineage.into_iter().rev().find(|member| {
        let status = fs::symlink_metadata(member)
            .unwrap_or_else(|error| panic!("{}: {error}", member.display()));
        let cause = if *member == parent {
            ""
        } else {
            ": the lineage changed behind its resolution"
        };
        assert!(
            status.is_dir(),
            "{} is no directory{cause}",
            member.display()
        );
        refused(&status)
    })
}

/// `exposes` holds for a directory of `status` that an account other than `uid`, `root` and 0
/// owns, or that group or others can write with no sticky bit. In a sticky directory of a trusted
/// owner, group and others rename their own entries alone. The rule reads the ids as this process
/// sees them and reads no uid map: it trusts 0 as the user namespace's root, even where 0 does not
/// denote the initial root, and it does not tell an unmapped account from a trusted one where the
/// overflow id is one of the three.
pub(super) fn exposes(status: &fs::Metadata, uid: u32, root: u32) -> bool {
    let open = status.mode() & SHARED != 0 && status.mode() & 0o1000 == 0;
    ![uid, root, 0].contains(&status.uid()) || open
}

/// `shares` holds for a directory of `status` that a user other than `user` and 0 owns or that
/// group or others can write, sticky or not: the rule of the library's `shared_directories`. It is
/// stricter than [`exposes`] about the write bits. It reads the owner's id as [`exposes`] does,
/// with the same limits: 0 is the user namespace's root, and an unmapped account whose overflow id
/// is `user` or 0 reads as trusted.
pub(super) fn shares(status: &fs::Metadata, user: u32) -> bool {
    ![user, 0].contains(&status.uid()) || status.mode() & SHARED != 0
}

/// `exposed` returns the first member of `parent`'s lineage, from the root down to `parent`, that
/// [`exposes`] holds for with `uid` and `root`. It reads the lineage by [`judged`], down to the
/// member it returns.
///
/// # Panics
///
/// `exposed` panics as [`judged`] does.
pub(super) fn exposed(parent: &Path, uid: u32, root: u32) -> Option<PathBuf> {
    judged(parent, |status| exposes(status, uid, root)).map(Path::to_path_buf)
}

/// `shared_above` returns the first member of `parent`'s lineage, from the root down to `parent`,
/// that [`shares`] holds for with this user, with the limits that rule's doc states for an owner's
/// id. The library's `shared_directories` reads the lineage from `parent` up, judges a link by its
/// target and passes over an absent member; `shared_above` reads it by [`judged`], down to the
/// member it returns. The list holds one member at the most: it is a list because the suites that
/// call it assert it empty and print it.
///
/// # Panics
///
/// `shared_above` panics as [`judged`] does.
pub(crate) fn shared_above(parent: &Path) -> Vec<PathBuf> {
    let user = real_uid();
    let first = judged(parent, |status| shares(status, user));
    first.map(Path::to_path_buf).into_iter().collect()
}

impl Scratch {
    /// `new` makes the directory in the canonical temporary directory. `label` is one fragment of
    /// the directory's name.
    ///
    /// # Panics
    ///
    /// `new` panics as [`Scratch::within`] does. Its refusals of an exposed lineage and of a path
    /// that holds `:` name the parent as the temporary directory and advise a change of `TMPDIR`;
    /// its other panics advise no change of `TMPDIR`.
    pub(crate) fn new(label: &str) -> Self {
        let parent = std::env::temp_dir();
        Self::checked(&parent, label, "the temporary directory", "set TMPDIR to")
    }

    /// `within` makes the directory in `parent`, with its links resolved. `label` is one fragment
    /// of the directory's name.
    ///
    /// # Panics
    ///
    /// `within` panics where [`exposed`] returns a member of the resolved parent's lineage: an
    /// account that renames the scratch directory's entry, or one above it, chooses what a case then
    /// writes and reads by name. `within` panics if the resolved path contains `:`, which splits a
    /// `PATH` entry, if `parent` does not resolve, and where [`exposed`] panics. Behind those checks
    /// it panics as [`Scratch::unchecked`] does, which makes the directory, and with the text of
    /// an error that entry returns.
    pub(crate) fn within(parent: &Path, label: &str) -> Self {
        Self::checked(parent, label, "the scratch parent", "use")
    }

    /// `checked` is [`Scratch::within`] with the words by which its resolution failure and its two
    /// refusals name `parent`, and the words those two refusals begin their advice with. Its other
    /// panics, of the lineage's read, of the label and of the making, take neither.
    fn checked(parent: &Path, label: &str, named: &str, advice: &str) -> Self {
        let parent = parent
            .canonicalize()
            .unwrap_or_else(|error| panic!("{named} {}: {error}", parent.display()));
        if let Some(member) = exposed(&parent, real_uid(), root_id()) {
            panic!(
                "{named} {} lies in {}, which another account owns or which group or others can \
                 write without the sticky bit; {advice} a private directory, one that you own and \
                 only you can write",
                parent.display(),
                member.display()
            );
        }
        if std::env::join_paths([&parent]).is_err() {
            panic!(
                "{named} {} holds ':', which splits a PATH value into two entries; {advice} a \
                 directory whose path holds no ':'",
                parent.display()
            );
        }
        Self::unchecked(&parent, label).unwrap_or_else(|error| panic!("{error}"))
    }

    /// `unchecked` makes the directory in `parent` by [`private_dir`] and checks nothing of
    /// `parent` but that its path is absolute. It passes over a taken name for the next. The
    /// checking entries call it behind their checks, and the library's unit tests give it to their
    /// callers as `Scratch::made` and `Scratch::under`.
    ///
    /// # Errors
    ///
    /// `unchecked` returns the error of a `mkdir` or a mode step that fails for another reason
    /// than a taken name, made again from its kind and a text: the path, a colon and the system's
    /// text. The error it returns holds no system error code.
    ///
    /// # Panics
    ///
    /// `unchecked` panics, before any `mkdir`, if `parent` is relative, since the drop removes by
    /// the spelling of the path the scratch was made at, and if `label` holds `/`: the directory
    /// would then lie below another one than `parent`.
    pub(super) fn unchecked(parent: &Path, label: &str) -> io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        assert!(
            parent.is_absolute(),
            "the scratch parent {} is relative; pass an absolute path: the drop removes the \
             directory by the spelling it was made at",
            parent.display()
        );
        assert!(
            !label.contains('/'),
            "the scratch label {label:?} holds '/', so its directory would not lie in {} itself; \
             pass one fragment of a file's name",
            parent.display()
        );
        loop {
            let at = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(
                "kestrike-tools-{label}-{}-{at}",
                std::process::id()
            ));
            match private_dir(&path) {
                Ok(()) => return Ok(Self(path.clone(), path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => {
                    let said = format!("{}: {error}", path.display());
                    return Err(io::Error::new(error.kind(), said));
                }
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.1);
    }
}

/// `private_dir` creates the directory `path` and then sets its mode to 0700 by `fchmodat` with
/// `AT_SYMLINK_NOFOLLOW`, so `fchmodat` rejects a symlink at `path`. The second step restores owner
/// bits that the umask cleared from the mode `mkdir` took.
pub(crate) fn private_dir(path: &Path) -> io::Result<()> {
    made_private(path, owner_only)
}

/// If `restrict` fails, `made_private` attempts cleanup with `fs::remove_dir`,
/// which removes an empty directory only.
pub(super) fn made_private(
    path: &Path,
    restrict: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    DirBuilder::new().mode(0o700).create(path)?;
    restrict(path).inspect_err(|_| {
        let _ = fs::remove_dir(path);
    })
}

fn owner_only(path: &Path) -> io::Result<()> {
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    // SAFETY: `name` keeps the NUL-terminated pathname valid until `fchmodat` returns.
    let changed = unsafe {
        libc::fchmodat(
            libc::AT_FDCWD,
            name.as_ptr(),
            0o700,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if changed == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
