//! `Scratch` is the one checked scratch directory of the tools crate's test code: a directory the
//! test process made itself, with mode 0700, under a parent whose lineage it has checked, which it
//! removes by name on drop. Under that check no other account renames the entry or one above it.
//!
//! Two builds compile this text. The library's unit tests include it from `src/paths_tests.rs`,
//! which re-exports its names, and the `tools` test executable declares it in `tests/paths/mod.rs`,
//! so both builds name the type `crate::paths::tests::Scratch`. The text names no path of either
//! crate: each includer supplies `SHARED` and `shared_directories_for` of the library's `ownership`
//! module by `super::`, and the text reads the real user id itself.

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{SHARED, shared_directories_for};

/// `Scratch` is a directory the test process created itself, with mode 0700, and removes on drop. A name
/// that already exists is left as it is and the next name is tried.
pub(crate) struct Scratch(pub(crate) PathBuf);

fn real_uid() -> u32 {
    // SAFETY: `getuid` takes no argument, touches no memory of the caller and always succeeds.
    unsafe { libc::getuid() }
}

/// `root_id` returns the id under which this process reads the initial user namespace's root: the
/// owner of the kernel's overflow file, which that root owns, or 0 where the file gives no status.
/// In a user namespace that maps this user alone, the directories of root read as the overflow id,
/// and directories owned by other unmapped accounts report the same ID. `exposed` trusts that owner
/// ID but still flags group- or other-writable members that lack the sticky bit.
pub(super) fn root_id() -> u32 {
    fs::metadata("/proc/sys/kernel/overflowuid").map_or(0, |status| status.uid())
}

/// `exposed` returns the first member of `parent`'s lineage that [`shared_directories_for`] returns
/// for `uid` and that an account other than `uid`, `root` and 0 owns, or that group or others can
/// write with no sticky bit. Both functions trust UID 0. In a sticky directory of a trusted owner,
/// group and others rename their own entries alone.
pub(super) fn exposed(parent: &Path, uid: u32, root: u32) -> Option<PathBuf> {
    let shared =
        shared_directories_for(parent, uid).expect("the lineage of the scratch parent reads");
    shared.into_iter().find(|member| {
        let status = fs::metadata(member).expect("a member of the lineage reads");
        let open = status.mode() & SHARED != 0 && status.mode() & 0o1000 == 0;
        ![uid, root, 0].contains(&status.uid()) || open
    })
}

impl Scratch {
    /// `new` makes the directory in the canonical temporary directory.
    ///
    /// # Panics
    ///
    /// `new` panics as [`Scratch::within`] does, and names the parent as the temporary directory
    /// and `TMPDIR` as the setting to change.
    pub(crate) fn new(label: &str) -> Self {
        let parent = std::env::temp_dir();
        Self::checked(&parent, label, "the temporary directory", "set TMPDIR to")
    }

    /// `within` makes the directory in `parent`, with its links resolved.
    ///
    /// # Panics
    ///
    /// `within` panics where [`exposed`] returns a member of the resolved parent's lineage: an
    /// account that renames the scratch directory's entry, or one above it, chooses what a case then
    /// writes and reads by name. `within` panics if the resolved path contains `:`, which splits a
    /// `PATH` entry, and if `parent` does not resolve.
    pub(crate) fn within(parent: &Path, label: &str) -> Self {
        Self::checked(parent, label, "the scratch parent", "use")
    }

    /// `checked` is [`Scratch::within`] with the words its two refusals name `parent` by and begin
    /// their advice with.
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
        Self::under(&parent, label)
    }

    /// `under` makes the directory in `parent` by [`private_dir`] and trusts `parent`: the caller
    /// passes a directory in which only this user and root rename entries.
    pub(crate) fn under(parent: &Path, label: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let at = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(
                "kestrike-tools-{label}-{}-{at}",
                std::process::id()
            ));
            match private_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{}: {error}", path.display()),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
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
