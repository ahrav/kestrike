//! [`Steps`], the file steps of the system with a failure a case chooses at the file's sync, at a
//! directory's open, at a directory's sync, at a `mkdir`, at a path's `lstat` or at a write, a log of
//! each step in order, and whether a path stood when the file's sync failed. A directory's sync is
//! logged with the path its descriptor names.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

use kestrike_tools::host_stop::{Files, Links};

/// What one call of [`Files::write`] does: pass at most this many bytes to the system, return a
/// count of zero, or fail with this error number.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Write1 {
    Cap(usize),
    Zero,
    Fail(i32),
}

/// The system's file steps, but for the failures a case sets.
#[derive(Default)]
pub(crate) struct Steps {
    /// The file's sync fails with `EIO`.
    pub(crate) file_sync: bool,
    /// The open of this directory fails with `EACCES`.
    pub(crate) open: Option<PathBuf>,
    /// The sync of this directory, once opened, fails with `EIO`.
    pub(crate) directory_sync: Option<PathBuf>,
    /// The `mkdir` of this path fails with `EEXIST`, having made the directory first where the flag
    /// is set, as another maker's `mkdir` between the check and this one does.
    pub(crate) mkdir: Option<(PathBuf, bool)>,
    /// The `lstat` of this path fails with `EACCES`.
    pub(crate) lstat: Option<PathBuf>,
    /// What each write does, in order; a write past the list passes every byte.
    pub(crate) writes: RefCell<VecDeque<Write1>>,
    /// The path whose entry the failing file sync looks for.
    pub(crate) probe: Option<PathBuf>,
    /// Whether an entry stood at [`Steps::probe`] when the file's sync failed.
    pub(crate) probed: RefCell<Option<bool>>,
    /// Each directory opened, in order.
    pub(crate) opened: RefCell<Vec<PathBuf>>,
    /// Each step, in order: `mkdir <path>`, `write <count>`, `fsync`, `open <path>` and
    /// `sync <path>`.
    pub(crate) log: RefCell<Vec<String>>,
}

impl Steps {
    fn note(&self, step: String) {
        self.log.borrow_mut().push(step);
    }

    /// The steps logged, each path shown with `<d>` in place of `scratch`.
    pub(crate) fn steps(&self, scratch: &Path) -> Vec<String> {
        let shown = scratch.display().to_string();
        self.log
            .borrow()
            .iter()
            .map(|step| step.replace(&shown, "<d>"))
            .collect()
    }
}

impl Files for Steps {
    fn open_directory(&self, path: &Path, links: Links) -> io::Result<File> {
        self.opened.borrow_mut().push(path.to_path_buf());
        self.note(format!("open {}", path.display()));
        if self.open.as_deref() == Some(path) {
            return Err(io::Error::from_raw_os_error(libc::EACCES));
        }
        kestrike_tools::host_stop::Disk.open_directory(path, links)
    }

    fn write(&self, file: &File, bytes: &[u8]) -> io::Result<usize> {
        let step = self.writes.borrow_mut().pop_front();
        let mut file = file;
        let written = match step {
            Some(Write1::Zero) => Ok(0),
            Some(Write1::Fail(errno)) => Err(io::Error::from_raw_os_error(errno)),
            Some(Write1::Cap(cap)) => file.write(&bytes[..bytes.len().min(cap)]),
            None => file.write(bytes),
        };
        match &written {
            Ok(count) => self.note(format!("write {count}")),
            Err(error) => self.note(format!("write {error}")),
        }
        written
    }

    fn fsync(&self, file: &File) -> io::Result<()> {
        self.note("fsync".to_owned());
        if self.file_sync {
            if let Some(probe) = &self.probe {
                *self.probed.borrow_mut() = Some(fs::symlink_metadata(probe).is_ok());
            }
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        file.sync_all()
    }

    fn mkdir(&self, path: &Path) -> io::Result<()> {
        self.note(format!("mkdir {}", path.display()));
        match &self.mkdir {
            Some((raced, made)) if raced == path => {
                if *made {
                    fs::create_dir(path)?;
                }
                Err(io::Error::from_raw_os_error(libc::EEXIST))
            }
            _ => fs::create_dir(path),
        }
    }

    fn lstat(&self, path: &Path) -> io::Result<fs::Metadata> {
        if self.lstat.as_deref() == Some(path) {
            return Err(io::Error::from_raw_os_error(libc::EACCES));
        }
        fs::symlink_metadata(path)
    }

    fn fsync_directory(&self, directory: &File) -> io::Result<()> {
        let named = fs::read_link(format!("/proc/self/fd/{}", directory.as_raw_fd()))?;
        self.note(format!("sync {}", named.display()));
        if self.directory_sync.as_deref() == Some(named.as_path()) {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        directory.sync_all()
    }
}
