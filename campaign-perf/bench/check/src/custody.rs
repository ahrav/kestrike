//! Directory trust checks and exclusive file locks. [`Lock::take`] checks that the path names the
//! opened regular file before and after the wait.

use std::fs;
use std::io::{self, Read as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Linux's `O_NONBLOCK` on x86_64 and aarch64: an open of a FIFO returns at once.
pub(crate) const NONBLOCK: i32 = 0o4000;

/// Linux's `O_DIRECTORY`: an open of anything but a directory is refused.
#[cfg(target_arch = "aarch64")]
pub(crate) const DIRECTORY: i32 = 0o40000;
#[cfg(target_arch = "x86_64")]
pub(crate) const DIRECTORY: i32 = 0o200000;

pub(crate) fn plain(path: &str) -> bool {
    path.starts_with('/')
        && path
            .split('/')
            .skip(1)
            .all(|part| !matches!(part, "" | "." | ".."))
}

pub(crate) fn user() -> Result<u32, String> {
    fs::metadata("/proc/self")
        .map(|found| found.uid())
        .map_err(|error| format!("this process's user cannot be read: {error}"))
}

/// `trusted` requires every path component to be a directory owned by root or the process UID,
/// writable by group or others only on an ancestor with the sticky bit.
pub(crate) fn trusted(directory: &Path) -> Result<(), String> {
    owned(directory, true, user()?)
}

/// `private` requires every path component to be a directory owned by root or the process UID, with
/// its group and other write bits clear.
pub(crate) fn private(directory: &Path) -> Result<(), String> {
    owned(directory, false, user()?)
}

pub(crate) fn owned(directory: &Path, sticky: bool, user: u32) -> Result<(), String> {
    let parts: Vec<_> = directory.components().collect();
    let mut at = PathBuf::new();
    for (index, part) in parts.iter().enumerate() {
        at.push(part);
        let found = fs::symlink_metadata(&at)
            .map_err(|error| format!("{} cannot be read: {error}", at.display()))?;
        let mode = found.mode();
        let last = index + 1 == parts.len();
        let shared = mode & 0o022 != 0 && (last || !sticky || mode & 0o1000 == 0);
        if !found.is_dir() || ![0, user].contains(&found.uid()) || shared {
            return Err(format!(
                "{} is no directory that root or this user alone may change",
                at.display()
            ));
        }
    }
    Ok(())
}

/// `regular` opens `path` without blocking and checks the type of the opened file.
pub(crate) fn regular(path: &Path) -> Result<fs::File, String> {
    let mut options = fs::OpenOptions::new();
    let file = options.read(true).custom_flags(NONBLOCK).open(path);
    let file = file.map_err(|error| format!("it cannot be read: {error}"))?;
    match file.metadata() {
        Ok(found) if found.is_file() => Ok(file),
        Ok(_) => Err("it is no regular file".to_owned()),
        Err(error) => Err(format!("it cannot be read: {error}")),
    }
}

pub(crate) fn remove_entry(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => Err(format!("{} is a directory", path.display())),
        Ok(_) => fs::remove_file(path)
            .map_err(|error| format!("{} cannot be removed: {error}", path.display())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("{} cannot be read: {error}", path.display())),
    }
}

/// `read_held` reads at most `limit` bytes of the regular file `found` describes, through one
/// descriptor opened without blocking whose device and inode equal those of `found`.
pub(crate) fn read_held(path: &Path, found: &fs::Metadata, limit: u64) -> Result<Vec<u8>, String> {
    let failed = |error: io::Error| format!("{} cannot be read: {error}", path.display());
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(NONBLOCK)
        .open(path)
        .map_err(failed)?;
    let opened = file.metadata().map_err(failed)?;
    if !found.is_file()
        || !opened.is_file()
        || (opened.dev(), opened.ino()) != (found.dev(), found.ino())
    {
        return Err(format!("{} changed while it was read", path.display()));
    }
    let mut held = Vec::new();
    file.take(limit).read_to_end(&mut held).map_err(failed)?;
    Ok(held)
}

/// `Lock` retains the locked descriptor and the path used to check its identity.
pub(crate) struct Lock {
    pub(crate) path: PathBuf,
    file: fs::File,
}

impl Lock {
    pub(crate) fn take(path: &Path, limit: Duration) -> Result<Self, String> {
        let file =
            open(path).map_err(|error| format!("{} cannot be opened: {error}", path.display()))?;
        let lock = Self {
            path: path.to_owned(),
            file,
        };
        lock.named()?;
        let deadline = Instant::now().checked_add(limit).ok_or_else(|| {
            format!(
                "{}: a wait of {} seconds passes the clock's range",
                path.display(),
                limit.as_secs()
            )
        })?;
        loop {
            match lock.file.try_lock() {
                Ok(()) => break,
                Err(fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(200));
                }
                Err(fs::TryLockError::WouldBlock) => {
                    return Err(format!(
                        "another holder held {} for {} seconds",
                        path.display(),
                        limit.as_secs()
                    ));
                }
                Err(fs::TryLockError::Error(error)) => {
                    return Err(format!("{} cannot be locked: {error}", path.display()));
                }
            }
        }
        lock.named()?;
        Ok(lock)
    }

    pub(crate) fn named(&self) -> Result<(), String> {
        let shown = self.path.display();
        let opened = self
            .file
            .metadata()
            .map_err(|error| format!("{shown} cannot be read: {error}"))?;
        let same = fs::symlink_metadata(&self.path).is_ok_and(|now| {
            now.is_file() && (now.dev(), now.ino()) == (opened.dev(), opened.ino())
        });
        if same {
            Ok(())
        } else {
            Err(format!(
                "{shown} is no regular file, or names another file than the locked one"
            ))
        }
    }

    pub(crate) fn descriptor(&self) -> io::Result<fs::File> {
        self.file.try_clone()
    }
}

fn open(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).mode(0o600).custom_flags(NONBLOCK);
    match options.clone().create_new(true).open(path) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let file = options.open(path)?;
            if file.metadata()?.is_file() {
                Ok(file)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the entry is no regular file",
                ))
            }
        }
        opened => opened,
    }
}
