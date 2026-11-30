//! Files of the state directory: published by an exclusive create and a rename, read through one descriptor.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub(crate) const OWNER: &str = "cell-owner";

pub(crate) fn sync_directory(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

/// Replaces `dir/name` with `bytes` by an exclusive create beside it, a sync and a rename, then syncs `dir`; an entry of that name that is no regular file is refused.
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
    let ticks = crate::storage::os::clock_ticks(libc::CLOCK_MONOTONIC).unwrap_or(0);
    let staged = dir.join(format!(".{name}.{}.{ticks}.new", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)?;
    let written = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&staged, &target));
    if let Err(error) = written {
        let _ = fs::remove_file(&staged);
        return Err(error);
    }
    sync_directory(dir)
}

pub(crate) fn read(dir: &Path, name: &str) -> io::Result<Option<String>> {
    let mut file = match OpenOptions::new()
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
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    Ok(Some(text))
}

pub(crate) fn remove(dir: &Path, name: &str) -> io::Result<bool> {
    match fs::remove_file(dir.join(name)) {
        Ok(()) => sync_directory(dir).map(|()| true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            sync_directory(dir).map(|()| false)
        }
        Err(error) => Err(error),
    }
}
