//! A run writes a regular receipt to a partial file beside it, and [`Partial`] renames that file over the
//! receipt once the receipt is complete.
//!
//! - PARTIAL-BESIDE: a run writes its lines to the receipt name plus [`PARTIAL_SUFFIX`] in the held
//!   directory. [`Partial::begin`] creates the partial file exclusively. If the partial name already exists,
//!   the run's first line fails and the existing entry keeps its bytes.
//! - RECEIPT-ACCESS: before its first byte, the partial file takes the [`Access`] of the receipt.
//! - PUBLISH-COMPLETE: [`Partial::publish`] syncs the partial file, renames it over the receipt's name and
//!   syncs the directory. Before renaming, `publish` checks the identities of the directory, partial file,
//!   and receipt. The rename follows the checks as a separate call.

use std::ffi::{CStr, OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::bind::HeldDirectory;

pub(super) const PARTIAL_SUFFIX: &str = ".partial";

const NAME_MAX: usize = 255;

const ACCESS_ACL: &CStr = c"system.posix_acl_access";

/// The kernel limits an extended attribute's value to 64 KiB.
const ACL_BYTES: usize = 64 * 1024;

#[cfg(test)]
thread_local! {
    pub(super) static UNGIVEN: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
}

pub(super) struct Access {
    owner: u32,
    group: u32,
    acl: Option<Vec<u8>>,
    mode: u32,
}

impl Access {
    /// # Errors
    ///
    /// `of` returns `None` for the ACL when `fgetxattr` fails with `ENODATA` or `EOPNOTSUPP`, and propagates
    /// every other error.
    pub(super) fn of(receipt: &File) -> io::Result<Self> {
        let own = receipt.metadata()?;
        let mut acl = vec![0; ACL_BYTES];
        // SAFETY: `acl` is `acl.len()` writable bytes and `ACCESS_ACL` is a NUL-terminated name, and
        // `fgetxattr` writes at most `acl.len()` bytes during the call.
        let read = unsafe {
            libc::fgetxattr(
                receipt.as_raw_fd(),
                ACCESS_ACL.as_ptr(),
                acl.as_mut_ptr().cast(),
                acl.len(),
            )
        };
        let acl = match usize::try_from(read) {
            Ok(0) => None,
            Ok(length) => {
                acl.truncate(length);
                Some(acl)
            }
            Err(_) => {
                let error = io::Error::last_os_error();
                match error.raw_os_error() {
                    Some(libc::ENODATA | libc::EOPNOTSUPP) => None,
                    _ => return Err(error),
                }
            }
        };
        Ok(Self {
            owner: own.uid(),
            group: own.gid(),
            acl,
            mode: own.mode() & 0o777,
        })
    }

    /// The caller creates `file` with mode `0o600`.
    pub(super) fn give(&self, file: &File) -> io::Result<()> {
        #[cfg(test)]
        if let Some(code) = UNGIVEN.take() {
            return Err(io::Error::from_raw_os_error(code));
        }
        let own = file.metadata()?;
        if (own.uid(), own.gid()) != (self.owner, self.group) {
            std::os::unix::fs::fchown(file, Some(self.owner), Some(self.group))?;
        }
        let descriptor = file.as_raw_fd();
        let set = match &self.acl {
            // SAFETY: `acl` is `acl.len()` readable bytes and `ACCESS_ACL` is a NUL-terminated name, and
            // `fsetxattr` reads both during the call.
            Some(acl) => unsafe {
                libc::fsetxattr(
                    descriptor,
                    ACCESS_ACL.as_ptr(),
                    acl.as_ptr().cast(),
                    acl.len(),
                    0,
                )
            },
            // SAFETY: `ACCESS_ACL` is a NUL-terminated name that `fremovexattr` reads during the call.
            None => unsafe { libc::fremovexattr(descriptor, ACCESS_ACL.as_ptr()) },
        };
        if set != 0 {
            let error = io::Error::last_os_error();
            let absent = self.acl.is_none()
                && matches!(error.raw_os_error(), Some(libc::ENODATA | libc::EOPNOTSUPP));
            if !absent {
                return Err(error);
            }
        }
        file.set_permissions(std::fs::Permissions::from_mode(self.mode))
    }
}

pub(super) fn replaceable(owner: u32, user: u32) -> bool {
    user == 0 || owner == user
}

pub(super) struct Partial {
    directory: HeldDirectory,
    parent: PathBuf,
    name: OsString,
    partial: OsString,
    access: Access,
    standing: Option<File>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    Sync,
    Rename,
    Settle,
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
        access: Access,
    ) -> Self {
        let parent = (path.parent())
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        Self {
            directory,
            parent: parent.to_owned(),
            name: name.to_owned(),
            partial,
            access,
            standing: None,
        }
    }

    /// # Errors
    ///
    /// `placed` returns `ESTALE` when the receipt's parent path names another directory than the held one.
    fn placed(&self) -> io::Result<()> {
        let named = std::fs::metadata(&self.parent)?;
        match self.directory.is(&named)? {
            true => Ok(()),
            false => Err(stale()),
        }
    }

    /// `begin` returns the new, locked partial file with the receipt's [`Access`].
    ///
    /// # Errors
    ///
    /// `begin` returns [`Partial::placed`]'s error before it creates an entry, and `EEXIST` when an entry
    /// exists at the partial name. It returns `EBUSY` when another open of the new file holds its lock.
    pub(super) fn begin(&self) -> io::Result<File> {
        self.placed()?;
        let flags =
            libc::O_WRONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CREAT | libc::O_EXCL;
        let file = self.directory.entry(&self.partial, flags, 0o600)?;
        file.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => io::Error::from_raw_os_error(libc::EBUSY),
            std::fs::TryLockError::Error(error) => error,
        })?;
        self.access.give(&file)?;
        Ok(file)
    }

    pub(super) fn hold(&mut self, standing: File) {
        self.standing = Some(standing);
    }

    /// `publish` calls `ahead` before each [`Step`] and takes the step only when `ahead` returns `Ok`.
    ///
    /// # Errors
    ///
    /// `publish` returns `ESTALE` when an identity check fails. An error after the rename leaves the receipt
    /// published.
    pub(super) fn publish(
        &self,
        written: &File,
        mut ahead: impl FnMut(Step) -> io::Result<()>,
    ) -> io::Result<()> {
        let standing = self.standing.as_ref().ok_or_else(stale)?;
        ahead(Step::Sync)?;
        written.sync_all()?;
        let directory = self.directory.readable()?;
        self.placed()?;
        let led = self.directory.links(&self.partial, written)?
            && self.directory.links(&self.name, standing)?;
        if !led {
            return Err(stale());
        }
        ahead(Step::Rename)?;
        self.directory.rename(&self.partial, &self.name)?;
        ahead(Step::Settle)?;
        directory.sync_all()
    }
}

#[cfg(test)]
#[path = "partial_tests.rs"]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod tests;
