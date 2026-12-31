//! The record writer's create-only form: a record write that takes its record's name only where the name
//! links nothing and replaces no entry, for a caller that writes a record only when it is absent. It takes
//! every step of the replacing write ([`Mappings::write_kept`], [`Mappings::write_bytes_in`]) through the
//! writer's shared body ([`Mappings::published_in`]) and differs in its publication alone: ahead of the
//! rename it holds the staging file to the mode a record's reader asks, and the rename is
//! [`HeldDirectory::rename_noreplace`].
//!
//! - PUBLISHED-PRIVATE: a file this form publishes has mode 0600 when its name first links it. The shared
//!   body asks that mode at the staging file's creation, and the creation gives what the process's mask
//!   and the directory's default access rules leave of it. So the publication opens the staging entry with
//!   no link followed, sets a regular file there to 0600 through that descriptor and reads the mode back,
//!   and renames only behind a mode that reads 0600; where it cannot, the write ends with that error ahead
//!   of the rename, and nothing is published. Its open and its rename each take whatever entry the staging
//!   name links by then. The form checks no directory: it rests on its caller's premise that, from the
//!   caller's check of the directory to the end of the write, only the directory's user or root can write
//!   an entry of it, each of whom can replace the record itself. Where one of them puts another entry
//!   under the staging name behind the shared body's match, the rename can publish that entry, at whatever
//!   mode it has where it took the name behind the read-back, and the writer does not undo the rename.
//!   Where the look behind the rename finds another file under the record's name, the write returns
//!   `Unconfirmed::Installed`; the form promises nothing of what the name links once the write has
//!   returned, and what a reader of the record then accepts is that reader's own rule.
//! - STAGED-PRIVATE: the staging file has mode 0600 before its first byte and before any name links it.
//!   The shared body sets the mode through the descriptor that created the unnamed file and reads it back.
//!   If the write stops after linking, the staging file retains mode 0600 so its owner can open it for
//!   the sweep's proof.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};

use super::held_directory::HeldDirectory;
use super::mappings::{Mappings, Private};
use super::record_step::RecordStep;

/// The cause a create-only record write ([`Mappings::create_bytes_in`]) carries
/// where its publication found the record's name taken. The entry under the name stands as it stood, of
/// whatever kind it is. The write unlinks its own staging file where a look finds the staging name still
/// linking that file; a look or an unlink that fails leaves the staging file, and the refusal is `Taken`
/// all the same. The error's kind is `AlreadyExists`,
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
    /// The path form of [`create_bytes_in`](Self::create_bytes_in), which the cases alone hold: it writes
    /// `bytes` at `path` in the directory that the path's parent names at the call, with that function's
    /// refusals, and ahead of the directory's open it refuses a name reserved for a staging or a displaced
    /// entry. No other build compiles it: a caller of the product holds its directory and creates through it.
    #[cfg(test)]
    pub(crate) fn create_bytes(path: &std::path::Path, bytes: &[u8]) -> io::Result<()> {
        let (parent, name) = HeldDirectory::split(path)?;
        super::mappings::check_record_name(name)?;
        Self::create_bytes_in(HeldDirectory::open(parent)?, name, bytes)
    }

    /// Writes the entry `name` of `directory` with `bytes` only where the name links nothing: the staging
    /// file, the write, the file sync and the match of [`write_kept`](Self::write_kept), published with mode
    /// 0600 (PUBLISHED-PRIVATE) by a rename that leaves a standing entry
    /// ([`HeldDirectory::rename_noreplace`]), with the look at the record's name and the directory sync behind
    /// it. It replaces no entry and has no replacing fallback. Every step acts in the held directory,
    /// whatever directory its path names by then.
    ///
    /// # Errors
    ///
    /// The errors of [`write_kept`](Self::write_kept), and ahead of the rename those of the staging file's
    /// change of mode ([`closed`]), with no rename made. Where the record's name links an entry at the
    /// publication, a file, a link or a directory, whether it stood before the call or took the name during
    /// it, the write refuses with an error that carries [`Taken`]: that entry stands as it stood, and the
    /// staging file is unlinked where the staging name still links it, by the shared body's cleanup, which
    /// leaves it where its look or its unlink fails. Where the directory's file system refuses the rename's flag (`EINVAL` on one
    /// without `RENAME_NOREPLACE`), the write ends with that error, the name linking nothing and the staging
    /// file unlinked by the same cleanup.
    ///
    /// Before writing, `create_bytes_in` propagates errors from setting or reading the staging file's mode.
    /// It returns `PermissionDenied` if the mode differs from 0600.
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "the lab provisioning calls it, and that module compiles in tests and in a lab build"
        )
    )]
    pub(crate) fn create_bytes_in(
        directory: impl std::borrow::Borrow<HeldDirectory>,
        name: &OsStr,
        bytes: &[u8],
    ) -> io::Result<()> {
        let held = directory.borrow();
        let reached = &mut RecordStep::Create;
        let file = Self::published_in(
            held,
            name,
            bytes,
            Private::Mode,
            None,
            left_standing,
            reached,
        )?;
        let installed = held.links(name, &file);
        Self::settled(directory, installed)
    }

    /// The create-only write for a caller that keeps the written file: the steps of
    /// [`create_bytes_in`](Self::create_bytes_in) with the rename of `unreplaced`, and the file returned.
    /// With `owner`, the look that reads the staging file's mode back holds its owner to that user as well
    /// ([`Private::Owner`]), ahead of the first byte.
    pub(crate) fn create_kept_in(
        directory: &HeldDirectory,
        name: &OsStr,
        bytes: &[u8],
        owner: Option<u32>,
    ) -> Result<File, (io::Error, Option<File>)> {
        let reached = &mut RecordStep::Create;
        let private = Private::held_to(owner);
        let published =
            Self::published_in(directory, name, bytes, private, None, unreplaced, reached);
        let file = published.map_err(|error| (error, None))?;
        match Self::settled(directory, directory.links(name, &file)) {
            Ok(()) => Ok(file),
            Err(error) => Err((error, Some(file))),
        }
    }
}

/// The create-only publication: the staging file `from` is held to mode 0600 ([`closed`], PUBLISHED-PRIVATE)
/// and then renamed by [`HeldDirectory::rename_noreplace`], whose refusal of a name that links an
/// entry is reported as [`Taken`]. Every other error is the mode's or the rename's own, the `EINVAL` of a
/// file system without the flag among them, and no replacing rename follows one.
fn left_standing(directory: &HeldDirectory, from: &OsStr, to: &OsStr) -> io::Result<()> {
    closed(directory, from)?;
    unreplaced(directory, from, to)
}

fn unreplaced(directory: &HeldDirectory, from: &OsStr, to: &OsStr) -> io::Result<()> {
    let renamed = directory.rename_noreplace(from, to);
    renamed.map_err(|error| match error.kind() {
        io::ErrorKind::AlreadyExists => Taken::error(),
        _ => error,
    })
}

/// The mode a record's reader asks of the file: its owner's read and write, and no other bit.
const PRIVATE: u32 = 0o600;

/// PUBLISHED-PRIVATE: sets the staging file `staging` of `directory` to [`PRIVATE`] through a descriptor of
/// it and reads the mode back. The descriptor is opened by the staging name with no link followed, for
/// reading and, where the mode the creation left withholds that from its owner, for writing: a change of
/// mode needs a descriptor that names an open file, and the shared body keeps the one it created the file
/// through.
///
/// # Errors
///
/// The open's error, a mode the creation left with neither bit for its owner among its causes;
/// `InvalidData` for an entry that is no regular file, whose mode stays as it is; the error of the change of
/// mode or of the read behind it; and `PermissionDenied` for a mode that does not read back as [`PRIVATE`],
/// as on a file system that takes no mode.
fn closed(directory: &HeldDirectory, staging: &OsStr) -> io::Result<()> {
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let opened = directory
        .entry(staging, libc::O_RDONLY | flags, 0)
        .or_else(|_| directory.entry(staging, libc::O_WRONLY | flags, 0))?;
    if !opened.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    opened.set_permissions(std::fs::Permissions::from_mode(PRIVATE))?;
    match opened.metadata()?.mode() & 0o7777 {
        PRIVATE => Ok(()),
        _ => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the staging file's mode does not read back as its owner's alone",
        )),
    }
}
