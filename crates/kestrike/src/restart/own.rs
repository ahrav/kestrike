//! [`Own`] holds a start's directory open. While it is held, the directory keeps its device and
//! inode numbers, so a directory made at the same path once the first was removed has other
//! numbers.

use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use super::token::{TOKEN, absent};

pub(crate) struct Own(File);

impl Own {
    /// # Panics
    ///
    /// `place` cannot be opened as a directory. `O_DIRECTORY` and `O_NOFOLLOW` make the open fail
    /// at once for a link, a FIFO or a file at `place`.
    pub(crate) fn of(place: &Path) -> Self {
        let opened = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(place);
        Self(opened.unwrap_or_else(|error| panic!("{}: {error}", place.display())))
    }

    /// Returns `true` where `place` names a directory with the device and inode numbers of the
    /// held one. `stands_at` returns `false` for a symbolic link at `place`.
    pub(crate) fn stands_at(&self, place: &Path) -> bool {
        let own = self.0.metadata().expect("an open directory has a status");
        fs::symlink_metadata(place).is_ok_and(|found| {
            found.is_dir() && found.dev() == own.dev() && found.ino() == own.ino()
        })
    }

    /// Returns `true` where the held directory has an entry named [`TOKEN`], read through the
    /// held descriptor with `AT_SYMLINK_NOFOLLOW`, so a link of that name counts as an entry.
    ///
    /// # Panics
    ///
    /// The lookup fails with an error other than one `absent` recognizes.
    pub(crate) fn holds_token(&self) -> bool {
        let name = CString::new(TOKEN).expect("the token's name holds no NUL");
        // SAFETY: all-zero bytes are a valid `stat`, a local that `fstatat` fills; `name` is a
        // NUL-terminated string that outlives the call.
        let found = unsafe {
            let mut status: libc::stat = std::mem::zeroed();
            let directory = self.0.as_raw_fd();
            libc::fstatat(
                directory,
                name.as_ptr(),
                &raw mut status,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if found == 0 {
            return true;
        }
        let error = io::Error::last_os_error();
        assert!(absent(&error), "{TOKEN} in the held directory: {error}");
        false
    }

    /// `taken_at` returns `true` when the held directory lacks its token and still stands at
    /// `place`. `taken_at` checks the held directory for the token first, so a directory that
    /// takes the path between the two lookups reads as no claim.
    pub(crate) fn taken_at(&self, place: &Path) -> bool {
        self.taken_behind(place, &|| {})
    }

    /// `taken_behind` is [`Own::taken_at`] with `between` run between its two lookups.
    pub(crate) fn taken_behind(&self, place: &Path, between: &dyn Fn()) -> bool {
        let held = self.holds_token();
        between();
        !held && self.stands_at(place)
    }
}
