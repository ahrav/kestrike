//! [`Files`] exposes each file operation used for mark writes, evidence locking, probes, lookups,
//! and seal reads and syncs. Each default method but [`Files::read_synced`] and [`Files::standing`]
//! calls the corresponding system call; `read_synced` reads a file, syncs it through
//! [`Files::fsync`] and reads it again past the page cache through [`Files::read_at`], and `standing`
//! makes one `fstatat` of a name and classifies the entry against a file's identity. A test
//! implements [`Files`] to fail or observe one step
//! and keeps the defaults for the rest; [`Disk`] keeps every default. Every descriptor opens with
//! `O_CLOEXEC`.

use std::ffi::{CString, OsStr};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::gameday::{FileId, ReadError, Standing, SyncSteps, read_file_with};
use crate::text::Text;

/// Whether [`Files::open_directory`] follows a link at the path's last component.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Links {
    Follow,
    Refuse,
}

/// Each `Files` method exposes a step that a test can override independently. [`Files::read_synced`]
/// composes several of them, and [`Files::standing`] classifies the result of its one lookup.
pub trait Files {
    /// `open(path, O_RDONLY | O_DIRECTORY)`, with `O_NOFOLLOW` under [`Links::Refuse`].
    fn open_directory(&self, path: &Path, links: Links) -> io::Result<File> {
        let flags = match links {
            Links::Follow => libc::O_DIRECTORY,
            Links::Refuse => libc::O_DIRECTORY | libc::O_NOFOLLOW,
        };
        OpenOptions::new().read(true).custom_flags(flags).open(path)
    }

    /// `open(directory, O_TMPFILE | O_WRONLY, 0644)`: a file in the directory that has no name.
    fn open_unnamed(&self, directory: &Path) -> io::Result<File> {
        OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_TMPFILE)
            .mode(0o644)
            .open(directory)
    }

    /// One `write(2)`, which may take fewer bytes than it is given. A write that reaches
    /// `RLIMIT_FSIZE` can return a short count. An attempt to extend the file from that limit raises
    /// SIGXFSZ, whose default action terminates the process.
    fn write(&self, file: &File, bytes: &[u8]) -> io::Result<usize> {
        let mut file = file;
        file.write(bytes)
    }

    /// `fsync(2)` of a file.
    fn fsync(&self, file: &File) -> io::Result<()> {
        file.sync_all()
    }

    /// One `pread(2)` of `file` at `offset` into `buffer`, which may return fewer bytes than the
    /// buffer holds. Reads with `O_DIRECT` bypass the page cache. `O_DIRECT` belongs to the open
    /// file description, so duplicates of `file` share the flag.
    fn read_at(&self, file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
        file.read_at(buffer, offset)
    }

    /// `fsync(2)` of an open directory, which makes its entries durable on storage that honors it.
    fn fsync_directory(&self, directory: &File) -> io::Result<()> {
        directory.sync_all()
    }

    /// `linkat` of `/proc/self/fd/<file>` to `name` in `directory` with `AT_SYMLINK_FOLLOW`, which
    /// names the open file. `linkat` resolves a relative `name` from `directory` and an absolute
    /// `name` from the root.
    fn link(&self, file: &File, directory: &File, name: &OsStr) -> io::Result<()> {
        linkat(file, directory, name)
    }

    /// `fstat` of `file`: the identity that [`Files::standing`] compares a name with.
    fn file_id(&self, file: &File) -> io::Result<FileId> {
        FileId::of(file)
    }

    /// `fstat` of `file`: the number of names the file has, 0 for an unnamed file with no link.
    fn link_count(&self, file: &File) -> io::Result<u64> {
        file.metadata().map(|status| status.nlink())
    }

    /// One `fstatat` of `name` in `directory` with `AT_SYMLINK_NOFOLLOW`. A successful lookup
    /// classifies `name` against `created` as [`FileId::standing`] specifies. A writer calls it
    /// after a link of the created file to `name`
    /// returns an error, while a descriptor of that file stays open.
    fn standing(&self, directory: &File, created: FileId, name: &OsStr) -> io::Result<Standing> {
        created.standing(directory, name)
    }

    /// `unlink(2)` of `/proc/self/fd/<directory>` joined with `name`. `Path::join` puts an absolute
    /// `name` in place of the directory's path. During path resolution, each `..` selects the parent of
    /// the directory reached at that component.
    fn unlink(&self, directory: &File, name: &OsStr) -> io::Result<()> {
        fs::remove_file(proc_path(directory).join(name))
    }

    /// `flock(LOCK_EX | LOCK_NB)`. A lock held through another open file description is the system's
    /// `EWOULDBLOCK`, returned at once.
    fn try_lock(&self, directory: &File) -> io::Result<()> {
        directory.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => io::Error::from_raw_os_error(libc::EWOULDBLOCK),
            TryLockError::Error(error) => error,
        })
    }

    /// When the final component of `path` is a symlink, `lstat` returns the symlink's metadata.
    fn lstat(&self, path: &Path) -> io::Result<fs::Metadata> {
        fs::symlink_metadata(path)
    }

    /// `exists` follows symlinks and returns `true` only if it can read metadata for the resolved
    /// `path`.
    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    /// `mkdir(path, 0777)`.
    fn mkdir(&self, path: &Path) -> io::Result<()> {
        fs::create_dir(path)
    }

    /// `rmdir(2)`.
    fn rmdir(&self, path: &Path) -> io::Result<()> {
        fs::remove_dir(path)
    }

    /// `file_system` uses `fstatfs(2)` and returns the low 32 bits of `f_type`, the file system
    /// type magic number for `file`.
    fn file_system(&self, file: &File) -> io::Result<u32> {
        let mut found = MaybeUninit::<libc::statfs>::zeroed();
        // SAFETY: `found` is writable for one `statfs`, and the descriptor is open for the borrow
        // of `file`.
        let read = unsafe { libc::fstatfs(file.as_raw_fd(), found.as_mut_ptr()) };
        if read != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the zeroed bytes are a valid `statfs`, which the `fstatfs` that returned 0 has
        // filled.
        let found = unsafe { found.assume_init() };
        Ok(found.f_type as u32)
    }

    /// The bytes of the regular file `name`, opened relative to the open `directory`, at most
    /// `limit` of them, read and synced as [`read_file`](crate::gameday::read_file) reads them with
    /// its sync: synced through [`Files::fsync`], then read again on the same open file past the page
    /// cache through [`Files::read_at`], and returned only when that read holds the same bytes.
    /// `directory` anchors a relative `name` and confines nothing: an absolute `name` ignores it and
    /// `..` reaches its parent, and only the last component opens with `O_NOFOLLOW`, so a caller that
    /// reads a direct child passes one normal component. Within this default, only the sync and the
    /// reads past the cache go through other methods of [`Files`]. Every refusal names `what`.
    ///
    /// # Errors
    ///
    /// Each failure of [`read_file`](crate::gameday::read_file) with its sync: a failed read, sync or
    /// read past the cache worded `<what> cannot be read and synced: <reason>; <remedy>`, and other
    /// bytes read back worded `<what> reads back other bytes after its sync, ...`.
    fn read_synced(
        &self,
        name: &Path,
        directory: &File,
        what: &Text,
        limit: u64,
    ) -> Result<Vec<u8>, ReadError> {
        let sync = |file: &File| self.fsync(file);
        let read_at =
            |file: &File, buffer: &mut [u8], offset: u64| self.read_at(file, buffer, offset);
        let steps = SyncSteps::new(&sync, &read_at);
        read_file_with(name, Some(directory.as_fd()), what, limit, Some(&steps))
    }
}

/// The file steps of the system.
#[derive(Clone, Copy, Debug, Default)]
pub struct Disk;

impl Files for Disk {}

/// `/proc/self/fd/<descriptor>`, which resolves to the file open on that descriptor.
pub(super) fn proc_path(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

pub fn within(directory: &File) -> PathBuf {
    proc_path(directory).join(".")
}

fn linkat(file: &File, directory: &File, name: &OsStr) -> io::Result<()> {
    let source = CString::new(proc_path(file).into_os_string().into_vec())?;
    let name = CString::new(name.as_bytes())?;
    // SAFETY: both paths are NUL-terminated strings that outlive the call, and both descriptors are
    // open for its whole length because `file` and `directory` are borrowed across it.
    let status = unsafe {
        libc::linkat(
            libc::AT_FDCWD,
            source.as_ptr(),
            directory.as_raw_fd(),
            name.as_ptr(),
            libc::AT_SYMLINK_FOLLOW,
        )
    };
    if status != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
