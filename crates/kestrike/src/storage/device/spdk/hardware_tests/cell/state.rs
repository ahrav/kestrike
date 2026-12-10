//! Files of the state directory: published by an exclusive create and a rename, read through one descriptor.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::binding::Files;
use crate::bind::Unconfirmed;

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
/// it wrote. On a device or inode mismatch, seen by the writer behind its rename or by `publish` behind the
/// writer's return, `publish` returns an error and leaves the target entry in place. Callers use `replaced` to
/// distinguish that mismatch from other `publish` errors.
///
/// A failed write leaves no staging file of this call. Where the writer refuses because the staging name links
/// another file than the one it wrote, that file stays; `foreign_staging` names this refusal.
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
    let written = match Files::write_kept(&target, bytes) {
        Ok(written) => written,
        Err(error) => {
            return Err(match Unconfirmed::of(&error) {
                Some(Unconfirmed::Installed) => io::Error::other(Replaced(target)),
                Some(Unconfirmed::Staging) => error,
                None => {
                    let mut staged = target.clone().into_os_string();
                    staged.push(".tmp");
                    let _ = fs::remove_file(staged);
                    error
                }
            });
        }
    };
    installed(&target, &written)
}

/// `foreign_staging` returns true for the refusal of a publish whose staging name linked another file than the
/// one it wrote. That file stands at the staging name, and a further publish under the same name would begin by
/// unlinking it.
pub(crate) fn foreign_staging(error: &io::Error) -> bool {
    Unconfirmed::of(error) == Some(Unconfirmed::Staging)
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
