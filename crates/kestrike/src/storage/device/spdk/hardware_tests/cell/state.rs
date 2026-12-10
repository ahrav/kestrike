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

/// `another` is the error for an entry of another writer that stands at `dir/name`, which `replaced` reads true for.
pub(crate) fn another(dir: &Path, name: &str) -> io::Error {
    io::Error::other(Replaced(dir.join(name)))
}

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
    linked(dir, name, bytes, false)
}

/// `lodged_beside` installs as [`lodged`] does and, where it links its file to `dir/name`, leaves the file's first
/// link at the staging name. [`own`] reads the entry at `dir/name` as this writer's while both names hold that file.
pub(crate) fn lodged_beside(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<bool> {
    linked(dir, name, bytes, true)
}

fn staging(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.tmp"))
}

fn linked(dir: &Path, name: &str, bytes: &[u8], beside: bool) -> io::Result<bool> {
    let (target, staged) = (dir.join(name), staging(dir, name));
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
    let own = matches!(linked, Ok(()));
    let unstaged = match own && beside {
        true => Ok(()),
        false => fs::remove_file(&staged),
    };
    match linked {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
        _ => unstaged?,
    }
    sync_directory(dir)?;
    match own {
        true => installed(&target, &file)
            .map(|()| true)
            .inspect_err(|error| {
                if replaced(error) || error.kind() == io::ErrorKind::NotFound {
                    let _ = fs::remove_file(&staged);
                }
            }),
        false => Ok(false),
    }
}

fn entry(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// `own` returns true where `dir/name` and its staging name hold one regular file, the state [`lodged_beside`]
/// leaves. A writer that puts its own file at `dir/name` gives that name another inode, so `own` reads false.
pub(crate) fn own(dir: &Path, name: &str) -> io::Result<bool> {
    let (named, staged) = (entry(&dir.join(name))?, entry(&staging(dir, name))?);
    Ok(named.zip(staged).is_some_and(|(named, staged)| {
        named.is_file() && (named.dev(), named.ino()) == (staged.dev(), staged.ino())
    }))
}

/// `remove_own` unlinks `dir/name` where [`own`] holds, then the staging name. Where another entry stands at
/// `dir/name` it leaves that entry, removes the staging name and returns the error that [`replaced`] reads true
/// for. The check by `own` and the unlink are separate steps.
pub(crate) fn remove_own(dir: &Path, name: &str) -> io::Result<()> {
    let path = dir.join(name);
    let removed = match own(dir, name)? {
        true => remove(dir, name),
        false if entry(&path)?.is_none() => Ok(()),
        false => Err(another(dir, name)),
    };
    if removed.is_err() && own(dir, name)? {
        return removed;
    }
    match fs::remove_file(staging(dir, name)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => sync_directory(dir)?,
    }
    removed
}

/// `remove_read` opens `dir/name` once. Where `stale` accepts the bytes read through that descriptor, at most
/// `limit` of them, it unlinks the entry while the entry still has that file's device and inode, and returns
/// whether it unlinked. The inode check and the unlink are separate steps.
pub(crate) fn remove_read(
    dir: &Path,
    name: &str,
    limit: usize,
    stale: impl FnOnce(&[u8]) -> bool,
) -> io::Result<bool> {
    let Some((file, bytes)) = opened(dir, name, limit)? else {
        return Ok(false);
    };
    if bytes.len() > limit || !stale(&bytes) {
        return Ok(false);
    }
    match installed(&dir.join(name), &file) {
        Ok(()) => remove(dir, name).map(|()| true),
        Err(error) if replaced(&error) || error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

pub(crate) fn read_bounded(dir: &Path, name: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
    Ok(opened(dir, name, limit)?.map(|(_, bytes)| bytes))
}

/// `opened` returns the regular file at `dir/name` with at most `limit + 1` of its bytes, read through the returned
/// descriptor, or `None` where the name is absent.
fn opened(dir: &Path, name: &str, limit: usize) -> io::Result<Option<(fs::File, Vec<u8>)>> {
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
    (&file)
        .take((limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)?;
    Ok(Some((file, bytes)))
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
