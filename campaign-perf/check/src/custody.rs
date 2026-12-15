//! Directory trust checks and exclusive file locks. [`Lock::take`] checks that the path names the
//! opened regular file before and after the wait.

use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Linux's `O_NONBLOCK` on x86_64 and aarch64: an open of a FIFO for writing returns at once.
const NONBLOCK: i32 = 0o4000;

pub(crate) fn plain(path: &str) -> bool {
    path.starts_with('/')
        && path
            .split('/')
            .skip(1)
            .all(|part| !matches!(part, "" | "." | ".."))
}

/// `trusted` requires every path component to be a directory owned by root or the process UID,
/// writable by group or others only on an ancestor with the sticky bit.
pub(crate) fn trusted(directory: &Path) -> Result<(), String> {
    let user = fs::metadata("/proc/self")
        .map_err(|error| format!("this process's user cannot be read: {error}"))?
        .uid();
    let parts: Vec<_> = directory.components().collect();
    let mut at = PathBuf::new();
    for (index, part) in parts.iter().enumerate() {
        at.push(part);
        let found = fs::symlink_metadata(&at)
            .map_err(|error| format!("{} cannot be read: {error}", at.display()))?;
        let mode = found.mode();
        let last = index + 1 == parts.len();
        let shared = mode & 0o022 != 0 && (last || mode & 0o1000 == 0);
        if !found.is_dir() || ![0, user].contains(&found.uid()) || shared {
            return Err(format!(
                "{} is no directory that root or this user alone may change",
                at.display()
            ));
        }
    }
    Ok(())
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
        let deadline = Instant::now() + limit;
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
