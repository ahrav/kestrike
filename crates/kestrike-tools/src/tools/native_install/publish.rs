//! `publish FILE DIRECTORY` writes standard input to a new file in DIRECTORY and renames that
//! file to FILE.
//!
//! The new file inherits FILE's permission and special mode bits. If the metadata lookup returns
//! `NotFound`, the new file uses `0o666 & !umask`.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Read};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use crate::fixtures::close;
use crate::plants::umask;
use crate::temp_dir::{TempDirError, fresh, random_letters};
use crate::tools::json_field::document::Stop;

const NEW_FILE_PREFIX: &[u8] = b".written.";

struct Source<R>(R);

impl<R: Read> Read for Source<R> {
    fn read(&mut self, block: &mut [u8]) -> io::Result<usize> {
        let unread = |error: io::Error| {
            io::Error::new(
                error.kind(),
                format!("reading standard input failed: {error}"),
            )
        };
        self.0.read(block).map_err(unread)
    }
}

fn created(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true).mode(0o600).open(path)
}

fn mode_of(file: &Path, mask: impl FnOnce() -> io::Result<u32>) -> Result<u32, String> {
    match fs::metadata(file) {
        Ok(standing) => Ok(standing.permissions().mode() & 0o7777),
        Err(error) if error.kind() == io::ErrorKind::NotFound => mask()
            .map(|mask| 0o666 & !mask)
            .map_err(|error| format!("the umask cannot be read: {error}")),
        Err(error) => Err(format!(
            "the mode of {} cannot be read: {error}",
            file.display()
        )),
    }
}

fn filled(mut new: File, source: impl Read, mode: u32) -> io::Result<()> {
    let copied = io::copy(&mut Source(source), &mut new)
        .and_then(|_| new.set_permissions(Permissions::from_mode(mode)));
    let closed = close(new);
    copied.and(closed)
}

pub fn replaced(
    source: impl Read,
    file: &Path,
    directory: &Path,
    mask: impl FnOnce() -> io::Result<u32>,
) -> Result<(), String> {
    let made = fresh(NEW_FILE_PREFIX, directory, random_letters, created);
    let (staged, new) = made.map_err(|error| {
        let error = match error {
            TempDirError::Random(error) => error,
            TempDirError::Create(error) => error.into_error(),
            TempDirError::Exhausted => io::Error::other("every name drawn is taken"),
        };
        format!("a file in {} cannot be made: {error}", directory.display())
    })?;
    let shown = file.display();
    let unwritten = |error: io::Error| format!("{shown} cannot be written: {error}");
    let unreplaced = |error: io::Error| format!("{shown} cannot be replaced: {error}");
    let renamed = mode_of(file, mask)
        .and_then(|mode| filled(new, source, mode).map_err(unwritten))
        .and_then(|()| fs::rename(&staged, file).map_err(unreplaced));
    renamed.map_err(|mut reason| {
        if let Err(error) = fs::remove_file(&staged) {
            let kept = format!("; {} is not removed: {error}", staged.display());
            reason.push_str(&kept);
        }
        reason
    })
}

pub fn published(file: &OsStr, directory: &OsStr) -> Result<String, Stop> {
    let source = io::stdin().lock();
    replaced(source, Path::new(file), Path::new(directory), umask).map_err(Stop::refused)?;
    Ok(String::new())
}

#[cfg(test)]
#[path = "publish_tests.rs"]
mod tests;
