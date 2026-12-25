//! A run writes a regular receipt to a partial file beside it, and [`Partial`] renames that file over the
//! receipt once the receipt is complete.
//!
//! - PARTIAL-BESIDE: a run writes its lines to the receipt name plus [`PARTIAL_SUFFIX`] in the held
//!   directory. [`Partial::begin`] locks the partial file after creating the entry exclusively or taking
//!   over an existing regular file with a link count of one.
//! - PUBLISH-COMPLETE: [`Partial::publish`] syncs the partial file, renames it over the receipt's name and
//!   syncs the directory. Before renaming, `publish` checks the identities of the directory, partial file,
//!   and receipt.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::bind::HeldDirectory;

pub(super) const PARTIAL_SUFFIX: &str = ".partial";

const NAME_MAX: usize = 255;

pub(super) struct Partial {
    directory: HeldDirectory,
    parent: PathBuf,
    name: OsString,
    partial: OsString,
    mode: u32,
    standing: Option<File>,
}

/// # Errors
///
/// `partial_name` returns the length of the appended name when it exceeds [`NAME_MAX`] bytes.
pub(super) fn partial_name(name: &OsStr) -> Result<OsString, usize> {
    let mut bytes = name.as_bytes().to_vec();
    bytes.extend_from_slice(PARTIAL_SUFFIX.as_bytes());
    match bytes.len() > NAME_MAX {
        true => Err(bytes.len()),
        false => Ok(OsString::from_vec(bytes)),
    }
}

fn stale() -> io::Error {
    io::Error::from_raw_os_error(libc::ESTALE)
}

impl Partial {
    pub(super) fn new(
        directory: HeldDirectory,
        path: &Path,
        name: &OsStr,
        partial: OsString,
        mode: u32,
    ) -> Self {
        let parent = (path.parent())
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        Self {
            directory,
            parent: parent.to_owned(),
            name: name.to_owned(),
            partial,
            mode: mode & 0o777,
            standing: None,
        }
    }

    /// `begin` returns the empty, locked partial file with the receipt's `0o777` permission bits.
    ///
    /// # Errors
    ///
    /// `begin` returns `EEXIST` if it opens the existing entry and finds a nonregular file or a link count
    /// other than one. It returns `EBUSY` when another open of the file holds its lock.
    pub(super) fn begin(&self) -> io::Result<File> {
        let flags = libc::O_WRONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW;
        let made =
            (self.directory).entry(&self.partial, flags | libc::O_CREAT | libc::O_EXCL, 0o600);
        let file = match made {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let left = self.directory.entry(&self.partial, flags, 0)?;
                let own = left.metadata()?;
                if !own.is_file() || own.nlink() != 1 {
                    return Err(error);
                }
                left
            }
            made => made?,
        };
        file.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => io::Error::from_raw_os_error(libc::EBUSY),
            std::fs::TryLockError::Error(error) => error,
        })?;
        file.set_permissions(std::fs::Permissions::from_mode(self.mode))?;
        file.set_len(0)?;
        Ok(file)
    }

    pub(super) fn hold(&mut self, standing: File) {
        self.standing = Some(standing);
    }

    /// # Errors
    ///
    /// `publish` returns `ESTALE` when an identity check fails. An error after the rename leaves the receipt
    /// published.
    pub(super) fn publish(&self, written: &File) -> io::Result<()> {
        let standing = self.standing.as_ref().ok_or_else(stale)?;
        written.sync_all()?;
        let named = std::fs::metadata(&self.parent)?;
        let led = self.directory.is(&named)?
            && self.directory.links(&self.partial, written)?
            && self.directory.links(&self.name, standing)?;
        if !led {
            return Err(stale());
        }
        self.directory.rename(&self.partial, &self.name)?;
        self.directory.readable()?.sync_all()
    }
}

#[cfg(test)]
#[path = "partial_tests.rs"]
mod tests;
