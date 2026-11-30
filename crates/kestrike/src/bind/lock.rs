//! The owner lock: one exclusive lock per owner state directory, which that
//! owner's binding, release and run share. Owners on one host use distinct
//! directories, so distinct locks.
//!
//! The device locks: one exclusive lock per PCI address. Every holder of a
//! device lock, an owner's bind or release or a running SPDK driver, must use
//! the same lock directory for host-wide device exclusion. Each acquisition
//! opens the lock directory once and checks through that descriptor that it
//! is a directory, that its mode has all group and other permission bits
//! cleared, and that its owner matches the owner of `/proc/self`. procfs
//! reports the thread-group leader's effective user ID as the owner of the
//! target of `/proc/self`, so the check compares against the caller's
//! effective user ID when all threads of the process hold the same
//! credentials. Each acquisition opens the lock entry through the
//! descriptor's `/proc/self/fd` path, which binds the lookup to the checked
//! directory when procfs is mounted at `/proc` and the calling thread
//! shares the thread-group leader's descriptor table: the path resolves the
//! descriptor's number in the leader's table.
//! With those bits clear, a process adds, removes or
//! replaces an entry there only as the directory's owner or with a
//! capability that overrides file permissions.
//!
//! The type, mode and owner checks cover the lock directory alone and govern
//! acquisition: a held lock stays held whatever mode or owner the directory
//! takes while it is held. The caller must protect the lock directory's
//! ancestors against replacement: a user who can replace an ancestor can
//! redirect the lock path to another directory, which passes the check only
//! when its owner matches the owner of `/proc/self` and its group and other
//! permission bits are clear. `acquire` creates a missing lock directory as
//! its caller, so a user who can rename an entry of an ancestor can also move
//! a held lock's directory aside, and the next acquisition of the same
//! address then takes its lock in a new directory while the first holder
//! keeps its own. A binder and a driver share a lock directory
//! only when its owner matches each process's `/proc/self` owner. Each
//! process must satisfy the owner check even when a capability grants it
//! access to the lock entry.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::mappings::{Mappings, MappingsError};

pub(crate) const DEVICE_LOCKS: &str = "/run/kestrike-bind";

fn lock_file(path: &Path, mode: u32) -> io::Result<File> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(mode)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    file.try_lock()?;
    Ok(file)
}

/// `OwnerLock` holds one state directory's lock for the lifetime of its open file.
///
/// The file lock excludes other processes. Within the process the lock stays on one thread: it is not `Sync`, so
/// readers and the one records writer that borrow it shared, such as the fresh path's local records beside the driver
/// its connect attaches, run on the thread that holds it and never at once.
///
/// ```compile_fail,E0277
/// fn shared_across_threads<T: Sync>() {}
/// shared_across_threads::<kestrike::bind::OwnerLock>();
/// ```
#[derive(Debug)]
pub struct OwnerLock {
    _file: File,
    state_dir: PathBuf,
    _one_thread: std::marker::PhantomData<std::cell::Cell<()>>,
}

/// If [`OwnerLock`] implements `Sync`, two `AmbiguousIfSync` implementations apply and the lookup becomes ambiguous.
/// Stable rustdoc accepts any compile error for the `OwnerLock` doctest, including a stale path.
#[cfg(test)]
const _: () = {
    trait AmbiguousIfSync<A> {
        fn item() {}
    }
    impl<T: ?Sized> AmbiguousIfSync<()> for T {}
    impl<T: ?Sized + Sync> AmbiguousIfSync<u8> for T {}
    let _ = <OwnerLock as AmbiguousIfSync<_>>::item;
};

impl OwnerLock {
    /// Takes the lock in `state_dir` without waiting.
    ///
    /// # Errors
    ///
    /// `acquire` returns `WouldBlock` while another holder has the lock, `PermissionDenied` for an opened non-regular lock entry such as a FIFO with a reader, and the open error otherwise; a FIFO without a reader fails the open with `ENXIO`.
    pub fn acquire(state_dir: &Path) -> io::Result<Self> {
        // `Path::parent` of a bare file name is the empty path, which
        // `canonicalize` refuses; the current directory holds the file then.
        let state_dir = if state_dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            state_dir
        };
        let state_dir = fs::canonicalize(state_dir)?;
        let file = lock_file(&state_dir.join("bind.lock"), 0o666)?;
        Ok(Self {
            _file: file,
            state_dir,
            _one_thread: std::marker::PhantomData,
        })
    }

    pub(crate) fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    /// Reads the mappings file of the locked directory, so the binding a
    /// driver attaches is the one this lock serializes.
    ///
    /// # Errors
    ///
    /// [`Mappings::read_regular`]'s errors: `Io` for an absent or unreadable
    /// file, `ELOOP` for a final symbolic link, `InvalidData` for a
    /// non-regular, oversized or non-UTF-8 file, then the parse errors of
    /// [`Mappings::read`].
    pub fn mappings(&self) -> Result<Mappings, MappingsError> {
        Mappings::read_regular(&self.state_dir.join("mappings"))
    }
}

/// A device's lock, held as long as the open file it was taken on.
#[derive(Debug)]
pub struct DeviceLock {
    _file: File,
}

impl DeviceLock {
    /// Acquires `bdf`'s lock in `dir` if `dir` passes the permission checks and its owner matches the owner of
    /// `/proc/self`.
    ///
    /// If the first directory open fails, `acquire` requests recursive creation with mode `0o700` and retries the
    /// open after successful creation. The lookup of `<bdf>.lock` starts at the checked directory's descriptor,
    /// through its `/proc/self/fd` path; `bdf` must be one path component, as a PCI address is.
    ///
    /// Every holder of an address's lock must name the same `dir`. `acquire` checks `dir` alone, so the caller keeps
    /// `dir` and each directory above it from replacement by another user while any guard of that directory is
    /// held.
    ///
    /// # Errors
    ///
    /// - The metadata read of `/proc/self` runs before `dir` is touched, and its error propagates, as on a host
    ///   with no procfs mounted at `/proc`.
    /// - Creation errors propagate: an existing regular file, a dangling symlink or a symlink to a non-directory at
    ///   `dir` yields `AlreadyExists`.
    /// - `PermissionDenied`, before any lock entry is opened or made, when the open after creation finds a
    ///   symlink to a directory as the final component of `dir`, or when the descriptor's metadata shows a
    ///   non-directory, any group or other permission bit, or an owner other than the owner of `/proc/self`. The
    ///   owner refusal's message names `dir`, its owner and the expected owner. A trailing `/` or `/.` after a
    ///   symlink makes it a traversed component, which the open follows, and the checks then judge its target.
    ///   Other errors of the open after creation, and metadata errors, propagate.
    /// - `WouldBlock` while another holder has the lock. `PermissionDenied` for an opened non-regular lock entry
    ///   such as a FIFO with a reader, `ENXIO` for a FIFO without a reader and `ELOOP` for a symlink lock entry;
    ///   other open and locking errors propagate.
    pub fn acquire(dir: &Path, bdf: &str) -> io::Result<Self> {
        let owner = fs::metadata("/proc/self")?.uid();
        Self::acquire_for_owner(dir, bdf, owner)
    }

    fn acquire_for_owner(dir: &Path, bdf: &str, owner: u32) -> io::Result<Self> {
        let held = match open_directory(dir) {
            Ok(held) => held,
            Err(_) => {
                DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
                // Recursive creation can succeed when `dir` is a symlink to a directory. If `open_directory`
                // encounters a symlink as the final component of `dir`, it fails with `ENOTDIR` or `ELOOP`, mapped
                // to `PermissionDenied`.
                open_directory(dir).map_err(|error| match error.raw_os_error() {
                    Some(libc::ENOTDIR | libc::ELOOP) => io::ErrorKind::PermissionDenied.into(),
                    _ => error,
                })?
            }
        };
        let meta = held.metadata()?;
        if !meta.is_dir() || meta.mode() & 0o077 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if meta.uid() != owner {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "device lock directory {} has owner {}, expected owner {owner}",
                    dir.display(),
                    meta.uid()
                ),
            ));
        }
        let path = format!("/proc/self/fd/{}/{bdf}.lock", held.as_raw_fd());
        let file = lock_file(Path::new(&path), 0o600)?;
        Ok(Self { _file: file })
    }

    /// [`acquire`](Self::acquire) with `owner` as the expected owner, so a test can exercise owner-mismatch
    /// rejection on its own directory by supplying a different UID.
    #[cfg(test)]
    pub(super) fn acquire_expecting_owner(dir: &Path, bdf: &str, owner: u32) -> io::Result<Self> {
        Self::acquire_for_owner(dir, bdf, owner)
    }
}

/// Opens `dir` as a path descriptor of a directory: a symlink as the final component of `dir` fails with `ENOTDIR`
/// or `ELOOP`, and
/// `O_PATH` opens a caller's directory whose mode withholds read permission, such as `0o300`. `read(true)`
/// meets the access mode `OpenOptions` requires; the kernel ignores the access mode under `O_PATH`.
fn open_directory(dir: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)
}
