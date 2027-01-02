//! [`HeldDirectory`] uses its directory descriptor for entry lookups, opens, renames, removals and listings.
//!
//! - HELD-DIRECTORY: each entry-name argument is one path component, resolved in the directory the descriptor
//!   was opened on. Operations stay anchored to the held directory even when its original path names another
//!   directory.

use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::{File, Metadata};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::behind_open::{BehindOpen, Opened};
use super::walk::{Directory, RECORDS};

/// [`open`](Self::open) opens the directory with `O_PATH | O_DIRECTORY`, requiring only search permission on
/// ancestor directories. [`duplicate`](Self::duplicate) holds a directory the caller opened, through a second
/// descriptor of the caller's open file description.
#[derive(Debug)]
pub struct HeldDirectory(File);

impl AsFd for HeldDirectory {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

/// A directory's mount ID, device and inode, read by one `statx`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) mount: u64,
    pub(crate) dev: u64,
    pub(crate) ino: u64,
}

/// The `InvalidData` cause of [`HeldDirectory::regular_placed`]. Each variant holds the entry's name.
#[derive(Debug)]
pub(crate) enum Misplaced {
    /// The opened file's mount ID, `file`, differs from the directory's, `directory`.
    OtherMount {
        name: OsString,
        file: u64,
        directory: u64,
    },
    /// [`HeldDirectory::mounts`] returned `Unsupported`; either descriptor's `statx` result can omit the
    /// mount ID or inode.
    NoMountId(OsString),
    /// The parent directory's open or a mount ID read failed with the held error.
    /// `reopened_for`, `HeldDirectory::link` and `reaches_held` hold an `Other` error here when they reach another file.
    Unread(OsString, io::Error),
}

impl Misplaced {
    pub(crate) fn of(error: &io::Error) -> Option<&Self> {
        error.get_ref()?.downcast_ref()
    }
}

impl std::fmt::Display for Misplaced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OtherMount {
                name,
                file,
                directory,
            } => write!(
                f,
                "the file {} stands on another mount (mount ID {file}) than its directory (mount ID {directory})",
                Path::new(name).display()
            ),
            Self::NoMountId(name) => write!(
                f,
                "the kernel reports no mount ID for the file {} or for its directory",
                Path::new(name).display()
            ),
            Self::Unread(name, error) => write!(
                f,
                "the mount of the file {} or of its directory could not be read: {error}",
                Path::new(name).display()
            ),
        }
    }
}

impl std::error::Error for Misplaced {}

/// What [`HeldDirectory::link_placed`] found at a name, on the directory's own mount, beside a caller's file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlacedLink {
    /// The entry the look pinned at the name is the caller's file, and the file has a link, at that name or
    /// at another: the link count is the file's over all its names. Where the file has a second name, this
    /// answer stands also behind an unlink of the pinned name and behind a rename of another file over it.
    Linked,
    /// The entry the look pinned is the caller's file, and the file has no link left: an unlink of its last
    /// entry, or a rename of another file over that entry, went behind the pin or was under way at it.
    Unlinked,
    /// The entry the look pinned is another file than the caller's.
    Another,
}

impl PlacedLink {
    /// What an entry of the device and inode `named` is beside a caller's file of the device and inode `own`
    /// that has `links` links: the identity first, and the link count only where the two are one file.
    pub(super) fn of(named: (u64, u64), own: (u64, u64), links: u64) -> Self {
        match (named == own, links) {
            (false, _) => Self::Another,
            (true, 0) => Self::Unlinked,
            (true, _) => Self::Linked,
        }
    }
}

#[cfg(test)]
thread_local! {
    /// [`Place::of`] and the identity readers' `statx` clear these mask bits from each answer they read on the
    /// calling thread.
    pub(crate) static UNREPORTED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// On the calling thread, the next `INTERRUPTED` calls of `attempt` return `EINTR` ahead of the `openat`
    /// system call.
    pub(crate) static INTERRUPTED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// `CALLS` counts the `openat` system calls that `attempt` makes on the calling thread.
    pub(crate) static CALLS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// A case scripts the errno of the calling thread's next [`HeldDirectory::exchange`]: the exchange fails with
    /// it ahead of its `renameat2` call, as on a file system that refuses `RENAME_EXCHANGE`.
    pub(crate) static EXCHANGE_ERRNO: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// On the calling thread, the next successful `pin` call runs the action stored in `PINNED` once before returning.
    pub(crate) static PINNED: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
    /// The next metadata read of a pin in [`reopened_regular`] on the calling thread fails with this errno.
    pub(crate) static UNEXAMINED: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// Setting `UNREAD` to `Some(errno)` makes the next mount comparison in [`HeldDirectory::placed`] on this thread fail with that errno.
    pub(crate) static UNREAD: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// Setting `MOUNTED` to `Some((file, directory))` makes the next [`HeldDirectory::mounts`] on this thread answer those two mount IDs with no `statx`, so the next mount comparison in [`HeldDirectory::placed`] answers an entry on another mount where they differ.
    pub(crate) static MOUNTED: std::cell::Cell<Option<(u64, u64)>> = const { std::cell::Cell::new(None) };
    /// Setting `LINKS` to `Some(count)` makes the next [`HeldDirectory::link_placed`] on this thread that
    /// reads its two files answer by that link count of the caller's file, which it leaves as it is.
    pub(crate) static LINKS: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// Setting `UNCOMPARED` to `Some(errno)` makes the next comparison of a reopened file with its pin on this thread fail with that errno.
    pub(crate) static UNCOMPARED: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// Setting `UNPLACED` to `Some((directory, errno))` makes the next [`Place::of`] on this thread whose
    /// descriptor is a directory, for `true`, or is none, for `false`, fail with that errno ahead of its
    /// `statx`. Every other read of a place runs, so a case fails the directory's mount read of
    /// [`HeldDirectory::mounts`] alone, or the entry's alone.
    pub(crate) static UNPLACED: std::cell::Cell<Option<(bool, i32)>> =
        const { std::cell::Cell::new(None) };
    /// The number of place reads that [`UNPLACED`] would fail, or that would lose the bits of [`UNREPORTED`],
    /// and that pass untouched first, on the calling thread: a case that sets it fails or narrows a later
    /// look at a descriptor, behind the looks that came first.
    pub(crate) static PLACES_SPARED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

impl Place {
    const MASK: u32 = libc::STATX_MNT_ID | libc::STATX_INO;

    /// `AT_STATX_DONT_SYNC` lets `statx` use cached attributes when available, which on a network file system
    /// can save a round trip to its server.
    ///
    /// # Errors
    ///
    /// `of` propagates `statx` failures and returns `Unsupported` if the kernel omits the mount ID or inode.
    pub(crate) fn of(held: &File) -> io::Result<Self> {
        #[cfg(test)]
        if let Some((directory, errno)) = UNPLACED.get()
            && held.metadata()?.is_dir() == directory
        {
            match PLACES_SPARED.get() {
                0 => {
                    UNPLACED.set(None);
                    return Err(io::Error::from_raw_os_error(errno));
                }
                spared => PLACES_SPARED.set(spared - 1),
            }
        }
        let found = statx_of(held, Self::MASK)?;
        #[cfg(test)]
        let found = {
            let mut found = found;
            match (UNREPORTED.get(), PLACES_SPARED.get()) {
                (0, _) => {}
                (unreported, 0) => found.stx_mask &= !unreported,
                (_, spared) => PLACES_SPARED.set(spared - 1),
            }
            found
        };
        Self::read(&found)
    }

    pub(super) fn read(found: &libc::statx) -> io::Result<Self> {
        if found.stx_mask & Self::MASK != Self::MASK {
            return Err(io::ErrorKind::Unsupported.into());
        }
        Ok(Self {
            mount: found.stx_mnt_id,
            dev: libc::makedev(found.stx_dev_major, found.stx_dev_minor),
            ino: found.stx_ino,
        })
    }
}

/// The `statx` record of the open file `held` for the fields of `mask`, by one call on the descriptor itself.
fn statx_of(held: &File, mask: u32) -> io::Result<libc::statx> {
    let mut found = std::mem::MaybeUninit::<libc::statx>::zeroed();
    // SAFETY: the path is an empty NUL-terminated string, which `AT_EMPTY_PATH` reads as the descriptor
    // itself. The borrow of `held` keeps the descriptor open through the call, and `found` is writable for
    // one `statx` record.
    let result = unsafe {
        libc::statx(
            held.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH | libc::AT_STATX_DONT_SYNC,
            mask,
            found.as_mut_ptr(),
        )
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the record is plain integers and every byte of it is initialized to zero ahead of the call.
    Ok(unsafe { found.assume_init() })
}

/// One look at an open file, by one `statx` of its descriptor: the file's type, its device and inode, and the
/// ID of the mount the descriptor stands on, `None` where the kernel reports none. The four are the open
/// file's and no name's: none of them changes while the descriptor stays open, and a mount keeps its ID for
/// as long as a descriptor stands on it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sight {
    mode: u16,
    pub(crate) dev: u64,
    pub(crate) ino: u64,
    pub(crate) mount: Option<u64>,
}

impl Sight {
    /// # Errors
    ///
    /// `of` propagates `statx` failures and returns `Unsupported` if the kernel omits the type or the inode.
    pub(crate) fn of(held: &File) -> io::Result<Self> {
        let needed = libc::STATX_TYPE | libc::STATX_INO;
        let found = statx_of(held, needed | libc::STATX_MNT_ID)?;
        if found.stx_mask & needed != needed {
            return Err(io::ErrorKind::Unsupported.into());
        }
        Ok(Self {
            mode: found.stx_mode,
            dev: libc::makedev(found.stx_dev_major, found.stx_dev_minor),
            ino: found.stx_ino,
            mount: (found.stx_mask & libc::STATX_MNT_ID != 0).then_some(found.stx_mnt_id),
        })
    }

    pub(crate) fn is_dir(&self) -> bool {
        libc::mode_t::from(self.mode) & libc::S_IFMT == libc::S_IFDIR
    }

    pub(crate) fn is_symlink(&self) -> bool {
        libc::mode_t::from(self.mode) & libc::S_IFMT == libc::S_IFLNK
    }
}

/// # Errors
///
/// `InvalidInput` for an empty name, `.`, `..`, and a name that holds `/` or a NUL byte.
fn component(name: &OsStr) -> io::Result<CString> {
    HeldDirectory::admits(name)?;
    CString::new(name.as_bytes()).map_err(|_| io::ErrorKind::InvalidInput.into())
}

/// `openat` returns `EINTR` when a signal handler installed without `SA_RESTART` runs while the open waits.
/// `openat` can block waiting for a FIFO peer, a lease break, or a response from a network or user-space file system.
/// `opened_at` tolerates eight consecutive `EINTR` results and returns `Interrupted` on the ninth.
pub(crate) const OPEN_RETRIES: u32 = 8;

impl HeldDirectory {
    /// `open` follows a final symbolic link and holds the resulting directory.
    ///
    /// # Errors
    ///
    /// `open` propagates the open error, including `ENOTDIR` when `path` resolves to a non-directory.
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        opened_path(path, libc::O_PATH | libc::O_DIRECTORY, 0).map(Self)
    }

    /// `containing` holds the directory of `path`'s last component and returns that component. A bare file name
    /// selects the current directory.
    ///
    /// # Errors
    ///
    /// `containing` returns `InvalidInput` when `path.file_name()` is `None` or `path` continues past that name,
    /// as `record/` and `record/.` do, and propagates errors from opening the parent directory.
    pub(crate) fn containing(path: &Path) -> io::Result<(Self, &OsStr)> {
        let (parent, name) = Self::split(path)?;
        Ok((Self::open(parent)?, name))
    }

    /// `split` uses the bytes of `path` to identify the parent that `containing` opens and the final file name.
    ///
    /// # Errors
    ///
    /// `split` returns `InvalidInput` when `path.file_name()` is `None` or `path` continues past that name.
    pub(crate) fn split(path: &Path) -> io::Result<(&Path, &OsStr)> {
        let name = path
            .file_name()
            .filter(|name| path.as_os_str().as_bytes().ends_with(name.as_bytes()))
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        Ok((parent, name))
    }

    pub(crate) fn metadata(&self) -> io::Result<Metadata> {
        self.0.metadata()
    }

    /// `try_clone` returns a second descriptor of the held directory, which keeps the directory open after `self` closes.
    pub fn try_clone(&self) -> io::Result<Self> {
        self.0.try_clone().map(Self)
    }

    /// # Errors
    ///
    /// `sync` returns `EBADF` for a directory held through `O_PATH` and propagates every other `fsync` error.
    pub fn sync(&self) -> io::Result<()> {
        self.0.sync_all()
    }

    /// The returned `Self` keeps the directory open after the caller closes `directory`.
    pub fn duplicate(directory: std::os::fd::BorrowedFd<'_>) -> io::Result<Self> {
        let held = Self(File::from(directory.try_clone_to_owned()?));
        match held.metadata()?.is_dir() {
            true => Ok(held),
            false => Err(io::Error::from_raw_os_error(libc::ENOTDIR)),
        }
    }

    /// The descriptor ties the file system check to the held directory even if its path changes. A failed read
    /// answers `false`.
    pub(crate) fn is_local(&self) -> bool {
        self.file_system_type().is_ok_and(super::local_fs::local)
    }

    /// The held descriptor keeps the lookup tied to the same directory even if its path changes.
    pub(crate) fn file_system_type(&self) -> io::Result<super::local_fs::Magic> {
        super::binder::file_system_type(self.0.as_fd())
    }

    /// The path names the held directory while `self` lives when the resolving thread can follow the link under
    /// `/proc/thread-self/fd` and holds the descriptor at the same number.
    pub(crate) fn anchored(&self) -> std::path::PathBuf {
        Path::new("/proc/thread-self/fd").join(self.0.as_raw_fd().to_string())
    }

    /// `admits` returns `InvalidInput` for an empty name, `.`, `..`, or a name that holds `/` or a NUL byte.
    pub(crate) fn admits(name: &OsStr) -> io::Result<()> {
        let bytes = name.as_bytes();
        if matches!(bytes, b"" | b"." | b"..") || bytes.contains(&b'/') || bytes.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(())
    }

    pub(crate) fn alias(&self, other: &File) -> io::Result<Alias> {
        alias(&self.0, other)
    }

    pub(crate) fn alias_of(&self, other: &Self) -> io::Result<Alias> {
        alias(&self.0, &other.0)
    }

    pub(crate) fn is(&self, other: &Metadata) -> io::Result<bool> {
        let own = self.metadata()?;
        Ok((own.dev(), own.ino()) == (other.dev(), other.ino()))
    }

    /// `regular` opens the pinned entry for data only if it is a regular file, even if `name` later refers to a
    /// different entry.
    ///
    /// # Errors
    ///
    /// `regular` propagates errors from pinning `name`, including `NotFound` for a missing entry, and from
    /// [`reopened_regular`].
    pub(crate) fn regular(&self, name: &OsStr, write: bool) -> io::Result<File> {
        reopened_regular(name, &self.pinned(name)?, write)
    }

    pub(crate) fn pinned(&self, name: &OsStr) -> io::Result<File> {
        pin(Some(self.0.as_fd()), &component(name)?)
    }

    /// `regular_at` opens `path` for data as [`regular`](Self::regular) opens an entry of a held directory.
    ///
    /// # Errors
    ///
    /// `regular_at` propagates errors from pinning `path`, including `NotFound` for a missing entry, and from
    /// [`reopened_regular`].
    pub(crate) fn regular_at(path: &Path, write: bool) -> io::Result<File> {
        let pinned = pin(None, &named(path)?)?;
        reopened_regular(path.as_os_str(), &pinned, write)
    }

    /// `mode` specifies the requested permissions when `flags` create an entry.
    ///
    /// # Errors
    ///
    /// `entry` returns `InvalidInput` if `name` is empty, equals `.` or `..`, or contains `/` or a NUL byte. It
    /// propagates errors from `openat`.
    /// `entry` returns `Interrupted` when `EINTR` ends the first `openat` call and each of its [`OPEN_RETRIES`] retries.
    pub fn entry(&self, name: &OsStr, flags: libc::c_int, mode: libc::mode_t) -> io::Result<File> {
        self.openat(&component(name)?, flags, mode)
    }

    fn openat(&self, name: &CStr, flags: libc::c_int, mode: libc::mode_t) -> io::Result<File> {
        opened_at(Some(self.0.as_fd()), name, flags, mode)
    }

    /// `unnamed` opens an unnamed regular file for reading and writing in the held directory. The caller's umask
    /// filters the requested mode `0o600`. The flags `O_TMPFILE | O_RDWR` leave the file linkable, so
    /// [`link`](Self::link) can give it a directory entry.
    ///
    /// # Errors
    ///
    /// `unnamed` propagates `openat` errors, `EOPNOTSUPP` when the file system rejects `O_TMPFILE` and `EISDIR`
    /// when the kernel predates `O_TMPFILE`.
    pub(crate) fn unnamed(&self) -> io::Result<File> {
        self.unnamed_with(0o600)
    }

    /// # Errors
    ///
    /// `unnamed_with` propagates `openat` errors, including `EOPNOTSUPP` when the file system rejects `O_TMPFILE`.
    pub(crate) fn unnamed_with(&self, mode: libc::mode_t) -> io::Result<File> {
        self.openat(c".", libc::O_TMPFILE | libc::O_RDWR, mode)
    }

    /// `inherits_acl` answers whether the held directory carries a default ACL, the attribute
    /// `system.posix_acl_default`. A file system applies a directory's default ACL to a file created there in
    /// the umask's place. The read names the directory by the descriptor's `/proc/thread-self/fd` path, since
    /// `fgetxattr` refuses an `O_PATH` descriptor.
    ///
    /// # Errors
    ///
    /// `inherits_acl` returns `Ok(false)` when `getxattr` sets `errno` to `ENODATA` or `EOPNOTSUPP` and for an
    /// attribute of no bytes, and propagates every other `getxattr` error.
    pub(crate) fn inherits_acl(&self) -> io::Result<bool> {
        let at = CString::new(format!("/proc/thread-self/fd/{}", self.0.as_raw_fd()))
            .expect("a decimal descriptor path holds no NUL byte");
        // SAFETY: the path and the attribute's name are NUL-terminated and outlive the call, the borrow of
        // `self` keeps the descriptor the path names open through it, and a null buffer of size 0 asks for the
        // attribute's size alone.
        let size = unsafe {
            libc::getxattr(
                at.as_ptr(),
                c"system.posix_acl_default".as_ptr(),
                std::ptr::null_mut(),
                0,
            )
        };
        if size >= 0 {
            return Ok(size > 0);
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ENODATA | libc::EOPNOTSUPP) => Ok(false),
            _ => Err(error),
        }
    }

    /// `openat` and `linkat` use the same `descriptors` handle, so both source lookups start in the same directory even
    /// if a mount covers `/proc/thread-self/fd` between calls. An existing entry at `name`, a dangling symbolic link
    /// included, makes `linkat` fail with `EEXIST` and stays unchanged.
    ///
    /// # Errors
    ///
    /// `link` propagates the name-validation errors of [`component`] and the errors of `linkat`. An existing entry
    /// yields `AlreadyExists`. `link` returns `InvalidData` carrying [`Misplaced::Unread`] ahead of `linkat` when the
    /// source lookup reaches another file than `file`.
    pub(crate) fn link(&self, file: &File, name: &OsStr) -> io::Result<()> {
        let to = component(name)?;
        let descriptors = Self::open(Path::new("/proc/thread-self/fd"))?;
        let from = CString::new(file.as_raw_fd().to_string())
            .expect("a decimal descriptor number holds no NUL byte");
        let reached = descriptors.openat(&from, libc::O_PATH, 0)?;
        if !same_place(&reached, file)? {
            let error = io::Error::other(
                "the link through /proc/thread-self/fd reached another file than the one to link",
            );
            let cause = Misplaced::Unread(name.to_owned(), error);
            return Err(io::Error::new(io::ErrorKind::InvalidData, cause));
        }
        // SAFETY: `from` and `to` are NUL-terminated and outlive the call. The borrow of `file` keeps the descriptor
        // named by `from` open. `descriptors` and the borrow of `self` keep both directory descriptors open through
        // `linkat`.
        let linked = unsafe {
            libc::linkat(
                descriptors.0.as_raw_fd(),
                from.as_ptr(),
                self.0.as_raw_fd(),
                to.as_ptr(),
                libc::AT_SYMLINK_FOLLOW,
            )
        };
        if linked != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// # Errors
    ///
    /// `make_directory` propagates the name-validation errors of [`component`] and the errors of `mkdirat`, including
    /// `AlreadyExists` when `name` identifies an entry of any type.
    pub(crate) fn make_directory(&self, name: &OsStr, mode: libc::mode_t) -> io::Result<()> {
        let name = component(name)?;
        // SAFETY: `name` is NUL-terminated and outlives the call, and the borrow of `self` keeps the directory's
        // descriptor open through it.
        if unsafe { libc::mkdirat(self.0.as_raw_fd(), name.as_ptr(), mode) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// # Errors
    ///
    /// `remove_directory` propagates the name-validation errors of [`component`] and the errors of `unlinkat`,
    /// including `DirectoryNotEmpty` when the directory at `name` holds an entry.
    pub(crate) fn remove_directory(&self, name: &OsStr) -> io::Result<()> {
        let name = component(name)?;
        let flags = libc::AT_REMOVEDIR;
        // SAFETY: `name` is NUL-terminated and outlives the call, and the borrow of `self` keeps the directory's
        // descriptor open through it.
        if unsafe { libc::unlinkat(self.0.as_raw_fd(), name.as_ptr(), flags) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// `link_metadata` returns the metadata of the entry itself: for a symbolic link, the link's own.
    ///
    /// # Errors
    ///
    /// `link_metadata` propagates lookup errors from [`entry`](Self::entry), including `NotFound` for an absent
    /// entry and `PermissionDenied` when the held directory denies search.
    pub fn link_metadata(&self, name: &OsStr) -> io::Result<Metadata> {
        let entry = self.entry(name, libc::O_PATH | libc::O_NOFOLLOW, 0)?;
        Opened::Named(name).read("fstat", || entry.metadata())
    }

    /// `target_metadata` follows a symbolic link at `name` and returns the target's metadata.
    ///
    /// # Errors
    ///
    /// `target_metadata` propagates [`entry`](Self::entry)'s errors, including `NotFound` for an absent entry
    /// and for a dangling link.
    pub fn target_metadata(&self, name: &OsStr) -> io::Result<Metadata> {
        let entry = self.entry(name, libc::O_PATH, 0)?;
        Opened::Named(name).read("fstat", || entry.metadata())
    }

    /// # Errors
    ///
    /// `subdirectory` propagates [`entry`](Self::entry)'s errors, including `ENOTDIR` when `name` identifies a
    /// symbolic link or a regular file.
    pub(crate) fn subdirectory(&self, name: &OsStr) -> io::Result<Self> {
        let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        self.entry(name, flags, 0).map(Self)
    }

    /// `parent` opens `..` of the held directory. From a mount's root, `..` leads to the directory above the
    /// mount point, except where a mount covers that directory: `parent` then returns the covering mount's
    /// root. At the calling process's root directory, `..` names that root. The lookup needs search permission
    /// on the held directory.
    pub(crate) fn parent(&self) -> io::Result<Self> {
        self.openat(c"..", libc::O_PATH | libc::O_DIRECTORY, 0)
            .map(Self)
    }

    /// # Errors
    ///
    /// `place` returns the `statx` error, and `Unsupported` when the kernel's answer omits the mount ID or the
    /// inode.
    pub(crate) fn place(&self) -> io::Result<Place> {
        Place::of(&self.0)
    }

    /// `mounts` returns the mount ID of `other` and then the held directory's.
    ///
    /// # Errors
    ///
    /// `mounts` propagates `statx` errors and returns `Unsupported` if the kernel omits the mount ID or
    /// inode for either descriptor.
    pub(crate) fn mounts(&self, other: &File) -> io::Result<(u64, u64)> {
        #[cfg(test)]
        if let Some(scripted) = MOUNTED.take() {
            return Ok(scripted);
        }
        let directory = self.place()?.mount;
        Ok((Place::of(other)?.mount, directory))
    }

    /// # Errors
    ///
    /// `shares_mount` propagates the errors of [`mounts`](Self::mounts).
    pub(crate) fn shares_mount(&self, other: &File) -> io::Result<bool> {
        let (file, directory) = self.mounts(other)?;
        Ok(file == directory)
    }

    pub(crate) fn placed(&self, name: &OsStr) -> io::Result<File> {
        let pinned = self.pinned(name)?;
        #[cfg(test)]
        let failed = UNREAD.take().map(io::Error::from_raw_os_error);
        #[cfg(not(test))]
        let failed = None;
        let name = name.to_owned();
        let cause = match failed.map_or_else(|| self.mounts(&pinned), Err) {
            Ok((file, directory)) if file == directory => return Ok(pinned),
            Ok((file, directory)) => Misplaced::OtherMount {
                name,
                file,
                directory,
            },
            Err(error) if error.kind() == io::ErrorKind::Unsupported => Misplaced::NoMountId(name),
            Err(error) => Misplaced::Unread(name, error),
        };
        Err(io::Error::new(io::ErrorKind::InvalidData, cause))
    }

    /// `regular_placed` pins `name`, requires the pinned entry to share this directory's mount
    /// ([`mounts`](Self::mounts)), and then opens it for data as [`regular`](Self::regular) does. A
    /// file mounted at `name` stands on a different mount.
    ///
    /// # Errors
    ///
    /// `regular_placed` propagates errors from pinning `name`, including `NotFound` for a missing entry, and
    /// from [`reopened_regular`]. It returns `InvalidData` carrying [`Misplaced::OtherMount`] with both mount
    /// IDs when the mounts differ, [`Misplaced::NoMountId`] when [`mounts`](Self::mounts) returns
    /// `Unsupported`, and [`Misplaced::Unread`] for every other error of [`mounts`](Self::mounts).
    /// `regular_placed` returns an error when the reopened file and the pinned file have different [`Place`] values.
    pub(crate) fn regular_placed(&self, name: &OsStr, write: bool) -> io::Result<File> {
        reopened_regular(name, &self.placed(name)?, write)
    }

    /// # Errors
    ///
    /// `unlink` returns `InvalidInput` if `name` is empty, equals `.` or `..`, or contains `/` or a NUL byte. It
    /// propagates `unlinkat` errors, including `EISDIR` when `name` identifies a directory.
    pub fn unlink(&self, name: &OsStr) -> io::Result<()> {
        let name = component(name)?;
        // SAFETY: `name` is NUL-terminated and outlives the call, and the borrow of `self` keeps the directory's
        // descriptor open through it.
        if unsafe { libc::unlinkat(self.0.as_raw_fd(), name.as_ptr(), 0) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// `rename` replaces an entry at `to`. Both names resolve in the held directory.
    ///
    /// # Errors
    ///
    /// `rename` returns `InvalidInput` if either name is empty, equals `.` or `..`, or contains `/` or a NUL byte.
    /// It propagates `renameat` errors.
    pub fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        let (from, to) = (component(from)?, component(to)?);
        let directory = self.0.as_raw_fd();
        // SAFETY: both names are NUL-terminated and outlive the call, and the borrow of `self` keeps the
        // directory's descriptor open through it.
        if unsafe { libc::renameat(directory, from.as_ptr(), directory, to.as_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// `rename_noreplace` renames `from` to `to` in the held directory. If `to` already names an entry, it leaves
    /// both entries unchanged.
    ///
    /// # Errors
    ///
    /// `rename_noreplace` propagates the name-validation errors of [`component`] for either name and the errors of
    /// `renameat2`, including `AlreadyExists` when `to` names an entry and `NotFound` when `from` is absent.
    /// `EINVAL` can indicate that the file system lacks support for `RENAME_NOREPLACE`.
    pub(crate) fn rename_noreplace(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        let (from, to) = (component(from)?, component(to)?);
        let directory = self.0.as_raw_fd();
        let flags = libc::RENAME_NOREPLACE;
        // SAFETY: both names are NUL-terminated and outlive the call, and the borrow of `self` keeps the
        // directory's descriptor open through it.
        let renamed =
            unsafe { libc::renameat2(directory, from.as_ptr(), directory, to.as_ptr(), flags) };
        if renamed != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// `exchange` swaps the entries at `one` and `other` in the held directory in one call, `renameat2` with
    /// `RENAME_EXCHANGE`: each name then links the entry the other linked, and at no instant does either name
    /// link nothing or a third entry. It removes no entry and changes no file.
    ///
    /// # Errors
    ///
    /// `exchange` propagates the name-validation errors of [`component`] for either name and the errors of
    /// `renameat2`, including `NotFound` when either name links nothing. `EINVAL` can indicate that the file
    /// system lacks support for `RENAME_EXCHANGE`, and `ENOSYS` that the kernel has no `renameat2`. A refused
    /// exchange leaves both names linking what they linked.
    pub(crate) fn exchange(&self, one: &OsStr, other: &OsStr) -> io::Result<()> {
        let (one, other) = (component(one)?, component(other)?);
        #[cfg(test)]
        if let Some(errno) = EXCHANGE_ERRNO.take() {
            return Err(io::Error::from_raw_os_error(errno));
        }
        let directory = self.0.as_raw_fd();
        let flags = libc::RENAME_EXCHANGE;
        // SAFETY: both names are NUL-terminated and outlive the call, and the borrow of `self` keeps the
        // directory's descriptor open through it.
        let exchanged =
            unsafe { libc::renameat2(directory, one.as_ptr(), directory, other.as_ptr(), flags) };
        if exchanged != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// `links` reports whether `name`, read as the link itself, has the device and inode of `file`. The result
    /// applies only to the entry observed during lookup.
    ///
    /// # Errors
    ///
    /// `links` propagates the lookup error, including `NotFound` when `name` is absent.
    pub(crate) fn links(&self, name: &OsStr, file: &File) -> io::Result<bool> {
        let named = self.link_metadata(name)?;
        let own = Opened::Descriptor(file).read("fstat", || file.metadata())?;
        Ok((named.dev(), named.ino()) == (own.dev(), own.ino()))
    }

    /// `link_placed` pins `name`, holds the pinned entry to this directory's mount
    /// ([`placed`](Self::placed)) and compares it with `file`: by device and inode first, and then by the
    /// link count of `file`. So a name that another file took reads [`PlacedLink::Another`] also where
    /// `file` has lost its last link. The result applies only to the entry pinned during the lookup.
    ///
    /// The link count is the one of `file` over all its names, and no count of `name`. A count of 0 gives
    /// [`PlacedLink::Unlinked`]. A count above 0 shows that some name links `file`: where `file` has a second
    /// name, it hides an unlink of `name`, and a rename of another file over `name`, behind the pin. A caller
    /// that acts on `name` behind [`PlacedLink::Linked`] acts on what `name` links at its own call.
    ///
    /// # Errors
    ///
    /// `link_placed` propagates the pin's error, including `NotFound` when `name` links nothing. It returns
    /// `InvalidData` carrying [`Misplaced::OtherMount`] with both mount IDs when the pinned entry stands on
    /// another mount than the directory, [`Misplaced::NoMountId`] when [`mounts`](Self::mounts) returns
    /// `Unsupported`, and [`Misplaced::Unread`] for every other error of [`mounts`](Self::mounts). An
    /// `fstat` that fails returns an error that carries [`BehindOpen`] with the descriptor it read: `name`
    /// for the pinned entry, and `file`'s descriptor number for `file`. That error keeps the read's kind,
    /// except that `NotFound` becomes `Other`, so no caller reads it as a name that links nothing.
    pub(crate) fn link_placed(&self, name: &OsStr, file: &File) -> io::Result<PlacedLink> {
        let pinned = self.placed(name)?;
        let named = stated(Opened::Named(name), &pinned)?;
        let own = stated(Opened::Descriptor(file), file)?;
        let (named, of) = ((named.dev(), named.ino()), (own.dev(), own.ino()));
        #[cfg(test)]
        if let Some(links) = LINKS.take() {
            return Ok(PlacedLink::of(named, of, links));
        }
        Ok(PlacedLink::of(named, of, own.nlink()))
    }

    /// Whether [`link_placed`](Self::link_placed) answers [`PlacedLink::Linked`].
    ///
    /// # Errors
    ///
    /// The errors of [`link_placed`](Self::link_placed).
    pub(crate) fn links_placed(&self, name: &OsStr, file: &File) -> io::Result<bool> {
        Ok(self.link_placed(name, file)? == PlacedLink::Linked)
    }

    /// `readable` opens the held directory for reading: a directory sync and a listing need such a descriptor.
    ///
    /// # Errors
    ///
    /// `readable` propagates `openat` errors, including `EACCES` when the directory's mode withholds read
    /// permission from the caller.
    pub(crate) fn readable(&self) -> io::Result<File> {
        self.openat(c".", libc::O_RDONLY | libc::O_DIRECTORY, 0)
    }

    /// `names` preserves the order in which [`Directory::rest`] yields names.
    ///
    /// # Errors
    ///
    /// `names` propagates errors from [`readable`](Self::readable) and [`Directory::rest`].
    pub(crate) fn names(&self) -> io::Result<Vec<OsString>> {
        self.names_where(|_| true)
    }

    /// `names_where` runs `keep` on each name [`Directory::rest`] yields, borrowed from the listing's buffer, and
    /// copies the names `keep` accepts, in the listing's order.
    ///
    /// # Errors
    ///
    /// `names_where` propagates errors from [`readable`](Self::readable) and [`Directory::rest`].
    pub fn names_where(&self, keep: impl FnMut(&[u8]) -> bool) -> io::Result<Vec<OsString>> {
        self.names_within(usize::MAX, keep)
    }

    /// `limit` applies to the entire listing, including names `keep` rejects.
    ///
    /// # Errors
    ///
    /// `names_within` returns an error of kind `Other` when the listing holds more than `limit` names. It
    /// propagates errors from [`readable`](Self::readable) and [`Directory::rest`].
    pub(crate) fn names_within(
        &self,
        limit: usize,
        mut keep: impl FnMut(&[u8]) -> bool,
    ) -> io::Result<Vec<OsString>> {
        let listing = Directory::from(self.readable()?);
        let mut names = Vec::new();
        let mut listed = 0_usize;
        listing.rest(&mut vec![0; RECORDS], |name| {
            listed = listed.saturating_add(1);
            if listed <= limit && keep(name.to_bytes()) {
                names.push(OsString::from_vec(name.to_bytes().to_vec()));
            }
        })?;
        if listed > limit {
            let overfull = format!("the listing holds more than {limit} entries");
            return Err(io::Error::other(overfull));
        }
        Ok(names)
    }
}

/// Reads the metadata of `file`, the object `opened` names, by `fstat`. A read that fails returns an error
/// that carries [`BehindOpen`] with `opened`, so the error names the descriptor it belongs to. The error
/// keeps the read's kind, except that `NotFound` becomes `Other`, as [`Opened::read`] tells it.
fn stated(opened: Opened<'_>, file: &File) -> io::Result<Metadata> {
    let read = opened.read("fstat", || file.metadata());
    read.map_err(|source| {
        if (source.get_ref()).is_some_and(|cause| cause.is::<BehindOpen>()) {
            return source;
        }
        let cause = BehindOpen {
            operation: "fstat",
            opened: opened.to_string(),
            source,
        };
        io::Error::new(cause.source.kind(), cause)
    })
}

/// `past_pin` maps `NotFound` from `step` to `Other` so callers can distinguish a failed step behind a pin from a missing entry.
pub(crate) fn past_pin(step: &'static str) -> impl Fn(io::Error) -> io::Error {
    move |error| match error.kind() {
        io::ErrorKind::NotFound => io::Error::other(format!("the {step} found no entry: {error}")),
        _ => error,
    }
}

/// `pinned` must be an `O_PATH` descriptor. For a symbolic link, `reopened_regular` returns `ELOOP`, matching an
/// `O_NOFOLLOW` open. For a directory it returns `EISDIR` under `write`, matching a write open of a directory, and
/// `InvalidData` otherwise. Other nonregular files also yield `InvalidData`.
///
/// # Errors
///
/// `reopened_regular` propagates errors from [`Opened::read`] for `pinned.metadata()` and from [`reopened`].
pub(crate) fn reopened_regular(name: &OsStr, pinned: &File, write: bool) -> io::Result<File> {
    regular(name, pinned, write)?;
    reopened(Path::new(name).file_name().unwrap_or(name), pinned, write)
}

/// [`reopened_regular`] for reading, for a read that takes the file's text as evidence. The opened file is the
/// pin's only where the kernel reports the whole [`Place`] of both descriptors and the two are one: where it
/// reports no mount ID for one of them, [`reopened_regular`] takes the two for one file by device and inode
/// alone, which is no proof for such a read. The comparison is the reopen's one comparison, and no second
/// look follows it.
///
/// # Errors
///
/// The errors of [`reopened_regular`]. A place that cannot be read, `NotFound` among its errors, and a place
/// whose mount ID the kernel does not report return `InvalidData` carrying [`Misplaced::Unread`], as an
/// opened file at another place does.
pub(crate) fn reopened_evidence(name: &OsStr, pinned: &File) -> io::Result<File> {
    regular(name, pinned, false)?;
    let name = Path::new(name).file_name().unwrap_or(name);
    reopened_for(name, pinned, libc::O_RDONLY, whole_place)
}

/// Whether `pinned` pins a file that [`reopened_regular`] reopens: a regular file, or under `write` no
/// directory, by the pin's own metadata.
fn regular(name: &OsStr, pinned: &File, write: bool) -> io::Result<()> {
    #[cfg(test)]
    let failed = UNEXAMINED.take().map(io::Error::from_raw_os_error);
    #[cfg(not(test))]
    let failed = None;
    let examined = || failed.map_or_else(|| pinned.metadata(), Err);
    let kind = Opened::Named(name).read("fstat", examined)?.file_type();
    if kind.is_symlink() {
        return Err(io::Error::from_raw_os_error(libc::ELOOP));
    }
    if kind.is_dir() && write {
        return Err(io::Error::from_raw_os_error(libc::EISDIR));
    }
    if !kind.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

/// `pinned` must be an `O_PATH` descriptor; its `/proc/thread-self/fd` path names the pinned file while `pinned`
/// lives. The open asks to read, and to write as well under `write`.
///
/// # Errors
///
/// `reopened` maps `NotFound` from the descriptor-path open to `Other` so callers can distinguish a missing
/// descriptor path from a missing record. It returns `Interrupted` when `EINTR` ends the first open attempt and
/// each of its [`OPEN_RETRIES`] retries. It propagates all other open errors unchanged.
/// When the opened file's [`Place`] differs from the pin's, `reopened` returns `InvalidData` carrying [`Misplaced::Unread`] with an `Other` error describing the mismatch.
/// When a [`Place`] read fails, `reopened` returns `InvalidData` carrying [`Misplaced::Unread`] with that read's error.
pub(crate) fn reopened(name: &OsStr, pinned: &File, write: bool) -> io::Result<File> {
    let access = match write {
        true => libc::O_RDWR,
        false => libc::O_RDONLY,
    };
    reopened_for(name, pinned, access, same_place)
}

/// [`reopened`] for writing alone: the open asks the file for write permission alone, so it takes a file whose
/// mode withholds reading from the caller.
///
/// # Errors
///
/// The errors of [`reopened`].
pub(crate) fn reopened_write_only(name: &OsStr, pinned: &File) -> io::Result<File> {
    reopened_for(name, pinned, libc::O_WRONLY, same_place)
}

/// Opens the file `pinned` pins through its `/proc/thread-self/fd` path for `access`, one of `O_RDONLY`,
/// `O_WRONLY` and `O_RDWR`, with `O_NONBLOCK | O_NOCTTY`. `name` names the entry in the error of an opened
/// file whose [`Place`] is not the pin's, by `same`.
fn reopened_for(
    name: &OsStr,
    pinned: &File,
    access: libc::c_int,
    same: fn(&File, &File) -> io::Result<bool>,
) -> io::Result<File> {
    let named = CString::new(format!("/proc/thread-self/fd/{}", pinned.as_raw_fd()))
        .expect("a decimal descriptor path holds no NUL byte");
    let flags = access | libc::O_NONBLOCK | libc::O_NOCTTY;
    let reopen = past_pin("reopen of a pinned entry through /proc/thread-self/fd");
    let file = opened_at(None, &named, flags, 0).map_err(reopen)?;
    #[cfg(test)]
    let failed = UNCOMPARED.take().map(io::Error::from_raw_os_error);
    #[cfg(not(test))]
    let failed = None;
    let compared = failed.map_or_else(|| same(&file, pinned), Err);
    let same = compared.and_then(|same| match same {
        true => Ok(()),
        false => Err(io::Error::other(
            "the reopen through /proc/thread-self/fd reached another file than the pinned entry",
        )),
    });
    match same {
        Ok(()) => Ok(file),
        Err(error) => {
            let cause = Misplaced::Unread(name.to_owned(), error);
            Err(io::Error::new(io::ErrorKind::InvalidData, cause))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Alias {
    Other,
    Same,
    Mounts(u64, u64),
}

pub(crate) fn alias(one: &File, other: &File) -> io::Result<Alias> {
    let (first, second) = (one.metadata()?, other.metadata()?);
    if (first.dev(), first.ino()) != (second.dev(), second.ino()) {
        return Ok(Alias::Other);
    }
    match (Place::of(one), Place::of(other)) {
        (Ok(first), Ok(second)) if first.mount != second.mount => {
            Ok(Alias::Mounts(first.mount, second.mount))
        }
        (Err(error), _) | (_, Err(error)) if error.kind() != io::ErrorKind::Unsupported => {
            Err(error)
        }
        _ => Ok(Alias::Same),
    }
}

fn same_place(one: &File, other: &File) -> io::Result<bool> {
    Ok(alias(one, other)? == Alias::Same)
}

/// Whether the kernel reports one whole [`Place`] for `one` and `other`. A place it does not report whole is
/// an error, and no answer.
fn whole_place(one: &File, other: &File) -> io::Result<bool> {
    Ok(Place::of(one)? == Place::of(other)?)
}

pub fn reaches_held(path: &Path, held: BorrowedFd<'_>) -> io::Result<()> {
    let held = File::from(held.try_clone_to_owned()?);
    let same = HeldDirectory::open(path).and_then(|opened| same_place(&opened.0, &held));
    let same = same.and_then(|same| match same {
        true => Ok(()),
        false => Err(io::Error::other(
            "the path reached another directory than the held one",
        )),
    });
    same.map_err(|error| {
        let cause = Misplaced::Unread(path.as_os_str().to_owned(), error);
        io::Error::new(io::ErrorKind::InvalidData, cause)
    })
}

/// Opens `path` with `flags` by the file's bounded open, so each flag reaches the kernel as given: the standard
/// library's open clears from its custom flags what the C library's access mask holds, and `O_PATH` is in the
/// mask of some.
///
/// # Errors
///
/// `InvalidInput` for a path that holds a NUL byte; the open's error; and `Interrupted` when `EINTR` ends the
/// first open attempt and each of its [`OPEN_RETRIES`] retries.
pub(crate) fn opened_path(path: &Path, flags: libc::c_int, mode: libc::mode_t) -> io::Result<File> {
    opened_at(None, &named(path)?, flags, mode)
}

/// The bytes of `path` as the C string an open takes.
///
/// # Errors
///
/// `InvalidInput` for a path that holds a NUL byte.
fn named(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(|_| io::ErrorKind::InvalidInput.into())
}

/// `entry_of` resolves `name` relative to the directory pinned by `above`, even if that directory moves.
pub(crate) fn entry_of(above: &File, name: &OsStr, flags: libc::c_int) -> io::Result<File> {
    opened_at(Some(above.as_fd()), &component(name)?, flags, 0)
}

pub(crate) fn parent_of(below: &File) -> io::Result<File> {
    opened_at(
        Some(below.as_fd()),
        c"..",
        libc::O_PATH | libc::O_DIRECTORY,
        0,
    )
}

/// `link_target` reads the target of the symbolic link `link` pins, through that `O_PATH | O_NOFOLLOW` descriptor.
///
/// # Errors
///
/// `link_target` propagates `readlinkat` errors and returns `InvalidData` for targets of 4096 bytes or more.
pub(crate) fn link_target(link: &File) -> io::Result<std::path::PathBuf> {
    let mut target = vec![0_u8; 4096];
    // SAFETY: the empty name is NUL-terminated and static, the borrow of `link` keeps its descriptor open through
    // the call, and `target` is writable for its whole length.
    let read = unsafe {
        libc::readlinkat(
            link.as_raw_fd(),
            c"".as_ptr(),
            target.as_mut_ptr().cast(),
            target.len(),
        )
    };
    let read = usize::try_from(read).map_err(|_| io::Error::last_os_error())?;
    if read >= target.len() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    target.truncate(read);
    Ok(OsString::from_vec(target).into())
}

fn pin(directory: Option<BorrowedFd<'_>>, name: &CStr) -> io::Result<File> {
    let pinned = opened_at(directory, name, libc::O_PATH | libc::O_NOFOLLOW, 0)?;
    #[cfg(test)]
    if let Some(act) = PINNED.take() {
        act();
    }
    Ok(pinned)
}

fn opened_at(
    directory: Option<BorrowedFd<'_>>,
    name: &CStr,
    flags: libc::c_int,
    mode: libc::mode_t,
) -> io::Result<File> {
    let mut retries = OPEN_RETRIES;
    loop {
        match attempt(directory, name, flags, mode) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted && retries > 0 => {
                retries -= 1;
            }
            opened => return opened,
        }
    }
}

fn attempt(
    directory: Option<BorrowedFd<'_>>,
    name: &CStr,
    flags: libc::c_int,
    mode: libc::mode_t,
) -> io::Result<File> {
    #[cfg(test)]
    if let Some(left) = INTERRUPTED.get().checked_sub(1) {
        INTERRUPTED.set(left);
        return Err(io::Error::from_raw_os_error(libc::EINTR));
    }
    #[cfg(test)]
    CALLS.set(CALLS.get() + 1);
    let above = directory.map_or(libc::AT_FDCWD, |directory| directory.as_raw_fd());
    // SAFETY: `name` is NUL-terminated and outlives the `openat` call. `openat` reads its variadic `mode`
    // argument only when `flags` include `O_CREAT` or `O_TMPFILE`; the caller always supplies `mode`.
    let fd = unsafe { libc::openat(above, name.as_ptr(), flags | libc::O_CLOEXEC, mode) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a nonnegative result is a descriptor this process now owns.
    Ok(unsafe { File::from_raw_fd(fd) })
}
