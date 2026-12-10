//! Files of the state directory: published by an exclusive create and a rename, read through one descriptor.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::binding::Files;

pub(crate) const OWNER: &str = "cell-owner";
pub(crate) const OWNER_LIMIT: usize = 1 << 20;
pub(crate) const SCOPE: &str = "cell-owner-scope";
pub(crate) const SCOPE_LIMIT: usize = 4096;
pub(crate) const TEXT_LIMIT: usize = 1 << 20;

pub(crate) fn sync_directory(dir: &Path) -> io::Result<()> {
    Files::sync_directory_of(&dir.join(OWNER))
}

/// `publish` replaces a regular file in full and returns an error if `dir/name` is a directory or a symbolic link.
/// It reports success only where the entry at `dir/name` after the rename has the device and inode of the file
/// it wrote. On a device or inode mismatch, `publish` returns an error and leaves the target entry in place.
/// Callers use `replaced` to distinguish that mismatch from other `publish` errors.
pub(crate) fn publish(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let target = dir.join(name);
    if let Ok(meta) = fs::symlink_metadata(&target)
        && !meta.file_type().is_file()
    {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} is no regular file", target.display()),
        ));
    }
    let written = Files::write_kept(&target, bytes).inspect_err(|_| {
        let mut staged = target.clone().into_os_string();
        staged.push(".tmp");
        let _ = fs::remove_file(staged);
    })?;
    installed(&target, &written)
}

/// `installed` returns `Ok` where the entry at `path` has the device and inode of `written`, and an error of kind
/// `Other` that names `path` on a device or inode mismatch. `installed` propagates metadata lookup errors.
pub(crate) fn installed(path: &Path, written: &fs::File) -> io::Result<()> {
    let (entry, file) = (fs::symlink_metadata(path)?, written.metadata()?);
    if (entry.dev(), entry.ino()) != (file.dev(), file.ino()) {
        return Err(io::Error::other(Replaced(path.to_owned())));
    }
    Ok(())
}

/// `Replaced` is the payload of `installed`'s mismatch error, so `replaced` tells that error from every other
/// error of kind `Other`.
#[derive(Debug)]
struct Replaced(PathBuf);

impl fmt::Display for Replaced {
    fn fmt(&self, text: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = self.0.display();
        write!(text, "{path} is another entry than the file written")
    }
}

impl std::error::Error for Replaced {}

/// `replaced` returns true for the device or inode mismatch reported by `installed`.
pub(crate) fn replaced(error: &io::Error) -> bool {
    (error.get_ref()).is_some_and(|payload| payload.is::<Replaced>())
}

#[cfg(test)]
thread_local! {
    pub(crate) static PLACING: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

/// `lodged` returns `true` where `dir/name` holds the synced file it wrote. An entry that stands at `dir/name` when
/// `lodged` links its file there stays in place, and `lodged` returns `false`.
pub(crate) fn lodged(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<bool> {
    let (target, staged) = (dir.join(name), dir.join(format!("{name}.tmp")));
    let _ = fs::remove_file(&staged);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&staged)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    #[cfg(test)]
    if let Some(between) = PLACING.take() {
        between();
    }
    let linked = written.and_then(|()| fs::hard_link(&staged, &target));
    let unstaged = fs::remove_file(&staged);
    let own = match linked {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => false,
        linked => linked.map(|()| true)?,
    };
    unstaged?;
    sync_directory(dir)?;
    match own {
        true => installed(&target, &file).map(|()| true),
        false => Ok(false),
    }
}

fn holds(
    dir: &Path,
    name: &str,
    limit: usize,
    own: impl FnOnce(&[u8]) -> bool,
) -> io::Result<bool> {
    let path = dir.join(name);
    let unread =
        |error: io::Error| io::Error::new(error.kind(), format!("{}: {error}", path.display()));
    match read_bounded(dir, name, limit).map_err(unread)? {
        None => Ok(false),
        Some(held) if own(&held) => Ok(true),
        Some(_) => Err(io::Error::other(Replaced(path))),
    }
}

/// The read by `holds` and the unlink by `remove` are separate steps, so an entry that replaces `dir/name`
/// between them is unlinked.
pub(crate) fn remove_written(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    match holds(dir, name, bytes.len(), |held| held == bytes)? {
        true => remove(dir, name),
        false => sync_directory(dir),
    }
}

pub(crate) fn read_bounded(dir: &Path, name: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(name))
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let kind = file.metadata()?.file_type();
    if !kind.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{name} is no regular file"),
        ));
    }
    let mut bytes = Vec::new();
    file.take((limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

pub(crate) fn read(dir: &Path, name: &str) -> io::Result<Option<String>> {
    let Some(bytes) = read_bounded(dir, name, TEXT_LIMIT)? else {
        return Ok(None);
    };
    if bytes.len() > TEXT_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{name} is longer than {TEXT_LIMIT} bytes"),
        ));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

pub(crate) fn remove(dir: &Path, name: &str) -> io::Result<()> {
    match Files::discard(&dir.join(name)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => sync_directory(dir),
        done => done,
    }
}

pub(crate) fn retire(dir: &Path, name: &str) -> io::Result<()> {
    match fs::symlink_metadata(dir.join(name)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
        Ok(_) => publish(dir, name, b"")?,
    }
    remove(dir, name)
}
