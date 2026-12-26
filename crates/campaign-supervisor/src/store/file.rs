//! Regular files opened for reading, and the identities of filesystem
//! entries. A file opened here is checked to be a regular file before any
//! byte of it is read, and its open never blocks, so a FIFO or device in
//! its place is refused at once. [`Opened`] reads pass through the step
//! seam one `read` at a time.
//!
//! [`Pinned`] shares one opened file's descriptor with the commands it is
//! passed to. A process such a command starts can open or execute the
//! file through [`Pinned::path`], even when the original path names
//! another file.

use std::fs::{File, Metadata};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use super::Unreadable;
use crate::step::{self, Step};
use crate::sys;

/// What tells one version of a filesystem entry from another: its device,
/// inode, size, and modification and status-change times in nanoseconds.
/// A replacement gives the entry another inode, and every write or
/// attribute change sets its status-change time to the filesystem's
/// current timestamp, which no unprivileged call can set back, so
/// restoring an entry's modification time still leaves it another
/// identity. The filesystem timestamp advances in ticks of its clock, so
/// a same-size rewrite within the tick of the previous change, with its
/// modification time restored, keeps the identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Identity {
    /// Whether `self` and `read` agree in device, inode, size and
    /// modification time. Adding or removing a hard link updates the
    /// status-change time.
    pub(crate) fn relinked(&self, read: &Self) -> bool {
        let file = |identity: &Self| {
            let Self {
                device,
                inode,
                size,
                modified,
                changed: _,
            } = *identity;
            (device, inode, size, modified)
        };
        file(self) == file(read)
    }
}

impl From<&Metadata> for Identity {
    fn from(status: &Metadata) -> Self {
        Self {
            device: status.dev(),
            inode: status.ino(),
            size: status.size(),
            modified: (status.mtime(), status.mtime_nsec()),
            changed: step::changed((status.ctime(), status.ctime_nsec())),
        }
    }
}

/// A regular file opened for reading, with the identity it had when it
/// was opened. It reads as a stream from its start and at any offset.
#[derive(Debug)]
pub struct Opened {
    pub(super) file: File,
    identity: Identity,
}

impl Opened {
    /// `file` as an opened regular file.
    ///
    /// # Errors
    ///
    /// [`Unreadable::NotRegular`] for another kind of file;
    /// [`Unreadable::Io`] for a failed status query.
    pub(super) fn new(file: File) -> Result<Self, Unreadable> {
        let status = step::call(Step::Stat, || file.metadata())?;
        if !status.is_file() {
            return Err(Unreadable::NotRegular);
        }
        let identity = Identity::from(&status);
        Ok(Self { file, identity })
    }

    /// The identity the file had when it was opened.
    pub fn identity(&self) -> Identity {
        self.identity
    }

    pub(crate) fn len(&self) -> u64 {
        self.identity.size
    }

    pub(crate) fn sync(&self) -> io::Result<()> {
        step::call(Step::Sync, || self.file.sync_all())
    }

    /// Fills `buffer` with the file's bytes from `offset`.
    ///
    /// # Errors
    ///
    /// `UnexpectedEof` when the file ends first; any failed read.
    pub fn read_exact_at(&self, buffer: &mut [u8], offset: u64) -> io::Result<()> {
        step::call(Step::Read, || self.file.read_exact_at(buffer, offset))
    }

    pub(crate) fn unwritten(&self) -> io::Result<bool> {
        let status = step::call(Step::Stat, || self.file.metadata())?;
        let modified = (status.mtime(), status.mtime_nsec());
        Ok(status.size() == self.identity.size && modified == self.identity.modified)
    }

    pub(crate) fn current(&self) -> io::Result<Identity> {
        let status = step::call(Step::Stat, || self.file.metadata())?;
        Ok(Identity::from(&status))
    }

    /// `shared` takes the file's shared `flock`, which the handle keeps
    /// until it drops.
    ///
    /// # Errors
    ///
    /// `ResourceBusy` when another open still holds the file's exclusive
    /// `flock` after `wait` has elapsed. `shared` propagates other lock
    /// errors.
    /// `shared` fails if `path` resolves to a different file than the one
    /// opened.
    pub(crate) fn shared(&self, wait: std::time::Duration, path: &Path) -> io::Result<()> {
        if !super::host::locked(wait, || self.file.try_lock_shared())? {
            let reason = "another open holds the file's exclusive lock";
            return Err(io::Error::new(io::ErrorKind::ResourceBusy, reason));
        }
        match super::host::gives(path, &self.file)? {
            true => Ok(()),
            false => Err(super::host::renamed(path)),
        }
    }

    pub(crate) fn settled(
        &self,
        dir: &super::HeldDir,
        wait: std::time::Duration,
        path: &Path,
        bound: u64,
    ) -> io::Result<u64> {
        self.shared(wait, path)?;
        let measured = step::call(Step::Stat, || self.file.metadata()).and_then(|status| {
            let length = status.len();
            let newline = super::host::last_newline(&self.file, length, bound)?;
            match newline {
                Some(at) => Ok(at.saturating_add(1)),
                None if length <= bound => Ok(0),
                None => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the list ends in a record past the line bound with no newline",
                )),
            }
        });
        let synced = measured.and_then(|end| {
            step::call(Step::Sync, || self.file.sync_all())?;
            dir.sync()?;
            Ok(end)
        });
        let released = self.file.unlock();
        synced.and_then(|end| released.map(|()| end))
    }

    /// The file's permission bits now, read from its descriptor.
    ///
    /// # Errors
    ///
    /// Returns the OS error if the status query fails.
    pub fn current_mode(&self) -> io::Result<u32> {
        mode_of(&self.file)
    }

    /// Pins the file for starts, with its descriptor numbered above
    /// standard error.
    ///
    /// # Errors
    ///
    /// Returns the OS error if a descriptor at or below standard error
    /// cannot be duplicated above it.
    pub(crate) fn pinned(self) -> io::Result<Pinned> {
        let file = sys::above_stdio(self.file)?;
        let path = PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
        Ok(Pinned {
            file: Arc::new(file),
            path,
        })
    }
}

impl io::Read for Opened {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        step::call(Step::Read, || self.file.read(buffer))
    }
}

/// An opened regular file that processes start or open by its descriptor.
/// The descriptor is read-only and close-on-exec in this process, and its
/// number is above standard error. [`Pinned::pass`] hands it to the process
/// one command starts, which then reaches the file at [`Pinned::path`],
/// even when the path the file was opened at names another file. The
/// descriptor closes in this process when the last clone and the last
/// command it was passed to drop.
#[derive(Debug, Clone)]
pub(crate) struct Pinned {
    file: Arc<File>,
    path: PathBuf,
}

impl Pinned {
    /// `/proc/self/fd/<number>`, the descriptor's name in this process and
    /// in a process it was passed to.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Sets up `command` so the process it starts inherits the descriptor
    /// at its number and passes it on across its own `exec`.
    pub(crate) fn pass(&self, command: &mut Command) {
        sys::pass(command, Arc::clone(&self.file));
    }

    /// Adds the file to those `command` carries: an armed spawn form keeps
    /// it open across the child's `exec`, as [`Pinned::pass`] does for a
    /// start outside those forms.
    pub(crate) fn carry(&self, command: &mut sys::Passed) {
        command.carry(Arc::clone(&self.file));
    }

    /// `current_mode` reports the pinned file's permission bits even after
    /// another file replaces it at its original path.
    pub(crate) fn current_mode(&self) -> io::Result<u32> {
        mode_of(&self.file)
    }
}

fn mode_of(file: &File) -> io::Result<u32> {
    let status = step::call(Step::Stat, || file.metadata())?;
    Ok(status.mode() & 0o7777)
}
