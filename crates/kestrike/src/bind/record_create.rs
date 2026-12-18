//! The record writer's create-only form: a record write that takes its record's name only where the name
//! links nothing and replaces no entry, for a caller that writes a record only when it is absent. It takes
//! every step of the replacing write ([`Mappings::write_kept`], [`Mappings::write_bytes_in`]) through the
//! writer's shared body ([`Mappings::published_in`]) and differs in the rename alone, which is
//! [`HeldDirectory::rename_noreplace`]. The staging file's mode is the writer's.
//!
//! The module compiles where the form has a caller, which its declaration in the parent module states.

use std::ffi::OsStr;
use std::io;
use std::path::Path;

use super::held_directory::HeldDirectory;
use super::mappings::{Mappings, Unsynced, check_record_name};
use super::record_step::{RecordStep, step};

/// The cause a create-only record write ([`Mappings::create_bytes`], [`Mappings::create_bytes_in`]) carries
/// where its publication found the record's name taken. The entry under the name stands as it stood, of
/// whatever kind it is, and the write unlinked its own staging file. The error's kind is `AlreadyExists`,
/// which the exclusive creation of a staging file returns as well, so a caller tells this refusal by the
/// payload and not by the kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Taken;

impl Taken {
    /// Whether a create-only record write built `error` for a record's name that was taken.
    pub(crate) fn of(error: &io::Error) -> bool {
        (error.get_ref()).is_some_and(|cause| cause.is::<Self>())
    }

    fn error() -> io::Error {
        io::Error::new(io::ErrorKind::AlreadyExists, Self)
    }
}

impl std::fmt::Display for Taken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the record's name is taken, and the entry under it stands as it stood")
    }
}

impl std::error::Error for Taken {}

impl Mappings {
    /// Writes `bytes` at `path` only where its name links nothing: the staging file, the write, the file
    /// sync and the match of [`write_kept`](Self::write_kept), published by a rename that leaves a standing
    /// entry ([`HeldDirectory::rename_noreplace`]), with the look at the record's name and the directory sync
    /// behind it. It replaces no entry and has no replacing fallback.
    ///
    /// # Errors
    ///
    /// The errors of [`write_kept`](Self::write_kept). Where the record's name links an entry at the
    /// publication, a file, a link or a directory, whether it stood before the call or took the name during
    /// it, the write refuses with an error that carries [`Taken`]: that entry stands as it stood and the
    /// staging file is unlinked. Where the directory's file system refuses the rename's flag (`EINVAL` on one
    /// without `RENAME_NOREPLACE`), the write ends with that error, the name linking nothing and the staging
    /// file unlinked.
    pub(crate) fn create_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
        let (parent, name) = HeldDirectory::split(path)?;
        check_record_name(name)?;
        let directory = HeldDirectory::open(parent)?;
        let file = Self::published_in(&directory, name, bytes, left_standing)?;
        let installed = directory.links(name, &file);
        let synced = Self::synced(step(RecordStep::DirectoryOpen, move || {
            directory.readable()
        }));
        Self::confirmed(installed, synced.map_err(Unsynced::error))
    }

    /// Writes the entry `name` of `directory` with `bytes` only where the name links nothing, as
    /// [`create_bytes`](Self::create_bytes) does and with its refusals: every step acts in the held directory,
    /// whatever directory its path names by then.
    pub(crate) fn create_bytes_in(
        directory: &HeldDirectory,
        name: &OsStr,
        bytes: &[u8],
    ) -> io::Result<()> {
        let file = Self::published_in(directory, name, bytes, left_standing)?;
        let installed = directory.links(name, &file);
        Self::confirmed(installed, Self::sync_in(directory))
    }
}

/// The create-only publication: [`HeldDirectory::rename_noreplace`], whose refusal of a name that links an
/// entry is reported as [`Taken`]. Every other error is the rename's own, the `EINVAL` of a file system
/// without the flag among them, and no replacing rename follows one.
fn left_standing(directory: &HeldDirectory, from: &OsStr, to: &OsStr) -> io::Result<()> {
    let renamed = directory.rename_noreplace(from, to);
    renamed.map_err(|error| match error.kind() {
        io::ErrorKind::AlreadyExists => Taken::error(),
        _ => error,
    })
}
