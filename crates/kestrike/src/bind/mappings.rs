//! The inventory `kestrike-bind` writes and the owner reads: one
//! `key=value` line per field, written to a temporary file, synced and
//! renamed into place, so a reader sees either the old file or the new one.
//!
//! A record write publishes its staging file in one of three forms, and its caller chooses by what a standing
//! record means to it. The replacing form ([`Mappings::write`], [`Mappings::write_bytes`],
//! [`Mappings::write_kept`], [`Mappings::write_bytes_in`]) renames the staging file over whatever the record's
//! name links: the form of a caller that owns the record and writes its next state. The create-only form
//! (`Mappings::create_bytes_in`, in the module `record_create` beside this one)
//! renames it only where the name links nothing
//! and refuses with the cause `Taken` where an entry stands there, which is left as it stood: the form of a
//! caller that writes a record only when it is absent and must replace no file, whoever put it there. The
//! exchanging form ([`Mappings::write_kept_over`]) is the form of a caller that replaces the file it read, as
//! one whose bytes are a conversion of that file: it exchanges its file with the entry at the record's name in
//! one call, looks at the entry the exchange displaced, and removes it only where it is the file read; where
//! it is another file, the write swaps the two names back and refuses. The three forms share every step up to
//! the look at the staging name (`Mappings::published_in`). One of those steps sets the staging file's mode to
//! 0600 through its unnamed descriptor, ahead of the first byte and of the link, so a record of any form is
//! published at mode 0600 whatever the process's umask took from the mode its create asked for. The forms that
//! write a record whose reader requires that mode ([`Mappings::write_private`], `Mappings::write_private_in`,
//! the create-only and the exchanging form) read the mode back as well and refuse where it is not 0600.
//!
//! - REPLACES-READ: a write of the exchanging form returns with the record's name linking the file it wrote
//!   only where the entry it took from that name is the file its caller read, and it removes that file alone,
//!   behind the look that shows it. Every other entry it finds at the record's name stands there at its
//!   return, with its inode and its bytes. The entry it takes from the record's name stands at the record's
//!   displaced name until that look: a name no staging sweep reads and no record is written under, where no
//!   write removes an entry but this form's, behind a look that shows the file read or the write's own file.
//!   Two returns leave an entry it found at the record's name at the displaced name instead, kept and named
//!   in the write's error: a swap back that fails, and a swap back that moves a file other than the written
//!   file from the record's name to the displaced name.
//! - REMOVES-READ: a removal by a caller that decoded the record ([`Mappings::discard_read`]) sets the record
//!   aside at the removal's own name, the record's name plus [`REMOVING_SUFFIX`], looks at it there and unlinks it
//!   there. That name is a removal's alone: no record is written under it, no staging sweep reads it, and no
//!   write displaces an entry to it. An entry that the look shows to be another file than the one read goes back
//!   to the record's name with its inode and its bytes. The kernel unlinks by a name and takes no file, so the
//!   removal cannot bind its unlink to the file that it looked at. It reads the held file's count of links
//!   ahead of the unlink and behind it, and refuses where the count does not show that file to have lost a name.
//!   Behind an unlink that ran it syncs the directory whatever the count shows.
//!   What stays is a limit. For the record of a state directory: a
//!   party that puts a file at `mappings.removing` between that look and the unlink loses that file. Where it
//!   put the file there by a rename over the entry, that rename took the read file's name, the count falls by
//!   one all the same, and the release answers as for its own removal, with no word of the other file. A move
//!   back that fails leaves the entry at the removal's name, and the removal's error names that name.
//!
//!   A removal that ended between its move and its unlink leaves the record at the removal's name. The next
//!   acquisition of the directory's owner lock that sweeps moves it back ahead of its sweep
//!   ([`Mappings::returned_in`]), where `mappings` links nothing and the entry passes the judgment of the
//!   record's own read; an entry that fails it stays, and the acquisition refuses, as it does where its look at
//!   `mappings` fails beside such an entry. Beside a record at the
//!   record's name the entry is read for no decision and stays, and a release refuses ahead of its first act on
//!   a device ([`Mappings::removal_free`]). A read that moves nothing takes the entry at the removal's name where
//!   the record's name links nothing ([`Mappings::pinned_or_set_aside`]), by the pin of the recovery, and a look
//!   that asks only whether a directory holds a record counts an entry at either name ([`Mappings::stands`]), so
//!   neither answers for a directory that holds a record as for one that holds none. A record's displaced name
//!   has no part in a removal.
//!
//! Each read of [`Mappings`] that opens the record's file decodes the file's bytes in one call that also takes
//! their SHA-256 (`Mappings::decoded`), so the digest such a read returns is that of the bytes its record came
//! from. `Mappings::parsed` parses a text that its caller read and takes no digest. THE RELEASE'S RECORD,
//! which [`Released`](super::Released) states, rests on this pairing.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::Ipv4Addr;
use std::num::NonZeroU32;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::aside::ESCALATE;
use super::behind_open::Opened;
use super::binder::Trusted;
use super::canonical_number;
use super::eni::{
    Eni, NetState, format_mac, is_eni_id, next_hop, parse_cidr, parse_mac, unicast, valid_eni_ipv4,
};
use super::held_directory::{HeldDirectory, reopened_regular};
use super::host::{InstanceMark, STATUS_BYTES, serial_of, volume_id_of};
use super::identity::{IDENTITIES, format_pci, parse_pci};
use super::kind::{DeviceKind, is_serial};
use super::record_step::{RecordStep, StepWriter, step};
use super::wc::{WcManifest, WcModule, sha256};
use crate::net::MAX_PEERS;

pub(crate) const MAPPINGS_NAME: &str = "mappings";

pub const KEPT_ACT: &str = "see RB-bind-volume step 3";

/// [`Mappings::write_kept`] links the synced file at the record's path plus this suffix and renames it over the
/// record. [`check_record_name`] reserves each name that ends in the suffix, in any ASCII case, for staging, so a
/// record's name differs from every record's staging name.
pub(crate) const STAGING_SUFFIX: &str = ".tmp";

/// A record's displaced name is the record's path plus this suffix. [`Mappings::write_kept_over`] moves its
/// synced file there ahead of its exchange with the record's name, so the entry the exchange takes from the
/// record's name stands there until the write has looked at it. [`check_record_name`] reserves each name
/// that ends in the suffix, in any ASCII case, so a record's name differs from every record's displaced name,
/// and [`staged_record`] maps no such name, so no staging sweep lists or removes an entry under one.
pub(crate) const DISPLACED_SUFFIX: &str = ".displaced";

/// The removal's own name of a record is the record's path plus this suffix. [`Mappings::discard_read`] moves the
/// record there ahead of its unlink, so the entry that it unlinks stands at a name that a removal alone uses: no
/// record is written under it, no write displaces an entry to it, and a build that knows no such suffix neither
/// reads nor makes an entry there. [`check_record_name`] reserves each name that ends in the suffix, in any
/// ASCII case, and [`staged_record`] maps no such name, so no staging sweep lists or removes an entry under one.
pub(crate) const REMOVING_SUFFIX: &str = ".removing";

/// The removal's own name of the record `name`.
pub(crate) fn removing(name: &OsStr) -> OsString {
    let mut removing = name.to_owned();
    removing.push(REMOVING_SUFFIX);
    removing
}

/// Whether `name` ends in [`REMOVING_SUFFIX`] by the match of [`check_record_name`], which refuses it for that
/// suffix: a caller that refuses what the record writer refuses says by this which suffix it was.
#[cfg(any(test, kestrike_lab))]
pub(crate) fn removal_name(name: &OsStr) -> bool {
    suffixed(name.as_bytes(), REMOVING_SUFFIX).is_some()
}

/// The cause an acquisition of the owner lock carries where an entry at the removal's own name is not taken back
/// as the directory's record: the name, what refused in the words of its own text, and the refusal itself where
/// it is an I/O error, so that a caller reads the refusal of trust or of the file system that stands behind it.
#[derive(Debug)]
pub struct Unreturned {
    name: OsString,
    told: String,
    cause: Option<io::Error>,
}

impl Unreturned {
    /// Returns the cause when `error` directly wraps an `Unreturned`.
    pub fn of(error: &io::Error) -> Option<&Self> {
        error.get_ref()?.downcast_ref()
    }

    /// The I/O error that refused, where one did.
    pub fn cause(&self) -> Option<&io::Error> {
        self.cause.as_ref()
    }

    /// The error of an acquisition that did not take the entry at `name` back, for the I/O error `cause`: it has
    /// the kind of `cause` and carries an `Unreturned`.
    pub fn refusal(name: &OsStr, cause: io::Error) -> io::Error {
        let (name, told, kind) = (name.to_owned(), format!("{cause:?}"), cause.kind());
        let cause = Some(cause);
        io::Error::new(kind, Self { name, told, cause })
    }
}

impl std::fmt::Display for Unreturned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { name, told, .. } = self;
        write!(
            f,
            "the entry at the removal's name {name:?} is not taken back as the directory's record, and it stays \
             where it stands: {told}"
        )
    }
}

impl std::error::Error for Unreturned {}

/// A case-folding directory resolves every ASCII case variant of [`STAGING_SUFFIX`] to one entry, so
/// `staged_record` matches the suffix case-insensitively.
/// Inserting non-ASCII bytes within or after a matching suffix preserves the match.
/// `staged_record` drops trailing periods before the match, as a FAT-family directory does: `record.tmp.` matches.
/// A directory that equates names by a further rule can resolve another spelling to a staging entry.
/// A name that ends in [`DISPLACED_SUFFIX`] or in [`REMOVING_SUFFIX`] is no staging name: `staged_record` maps
/// none.
pub(crate) fn staged_record(name: &[u8]) -> Option<&[u8]> {
    suffixed(name, STAGING_SUFFIX)
}

/// The bytes of `name` ahead of `suffix`, where the ASCII bytes of `name`, its trailing periods dropped, end in
/// `suffix` in any ASCII case: the match of [`staged_record`], for the staging suffix, the displaced one and the
/// removal's.
fn suffixed<'n>(name: &'n [u8], suffix: &str) -> Option<&'n [u8]> {
    let mut tail = name
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, byte)| byte.is_ascii())
        .skip_while(|(_, byte)| **byte == b'.');
    let at = suffix.bytes().rev().try_fold(name.len(), |_, expected| {
        let (at, byte) = tail.next()?;
        byte.eq_ignore_ascii_case(&expected).then_some(at)
    })?;
    Some(&name[..at])
}

/// `check_record_name` reserves names recognized by [`staged_record`] for staging entries, names that end in
/// [`DISPLACED_SUFFIX`] by the same match for displaced entries, and names that end in [`REMOVING_SUFFIX`] by
/// the same match for a record that its removal set aside.
///
/// # Errors
///
/// For a staging name, `check_record_name` returns `InvalidInput` with a message identifying `name` and
/// [`STAGING_SUFFIX`]; for a displaced name, `InvalidInput` with a message identifying `name` and
/// [`DISPLACED_SUFFIX`]; for a removal's name, `InvalidInput` with a message identifying `name` and
/// [`REMOVING_SUFFIX`].
pub(crate) fn check_record_name(name: &OsStr) -> io::Result<()> {
    let (suffix, reserved) = if staged_record(name.as_bytes()).is_some() {
        (
            STAGING_SUFFIX,
            "the staging suffix in any ASCII case, which is reserved for staging files",
        )
    } else if suffixed(name.as_bytes(), DISPLACED_SUFFIX).is_some() {
        (
            DISPLACED_SUFFIX,
            "the displaced suffix in any ASCII case, which is reserved for the entry a record write displaced",
        )
    } else if suffixed(name.as_bytes(), REMOVING_SUFFIX).is_some() {
        (
            REMOVING_SUFFIX,
            "the removal's suffix in any ASCII case, which is reserved for a record that its removal set aside",
        )
    } else {
        return Ok(());
    };
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("the record name {name:?} ends in {suffix:?}, {reserved}"),
    ))
}

/// An owner's staging sweep uses `names` to select records and `whole` to validate their staged contents: `whole`
/// takes the record name (the staging name stripped of [`STAGING_SUFFIX`]) and the opened staging file.
#[derive(Clone, Copy)]
pub(crate) struct Family<'a> {
    pub(crate) names: &'a dyn Fn(&[u8]) -> bool,
    /// The longest whole record, in bytes.
    pub(crate) bound: u64,
    pub(crate) whole: &'a dyn Fn(&[u8], &File) -> io::Result<bool>,
}

#[cfg(test)]
thread_local! {
    /// Tests override the owner UID that `procfs_user` returns for one entry, `/proc/self` or `/proc/thread-self`,
    /// to model a thread whose effective UID differs from its group leader's.
    pub(crate) static PROCFS_USER: std::cell::Cell<Option<(&'static str, u32)>> =
        const { std::cell::Cell::new(None) };
    pub(crate) static STAND_IN_STATUS: std::cell::RefCell<Option<std::path::PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

fn procfs_user(entry: &str) -> io::Result<u32> {
    use std::os::unix::fs::MetadataExt;
    #[cfg(test)]
    if let Some((scripted, user)) = PROCFS_USER.get()
        && scripted == entry
    {
        return Ok(user);
    }
    fs::metadata(entry).map(|meta| meta.uid())
}

/// `filesystem_user` reads the calling thread's filesystem UID from `/proc/thread-self/status` with a
/// [`STATUS_BYTES`] (1 MiB) read limit.
fn filesystem_user() -> io::Result<u32> {
    #[cfg(test)]
    if let Some(("/proc/thread-self", user)) = PROCFS_USER.get() {
        return Ok(user);
    }
    #[cfg(test)]
    if let Some(status) = STAND_IN_STATUS.with_borrow(Clone::clone) {
        return filesystem_user_at(&status);
    }
    filesystem_user_at(Path::new("/proc/thread-self/status"))
}

pub(super) fn filesystem_user_at(status: &Path) -> io::Result<u32> {
    let unread =
        |error: io::Error| io::Error::new(error.kind(), format!("{}: {error}", status.display()));
    let bytes = Mappings::read_bytes(status, STATUS_BYTES, |_| true).map_err(unread)?;
    filesystem_uid(&bytes).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} holds no one Uid line of four numbers", status.display()),
        )
    })
}

/// `filesystem_uid` returns the fourth number of the `Uid:` line, the filesystem UID, when `status` holds exactly one
/// such line of exactly four canonical `u32` numbers. Other lines may hold any bytes.
pub(super) fn filesystem_uid(status: &[u8]) -> Option<u32> {
    let mut lines = status
        .split(|&byte| byte == b'\n')
        .filter_map(|line| line.strip_prefix(b"Uid:"));
    let (ids, None) = (lines.next()?, lines.next()) else {
        return None;
    };
    let ids: Vec<u32> = ids
        .split(u8::is_ascii_whitespace)
        .filter(|id| !id.is_empty())
        .map(canonical_number::<u32>)
        .collect::<Option<_>>()?;
    match ids[..] {
        [_real, _effective, _saved, filesystem] => Some(filesystem),
        _ => None,
    }
}

#[must_use]
pub(crate) fn sweep(directory: &HeldDirectory, families: &[Family<'_>]) -> Vec<KeptStaging> {
    match filesystem_user() {
        Ok(user) => swept(directory, user, families),
        Err(error) => vec![KeptStaging(Kept::Sweep(Failure::Owner(error)))],
    }
}

/// `sweep_at` shares `directory`'s open file description, including any lock that description holds. `sweep_at`
/// requires staging files to match the owner UID of `/proc/self`.
#[must_use]
pub(crate) fn sweep_at(
    directory: std::os::fd::BorrowedFd<'_>,
    families: &[Family<'_>],
) -> Vec<KeptStaging> {
    let held = match HeldDirectory::duplicate(directory) {
        Ok(held) => held,
        Err(error) => return vec![KeptStaging(Kept::Sweep(Failure::Listing(error)))],
    };
    match procfs_user("/proc/self") {
        Ok(user) => swept(&held, user, families),
        Err(error) => vec![KeptStaging(Kept::Sweep(Failure::Owner(error)))],
    }
}

/// `swept` lists `directory` once and acts on each name that [`staged_record`] maps to a record `families`
/// recognize as they stand or in ASCII lowercase. It reports `Keeping::Spelling` unless the first matching family
/// recognizes the record bytes as they stand and stripping [`STAGING_SUFFIX`] from the name yields them; for an
/// exact match it delegates removal to [`removed_staging`]. For each removed entry, `swept` reports the entry's
/// name, the pinned file's owner UID and the pinned file's length in bytes. It reports each retained
/// recognized entry and each failed listing, unlink or sync. One directory sync follows the last unlink.
///
/// Where the listing holds a candidate, `swept` reads the kernel's overflow UID and retains each entry whose UID
/// equals it, because every user that the caller's user namespace leaves unmapped reads as that UID. A failed
/// read of the overflow UID reports `Failure::Owner` and removes nothing.
pub(crate) fn swept(
    directory: &HeldDirectory,
    owner: u32,
    families: &[Family<'_>],
) -> Vec<KeptStaging> {
    let listed = directory.names_where(|name| matched(name, families).is_some());
    let names = match listed {
        Ok(names) => names,
        Err(error) => return vec![KeptStaging(Kept::Sweep(Failure::Listing(error)))],
    };
    if names.is_empty() {
        return Vec::new();
    }
    let overflow = match super::lock::overflow_uid() {
        Ok(overflow) => overflow,
        Err(error) => return vec![KeptStaging(Kept::Sweep(Failure::Owner(error)))],
    };
    let mut kept = Vec::new();
    let mut removed = false;
    for name in names {
        let Some((record, family, spelled)) = matched(name.as_bytes(), families) else {
            continue;
        };
        let exact =
            spelled && name.as_bytes().strip_suffix(STAGING_SUFFIX.as_bytes()) == Some(record);
        let judged = match exact {
            true => removed_staging(directory, (&name, record), (owner, overflow), family),
            false => Err(Keeping::Spelling),
        };
        match judged {
            Ok(bytes) => {
                removed = true;
                kept.push(KeptStaging(Kept::Removed(name, owner, bytes)));
            }
            Err(cause) => kept.push(KeptStaging(Kept::Entry(name, cause))),
        }
    }
    if removed && let Err(error) = Mappings::sync_in(directory) {
        kept.push(KeptStaging(Kept::Sweep(Failure::Unsynced(error))));
    }
    kept
}

/// `matched` returns the record that [`staged_record`] maps `name` to, and the first family of `families` that
/// recognizes the record as it stands (`true`) or in ASCII lowercase (`false`).
fn matched<'n, 'f>(
    name: &'n [u8],
    families: &'f [Family<'f>],
) -> Option<(&'n [u8], &'f Family<'f>, bool)> {
    let record = staged_record(name)?;
    families
        .iter()
        .find_map(|family| spelled(record, family.names).map(|exact| (record, family, exact)))
}

fn spelled(record: &[u8], names: &dyn Fn(&[u8]) -> bool) -> Option<bool> {
    match (names(record), names(&record.to_ascii_lowercase())) {
        (true, _) => Some(true),
        (false, true) => Some(false),
        (false, false) => None,
    }
}

pub(crate) fn staging_name(name: &[u8], records: &dyn Fn(&[u8]) -> bool) -> bool {
    staged_record(name).is_some_and(|record| spelled(record, records).is_some())
}

pub(crate) fn staging_names(
    directory: &HeldDirectory,
    records: &dyn Fn(&[u8]) -> bool,
) -> io::Result<Vec<OsString>> {
    directory.names_where(|name| staging_name(name, records))
}

/// `removed_staging` pins `name` once with `O_PATH | O_NOFOLLOW` and attempts to unlink `name` when the pinned
/// entry is a regular file of `owner` with one link and at most `family.bound` bytes, is empty or, read through a
/// read-only open of the pinned file's `/proc/thread-self/fd` path, passes `family.whole`, and `name` still links
/// it. `removed_staging` opens the pinned file for reading only after confirming its regular-file type, owner,
/// single link, and size in `1..=family.bound`. It retains a file whose UID equals `overflow`.
/// `removed_staging` also retains a file when `family.whole` returns an error carrying [`Foreign`]. After a
/// successful unlink, `removed_staging` returns the pinned file's length in bytes.
fn removed_staging(
    directory: &HeldDirectory,
    (name, record): (&OsStr, &[u8]),
    (owner, overflow): (u32, u32),
    family: &Family<'_>,
) -> Result<u64, Keeping> {
    let (pinned, meta) = pinned_own(directory, name, (owner, overflow))?;
    if meta.len() > family.bound {
        return Err(Keeping::Bound(meta.len()));
    }
    if meta.len() > 0 {
        let file =
            super::held_directory::reopened(name, &pinned, false).map_err(Keeping::Unopened)?;
        let proved = (family.whole)(record, &file).map_err(|error| match Foreign::of(&error) {
            Some(cause) => Keeping::Foreign(cause),
            None => Keeping::Unexamined(error),
        })?;
        if !proved {
            return Err(Keeping::Unproved);
        }
    }
    unlinked(directory, name, &pinned).map(|()| meta.len())
}

fn pinned_own(
    directory: &HeldDirectory,
    name: &OsStr,
    (owner, overflow): (u32, u32),
) -> Result<(File, fs::Metadata), Keeping> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let pinned = directory.placed(name).map_err(Keeping::Unopened)?;
    let meta = pinned.metadata().map_err(Keeping::Unexamined)?;
    let kind = meta.file_type();
    if kind.is_symlink() {
        return Err(Keeping::Type("a symbolic link"));
    }
    if kind.is_dir() {
        return Err(Keeping::Type("a directory"));
    }
    if kind.is_fifo() {
        return Err(Keeping::Type("a FIFO"));
    }
    if kind.is_socket() {
        return Err(Keeping::Type("a socket"));
    }
    if !kind.is_file() {
        return Err(Keeping::Type("a special file"));
    }
    if meta.uid() != owner || meta.uid() == overflow {
        return Err(Keeping::User(meta.uid()));
    }
    if meta.nlink() != 1 {
        return Err(Keeping::Linked(meta.nlink()));
    }
    Ok((pinned, meta))
}

fn unlinked(directory: &HeldDirectory, name: &OsStr, pinned: &File) -> Result<(), Keeping> {
    match directory.links(name, pinned) {
        Ok(true) => step(RecordStep::Unlink, || directory.unlink(name)).map_err(Keeping::Unlinked),
        Ok(false) => Err(Keeping::Replaced),
        Err(error) => Err(Keeping::Unexamined(error)),
    }
}

/// A `KeptStaging` is one line of a staging sweep's report: a recognized entry the sweep kept, an entry the
/// sweep removed, or a sweep-level failure.
#[derive(Debug)]
pub struct KeptStaging(Kept);

#[derive(Debug)]
enum Kept {
    Entry(OsString, Keeping),
    /// `Removed` holds the entry's name, the pinned file's owner UID and the pinned file's length in bytes.
    /// The sweep unlinked a regular file with one hard link. The file was empty or passed its family's
    /// `whole` check.
    Removed(OsString, u32, u64),
    Sweep(Failure),
}

#[derive(Debug)]
enum Keeping {
    Spelling,
    Type(&'static str),
    User(u32),
    Linked(u64),
    Bound(u64),
    Unproved,
    Foreign(Foreign),
    Bytes(u64),
    Live,
    Replaced,
    Unopened(io::Error),
    Unexamined(io::Error),
    Unlinked(io::Error),
}

#[derive(Debug)]
enum Failure {
    Listing(io::Error),
    Owner(io::Error),
    Unsynced(io::Error),
}

impl KeptStaging {
    /// `parted` returns two vectors: the lines of removed entries, then every other line. Each vector keeps
    /// the order of `report`. A caller that refuses when the sweep keeps an entry prints the first vector and
    /// refuses when the second vector is nonempty.
    pub fn parted(report: Vec<Self>) -> (Vec<Self>, Vec<Self>) {
        report.into_iter().partition(Self::removed)
    }

    pub fn removed(&self) -> bool {
        matches!(self.0, Kept::Removed(..))
    }

    /// If any entry satisfies `misplaced()`, `joined` formats every entry with an empty `act`.
    pub fn joined(kept: &[Self], directory: &Path, act: &str) -> String {
        let act = match kept.iter().any(Self::misplaced) {
            true => "",
            false => act,
        };
        let lines: Vec<String> = kept
            .iter()
            .map(|kept| kept.located(directory, act).to_string())
            .collect();
        lines.join("; ")
    }

    pub fn misplaced(&self) -> bool {
        let placement = |cause: &Keeping| match cause {
            Keeping::Unopened(error) | Keeping::Unexamined(error) => {
                super::Misplaced::of(error).is_some()
            }
            _ => false,
        };
        matches!(&self.0, Kept::Entry(_, cause) if placement(cause))
    }

    /// For a kept entry, the display reads `kept the staging entry "<name>" in <directory>: <cause>; <act>`. A
    /// failure of the sweep uses [`KeptStaging`]'s display format.
    /// If the entry satisfies `misplaced()` or `act` is empty, the display ends at `<cause>`. For a removed
    /// entry, the display reads `removed the staging entry "<name>" in <directory>: <proof>`. Both forms escape
    /// each byte of `directory` outside printable ASCII.
    pub fn located<'a>(&'a self, directory: &'a Path, act: &'a str) -> impl std::fmt::Display + 'a {
        Located {
            kept: self,
            directory,
            act,
        }
    }

    pub fn entry(&self) -> Option<&OsStr> {
        match &self.0 {
            Kept::Entry(name, _) => Some(name),
            Kept::Removed(..) | Kept::Sweep(_) => None,
        }
    }

    pub fn failed(&self) -> bool {
        let step = |cause: &Keeping| {
            matches!(
                cause,
                Keeping::Unopened(_) | Keeping::Unexamined(_) | Keeping::Unlinked(_)
            )
        };
        match &self.0 {
            Kept::Entry(_, cause) => step(cause),
            Kept::Removed(..) => false,
            Kept::Sweep(_) => true,
        }
    }
}

struct Proof(u32, u64);

impl std::fmt::Display for Proof {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self(user, bytes) = self;
        write!(f, "a file of user {user} with one name, ")?;
        match bytes {
            0 => f.write_str("empty"),
            _ => write!(f, "{bytes} bytes that its record's proof accepts"),
        }
    }
}

impl std::fmt::Display for KeptStaging {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (name, cause) = match &self.0 {
            Kept::Entry(name, cause) => (name, cause),
            Kept::Removed(name, user, bytes) => {
                let proof = Proof(*user, *bytes);
                return write!(f, "removed the staging entry {name:?}: {proof}");
            }
            Kept::Sweep(Failure::Listing(error)) => {
                return write!(f, "the staging sweep listed no entry: {error}");
            }
            Kept::Sweep(Failure::Owner(error)) => {
                return write!(f, "the staging sweep read no owner: {error}");
            }
            Kept::Sweep(Failure::Unsynced(error)) => {
                return write!(
                    f,
                    "the directory sync behind the staging sweep's unlinks failed: {error}"
                );
            }
        };
        write!(f, "kept the staging entry {name:?}: {cause}")
    }
}

impl std::fmt::Display for Keeping {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Spelling => f.write_str("another spelling of a record's staging name"),
            Self::Type(kind) => f.write_str(kind),
            Self::User(user) => write!(f, "a file of user {user}"),
            Self::Linked(names) => write!(f, "a file of {names} names"),
            Self::Bound(bytes) => write!(f, "{bytes} bytes, past its record's bound"),
            Self::Unproved => f.write_str("bytes its record's proof refuses"),
            Self::Foreign(cause) => write!(f, "{cause}"),
            Self::Bytes(bytes) => write!(
                f,
                "a file of {bytes} bytes, where the write removes an empty file alone"
            ),
            Self::Live => f.write_str("an empty file that a write in progress holds locked"),
            Self::Replaced => f.write_str("its name links another file than the one opened"),
            Self::Unopened(error) => write!(f, "its open failed: {error}"),
            Self::Unexamined(error) => write!(f, "its read failed: {error}"),
            Self::Unlinked(error) => write!(f, "its unlink failed: {error}"),
        }
    }
}

struct Located<'a> {
    kept: &'a KeptStaging,
    directory: &'a Path,
    act: &'a str,
}

impl std::fmt::Display for Located<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (directory, act) = (super::binder::escaped_path(self.directory), self.act);
        match &self.kept.0 {
            Kept::Entry(name, cause) => {
                write!(f, "kept the staging entry {name:?} in {directory}: {cause}")?;
                match act.is_empty() || self.kept.misplaced() {
                    true => Ok(()),
                    false => write!(f, "; {act}"),
                }
            }
            Kept::Removed(name, user, bytes) => {
                let proof = Proof(*user, *bytes);
                write!(
                    f,
                    "removed the staging entry {name:?} in {directory}: {proof}"
                )
            }
            Kept::Sweep(_) => self.kept.fmt(f),
        }
    }
}

/// One NVMe controller bound to `vfio-pci`, as identified while it was on its kernel driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NvmeBinding {
    /// The volume ID in its `vol-` form.
    pub volume: String,
    /// The PCI address, `dddd:bb:dd.f`.
    pub bdf: String,
    pub nsid: u32,
    pub sector_size: u32,
    /// Namespace capacity in bytes.
    pub capacity: u64,
    /// The kernel driver the controller was bound to.
    pub original_driver: String,
    /// The `driver_override` the controller held, if any.
    pub original_override: Option<String>,
    pub kind: DeviceKind,
    pub serial: String,
    /// The PCI vendor and device.
    pub pci: (u16, u16),
}

impl NvmeBinding {
    pub fn of_kind(word: &str) -> Option<Self> {
        let kind = DeviceKind::parse(word)?;
        let row = IDENTITIES.iter().find(|row| row.kind == kind)?;
        Some(Self {
            volume: String::new(),
            bdf: String::new(),
            nsid: 0,
            sector_size: 0,
            capacity: 0,
            original_driver: String::new(),
            original_override: None,
            kind,
            serial: String::new(),
            pci: row.identity.pci,
        })
    }
}

/// The dataplane ENI bound to `vfio-pci`, as identified while it was on
/// `ena`, with the kernel network state release restores and the next-hop
/// MAC toward each peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EniBinding {
    /// The ENI as its resolution found it. A read that feeds a start, a bind, a release or a write holds its
    /// address to one the ENI can hold in the recorded subnet, inside it and neither the unspecified address, a
    /// loopback or a multicast address nor the limited broadcast address, and to one of the addresses `net`
    /// saves; and its MAC to one that names one station, neither all zeros nor a group address. It refuses any
    /// other as `Format("eni.ipv4")` and as `Format("eni.mac")`.
    pub eni: Eni,
    pub original_driver: String,
    pub original_override: Option<String>,
    pub net: NetState,
    /// Each peer's address and the MAC of its next hop. A read that feeds a start, a bind, a release or a write
    /// holds the field to one MAC for each hop address, a MAC that names one station. A peer's hop is its own
    /// address inside the ENI's subnet and the subnet's router outside it, as the binder resolves it. So such a
    /// read refuses, as `Format("eni.next_hops")`, an all-zero MAC, a group MAC, a second MAC for one peer
    /// address, and two MACs for two peers behind the router; it admits a pair that repeats, one MAC under two
    /// addresses, and a peer of the subnet under a MAC of its own. One peer of the subnet is held with the
    /// routed peers: a peer at the router's address, the subnet's network address plus one, shares their hop,
    /// so the read refuses it beside a peer behind the router under another MAC and admits it alone or under
    /// the same MAC. The read holds a peer's address to no class: a bind refuses a peer that names no single
    /// station at its request (`one_station` of `bind/eni.rs`), and the read admits one that a record holds,
    /// so the release of such a record still returns the ENI.
    pub next_hops: Vec<(Ipv4Addr, [u8; 6])>,
}

/// The host's bound devices, the write-combining kernel and modules checked
/// before they bound, and the instance and boot they were bound in. An owner
/// binds the NVMe controller and the ENI; a client binds the ENI alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mappings {
    pub instance: String,
    pub boot: String,
    pub wc: WcManifest,
    pub nvme: Option<NvmeBinding>,
    pub eni: Option<EniBinding>,
    pub marks: Marks,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Marks {
    pub nvme: Option<InstanceMark>,
    pub eni: Option<InstanceMark>,
}

/// Why a mappings file was refused.
#[derive(Debug)]
pub enum MappingsError {
    Io(io::Error),
    /// A field is missing, repeated, unknown or malformed, or no device is recorded. A read that feeds a start,
    /// a bind, a release or a write also returns it for a well-formed `eni.next_hops`, `eni.ipv4` or `eni.mac`
    /// that it refuses, as the fields of [`EniBinding`] state; the measurement cell's stop of kind `ebs` takes
    /// those three by structure alone.
    Format(&'static str),
    /// The file's format version is not this reader's.
    Version,
    OtherVersion {
        record: u32,
        build: u32,
    },
    /// The file was written on another instance.
    Instance,
    /// The file was written during another boot.
    Boot,
}

impl MappingsError {
    pub fn formats(record: u32, build: u32) -> String {
        let (low, high) = READS;
        format!(
            "holds mappings format {record} in its format= line, and this build reads formats {low} to {high} \
             and writes format {build}"
        )
    }

    /// The pair contains the cause and remedy for [`MappingsError::Instance`], in that order.
    pub fn other_instance(record: &str, give: &str) -> (String, String) {
        let cause = format!(
            "the record {record} holds another instance ID than \
             /sys/devices/virtual/dmi/id/board_asset_tag reads on this host, as a record \
             written on another instance does"
        );
        (cause, left_in_place(record, give))
    }
}

pub fn left_in_place(record: &str, give: &str) -> String {
    format!(
        "where the binding meant belongs to another directory, {give}; otherwise {ESCALATE}, and \
         leave the record {record} in place"
    )
}

pub const CROSSING: &str = "step 9 of RB-wave";

pub const NOT_THE_WRITER: &str = "this build did not write the record, and that step withholds a host whose \
                                  installed build is not the writer: release nothing, install nothing and \
                                  escalate with this output and a listing of the state directory to the \
                                  owner of the host's bindings; within that step the release is the act of \
                                  the build that wrote the record, and the escalation rules whether that \
                                  build is installed again";

/// The refusal as one sentence about the file. The sentence names no path: a caller that prints it writes the file's path ahead of it. Two callers print by it, both starts of a hosted client: the linked start and the client program. The sentence of `OtherVersion` speaks of such a start, in its words "this start counts as a hosted client's start on this boot", and is true of those two alone; the other sentences speak of the file alone. The binder, the soak program and the record inspector print a refusal by its `Debug` form, with lines of their own. An `Io` of kind `InvalidData` is no error of the operating system: where it carries the held directory's cause, that the file stands on another mount than its directory or that a mount could not be read, it reads by that cause, and otherwise by the four states of a file the read refuses under that kind; a caller whose own rule of the file's owner and mode refused it says so itself, ahead of this sentence, as both starts do. A `Format` names what the reader found wrong as the reader names it: a field by its key, also where the field is well formed and the read refuses its value, and `device`, `line` and `key` for a file that records no device, a line with no `=` and a key outside the format. A `Boot` says what the check compares, two texts, and not which boot came first. The binder's `state directory`, for a state directory replaced under a bind, names no part of a file, and the binder prints it by no sentence of this text.
impl std::fmt::Display for MappingsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) if error.kind() == io::ErrorKind::InvalidData => {
                match super::Misplaced::of(error) {
                    Some(cause) => write!(f, "the file cannot be read: {cause}"),
                    None => f.write_str(
                        "the file is no regular file, is longer than a mappings file may be, was read short of its first length, or holds bytes that are no UTF-8",
                    ),
                }
            }
            Self::Io(error) => write!(f, "the file cannot be read: {error}"),
            Self::Format(field) => {
                write!(
                    f,
                    "the file's `{field}` is missing, repeated, unknown or malformed, or holds a value this read refuses"
                )
            }
            Self::Version => f.write_str("the file holds no line of a format this build reads"),
            Self::OtherVersion { record, build } => write!(
                f,
                "the file {}; this start counts as a hosted client's start on this boot, so no release and no bind of this host follows on this boot: run no reset, take no other state directory, withhold the host and escalate with this output to the owner of the host's bindings; {CROSSING} states the crossing, in which the build that wrote the record releases it",
                Self::formats(*record, *build)
            ),
            Self::Instance => f.write_str("the file was written on another instance"),
            Self::Boot => f.write_str(
                "the boot identity the record names differs from the one this host reads now",
            ),
        }
    }
}

impl std::error::Error for MappingsError {}

/// The cause a record write carries when the entry it checked is another file than the one it wrote, or than the
/// one its caller read, or, behind the publication of a write with a file read, no entry. The write
/// reports it as the payload of its `io::Error`, so a caller tells these refusals from every other error of the
/// same kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unconfirmed {
    /// Ahead of the rename the staging name linked another file. The write made no rename: the record's name and
    /// the entry at the staging name stand as they stood. The error's kind is `InvalidData`.
    Staging,
    /// The post-rename check found that the record's name referred to a different file than the one written. The
    /// rename may have installed an entry that took the staging name after the staging check, or another entry
    /// may have taken the record's name after the rename. The write reports this cause in an error of kind
    /// `Other`.
    Installed,
    /// The record's name linked another file than the one the caller read there, or none: at the write's look
    /// ahead of its renames, at its exchange, where the name linked nothing, or behind the exchange, by the look
    /// at the entry it displaced. An unlink of the record's name between the exchange and the probe also yields
    /// `Displaced`. The write left the binding at the record's name unchanged, or
    /// swapped the two names back. Nothing of the write is left in the directory: it unlinked its own file, or
    /// found the name that file stood at linking nothing or another file.
    Displaced,
    /// The refusal of [`Displaced`](Self::Displaced) with its cleanup unconfirmed: the look at the name the
    /// write's file stood at, or the unlink of that file, failed with the kind this carries. The record's name
    /// links what it linked, and the write's file may stand: under the staging name where the refusal came
    /// ahead of the write's renames, and under the record's displaced name where it came at the exchange or
    /// behind it. A staged watermark that holds marks beside an absent log is kept by the sweep of the log's
    /// next open, which is refused over it. A file at the displaced name is read by no sweep, and the next
    /// write of this form refuses while it stands.
    DisplacedUncleared(io::ErrorKind),
    /// Behind its publication, the write's look at the record's name found no entry: the name was unlinked
    /// or renamed aside behind the exchange, and the written file stands under no name the write knows. The
    /// look's error stands in the place a directory sync's error precedes, so a write whose directory sync
    /// failed as well returns the sync's error. Only [`Mappings::write_kept_over`] returns it, in an error of
    /// kind `NotFound`; every other write returns the look's own `NotFound`, with no cause.
    Absent,
}

impl Unconfirmed {
    /// The cause `error` carries, if a record write built it.
    pub(crate) fn of(error: &io::Error) -> Option<Self> {
        error.get_ref()?.downcast_ref::<Self>().copied()
    }

    /// The cause `error` carries, as [`of`](Self::of) reads it, or the cause under the text a record write
    /// put over it. The refusal of a second entry at the record's name carries
    /// [`Displaced`](Self::Displaced) so: its text names where the second entry stands, and `of` reads no
    /// cause on it. A caller that answers a write's error by its cause and keeps the write's text reads the
    /// cause here.
    pub(crate) fn under(error: &io::Error) -> Option<Self> {
        Self::of(error).or_else(|| {
            let text: &Precondition = error.get_ref()?.downcast_ref()?;
            Self::of(&text.error)
        })
    }

    fn error(self) -> io::Error {
        let kind = match self {
            Self::Staging => io::ErrorKind::InvalidData,
            Self::Installed => io::ErrorKind::Other,
            Self::Displaced | Self::DisplacedUncleared(_) | Self::Absent => io::ErrorKind::NotFound,
        };
        io::Error::new(kind, self)
    }
}

impl std::fmt::Display for Unconfirmed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Staging => "the staging name links another file than the one written",
            Self::Installed => "the record's name links another file than the one written",
            Self::Displaced => "the record's name links another file than the one read, or none",
            Self::Absent => "the record's name links no entry behind the write's publication",
            Self::DisplacedUncleared(failed) => {
                return write!(
                    f,
                    "the record's name links another file than the one read, or none, and the write's staging \
                     file may stand: its cleanup failed ({failed})"
                );
            }
        })
    }
}

impl std::error::Error for Unconfirmed {}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Foreign {
    Volume,
    Eni,
    Controller,
}

impl Foreign {
    fn of(error: &io::Error) -> Option<Self> {
        error.get_ref()?.downcast_ref().copied()
    }
}

impl std::fmt::Display for Foreign {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Volume => "a whole record of another volume than the record beside it",
            Self::Eni => "a whole record of another ENI than the record beside it",
            Self::Controller => {
                "a whole record with a volume beside a record with none, or with none beside a record with one"
            }
        })
    }
}

impl std::error::Error for Foreign {}

#[derive(Debug)]
pub(crate) struct Unsynced(io::Error, bool);

impl Unsynced {
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "the hardware cell reads it, and that module compiles in tests and under the measure feature"
        )
    )]
    pub(crate) fn of(error: &io::Error) -> bool {
        (error.get_ref()).is_some_and(|cause| cause.is::<Self>())
    }

    pub(crate) fn ran(error: &io::Error) -> bool {
        let cause = error
            .get_ref()
            .and_then(|cause| cause.downcast_ref::<Self>());
        cause.is_some_and(|cause| cause.1)
    }

    pub(super) fn error(failed: io::Error, ran: bool) -> io::Error {
        io::Error::new(failed.kind(), Self(failed, ran))
    }
}

impl std::fmt::Display for Unsynced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Unsynced {}

/// The cause under the text of a record write's refusal over an entry at the record's displaced name, with
/// the error of the call that found the entry: the move of [`Mappings::write_kept_over`]'s file to that name,
/// or the link of [`Mappings::renewed_in`]'s copy at it. The write changed nothing, and the entry stands until
/// an operator moves it. The refusal's text tells that move and names no place for the entry, so a caller
/// whose directory has a rule for that place tells this refusal by the cause and states the place behind the
/// text. The error's kind is `AlreadyExists`, which the link of a staging file over an entry returns as well.
#[derive(Debug)]
pub(crate) struct DisplacedTaken(io::Error);

impl DisplacedTaken {
    /// Whether `error` is a record write's refusal over an entry at the record's displaced name.
    pub(crate) fn under(error: &io::Error) -> bool {
        let text = (error.get_ref()).and_then(|cause| cause.downcast_ref::<Precondition>());
        text.and_then(|text| text.error.get_ref())
            .is_some_and(|cause| cause.is::<Self>())
    }

    /// The refusal over the entry at `displaced`, a record's displaced name, which `taken`, the error of the
    /// move or of the link, found there: the text of [`occupied`] over this cause, with `taken`'s kind.
    fn refusal(displaced: &OsStr, taken: io::Error) -> io::Error {
        let cause = io::Error::new(taken.kind(), Self(taken));
        Precondition::error(occupied(displaced), cause)
    }
}

impl std::fmt::Display for DisplacedTaken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for DisplacedTaken {}

#[derive(Debug)]
pub(crate) struct Unlooked(io::Error, bool);

impl Unlooked {
    pub(crate) fn ran(error: &io::Error) -> bool {
        let cause = error
            .get_ref()
            .and_then(|cause| cause.downcast_ref::<Self>());
        cause.is_some_and(|cause| cause.1)
    }

    fn error(failed: io::Error, ran: bool) -> io::Error {
        io::Error::new(failed.kind(), Self(failed, ran))
    }
}

impl std::fmt::Display for Unlooked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Unlooked {}

/// The rename that publishes a record write's staging file `from` onto the record's name `to` in the held
/// directory: [`HeldDirectory::rename`] for the replacing form, and for the create-only form a rename that
/// leaves a standing entry. The exchanging form is published by no `Publication`: its exchange stands in the
/// arm of [`Mappings::published_in`] that holds the file its caller read, so a caller that passes no file
/// read reaches no exchange, whatever `Publication` it passes.
pub(super) type Publication = fn(&HeldDirectory, &OsStr, &OsStr) -> io::Result<()>;

#[cfg(test)]
thread_local! {
    /// Tests use `LINKED` to act once between `Self::linked` and the pre-rename `directory.links` check in
    /// `installed_in`.
    pub(crate) static LINKED: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    /// A case sets `MODE_KEPT` for the next private write on this thread: the change of its unnamed staging
    /// file's mode returns success and changes nothing, as on a file system that takes no mode.
    pub(crate) static MODE_KEPT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A case scripts the errno of the next look at the staging name that the cleanup behind a refused
    /// publication makes on this thread: the look fails with it ahead of the call.
    pub(crate) static CLEANUP_LOOK_ERRNO: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// A case scripts the errno of the next unlink of the staging file that the same cleanup makes on this
    /// thread: the unlink fails with it ahead of the call, so the staging file stands.
    pub(crate) static CLEANUP_UNLINK_ERRNO: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// A case sets `SAMPLED` to act once in the path writer's clearing, between its read of the leftover's
    /// length on the pin and its attempt to lock the leftover.
    pub(crate) static SAMPLED: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
}

fn occupied(displaced: &OsStr) -> String {
    format!(
        "the displaced name {displaced:?} holds an entry, and this write changed nothing: the record and \
             that entry stand as they stood. The entry can be an earlier write's own file, the file an \
             earlier write replaced, a file another party put at the record's name, or a file that stood \
             under this name before the name was reserved: with no owner started over the directory, \
             compare it with the record, and move it aside, under a name that is no record's, no staging \
             name and no displaced name, only once the record is shown to hold what its owner last wrote; \
             where that is not shown, leave both as they stand and start no owner over the directory. Keep \
             the moved entry, and remove it only where its own origin shows that nothing else needs it"
    )
}

/// The record directory's file system must support `O_TMPFILE`.
fn unnamed_refused(error: io::Error) -> io::Error {
    let cause = match error.raw_os_error() {
        Some(libc::EOPNOTSUPP) => "the file system refuses an O_TMPFILE open (EOPNOTSUPP)",
        Some(libc::EISDIR) => "the kernel refuses an O_TMPFILE open (EISDIR)",
        _ => return error,
    };
    Precondition::error(
        format!(
            "the record's directory took no unnamed staging file: {cause}; a record directory stands on a file \
             system that takes O_TMPFILE"
        ),
        error,
    )
}

#[derive(Debug)]
struct Precondition {
    text: String,
    error: io::Error,
}

impl Precondition {
    fn error(text: String, error: io::Error) -> io::Error {
        io::Error::new(error.kind(), Self { text, error })
    }
}

impl std::fmt::Display for Precondition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for Precondition {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

/// The cause of a `renameat2` that refused a flag, for the text of the caller's refusal: `EINVAL` from the file
/// system, `ENOSYS` from a kernel with no such call, and `None` for every other error.
fn flag_refused(error: &io::Error) -> Option<&'static str> {
    match error.raw_os_error() {
        Some(libc::EINVAL) => Some("the file system refuses the flag (EINVAL)"),
        Some(libc::ENOSYS) => Some("the kernel has no renameat2 (ENOSYS)"),
        _ => None,
    }
}

/// The write for a caller that replaces the file it read needs `renameat2` with `RENAME_NOREPLACE` and with
/// `RENAME_EXCHANGE` in the record's directory, and has no publication without them: `error`, the refusal of
/// one of the two, gains a text where it is `EINVAL` or `ENOSYS`, and returns as it is otherwise.
fn unflagged(error: io::Error) -> io::Error {
    let Some(cause) = flag_refused(&error) else {
        return error;
    };
    Precondition::error(
        format!(
            "the record's directory took no renameat2 with RENAME_NOREPLACE or RENAME_EXCHANGE: {cause}; the write \
             for a caller that replaces the file it read has no other publication, and it renamed nothing at the \
             record's name"
        ),
        error,
    )
}

/// The removal of a record that its caller read needs `renameat2` with `RENAME_NOREPLACE` in the record's
/// directory, to set the record aside at the removal's own name: `error`, the refusal of that move, gains a text
/// where it is `EINVAL` or `ENOSYS`, and returns as it is otherwise.
fn unmoved(error: io::Error) -> io::Error {
    let Some(cause) = flag_refused(&error) else {
        return error;
    };
    Precondition::error(
        format!(
            "the record's directory took no renameat2 with RENAME_NOREPLACE: {cause}; the removal of a record sets \
             it aside by that move and by no other, and it moved and removed nothing at the record's name"
        ),
        error,
    )
}

/// The refusal of a removal over an entry at `aside`, the removal's own name: `AlreadyExists`, with a text that
/// says what stands and that this removal moved and removed neither entry.
fn removal_taken(aside: &OsStr, taken: io::Error) -> io::Error {
    let text = format!(
        "the removal's name {aside:?} holds an entry beside the record, and this removal moved and removed \
         neither: the record stands at its name and that entry at the removal's name, each as this removal found \
         it. A removal sets its record aside at that name, and a removal that ended there leaves a record at it"
    );
    Precondition::error(text, taken)
}

/// The cause a removal carries where its unlink ran and the count of links of the file that was read does not
/// show that file to be the one that lost its name: the removal's own name, and the count ahead of the unlink
/// and behind it. A caller that knows what it did ahead of the removal adds that to the text.
#[derive(Debug)]
pub(crate) struct Unlinked {
    name: OsString,
    ahead: u64,
    /// The count behind the unlink, or the words of the read of it that failed.
    behind: Result<u64, String>,
    /// The words of the directory's sync that failed behind the unlink, where it did.
    unsynced: Option<String>,
}

impl Unlinked {
    /// Returns the cause when `error` directly wraps an `Unlinked`.
    pub(crate) fn of(error: &io::Error) -> Option<&Self> {
        error.get_ref()?.downcast_ref()
    }

    fn unsynced(mut self, unsynced: &io::Error) -> Self {
        self.unsynced = Some(unsynced.to_string());
        self
    }
}

impl std::fmt::Display for Unlinked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            name,
            ahead,
            behind,
            unsynced,
        } = self;
        match behind {
            Ok(behind) => write!(
                f,
                "the removal unlinked an entry at its own name {name:?}, and the count of links of the file that \
                 was read, {ahead} ahead of the unlink and {behind} behind it, does not show that entry to be the \
                 file that was read"
            )?,
            Err(unread) => write!(
                f,
                "the removal unlinked an entry at its own name {name:?}, and the count of links of the file that \
                 was read, {ahead} ahead of the unlink, did not read behind it ({unread}), so nothing shows that \
                 entry to be the file that was read"
            )?,
        }
        match unsynced {
            Some(unsynced) => write!(
                f,
                "; the sync of the directory behind that unlink failed as well: {unsynced}"
            ),
            None => Ok(()),
        }
    }
}

impl std::error::Error for Unlinked {}

/// The format this build writes.
const FORMAT: &str = "5";

const UNMARKED: &str = "4";

/// The lowest and the highest format this build reads. Format 5 is format 4 plus one mark for each recorded
/// function, in the fields [`NVME_MARK`] and [`ENI_MARK`].
pub const READS: (u32, u32) = (4, 5);

const _: () = assert!(reads(FORMAT_VERSION));

const fn reads(version: u32) -> bool {
    READS.0 <= version && version <= READS.1
}

/// `read_format` accepts canonical `format=` values in [`READS`]. Its result indicates whether the format
/// includes marks.
fn read_format(value: &str) -> Option<bool> {
    let version = canonical_number::<u32>(value.as_bytes()).filter(|version| reads(*version))?;
    Some(version == READS.1)
}

fn other_version(text: &str) -> MappingsError {
    let mut values = text.lines().filter_map(|line| line.strip_prefix("format="));
    let named = match (values.next(), values.next()) {
        (Some(value), None) => canonical_number::<u32>(value.as_bytes()),
        _ => None,
    };
    match named {
        Some(record) if record >= 1 && !reads(record) => MappingsError::OtherVersion {
            record,
            build: FORMAT_VERSION,
        },
        _ => MappingsError::Version,
    }
}

pub const FORMAT_VERSION: u32 = {
    let digits = FORMAT.as_bytes();
    let mut version = 0;
    let mut at = 0;
    while at < digits.len() {
        assert!(digits[at].is_ascii_digit());
        version = version * 10 + (digits[at] - b'0') as u32;
        at += 1;
    }
    version
};

/// One `eni.next_hops` entry at the longest the encoder writes, `255.255.255.255@fe:ff:ff:ff:ff:ff`, with its `;`
/// separator. A read bounds a file's bytes and counts no entry.
const NEXT_HOP_BYTES: u64 = 34;

/// The file's byte bound: the next hops of [`MAX_PEERS`] peers at their longest, plus 1 MiB for the other fields.
pub(crate) const MAPPINGS_BYTES: u64 = MAX_PEERS as u64 * NEXT_HOP_BYTES + (1 << 20);

const HEAD: [&str; 7] = [
    "format",
    "instance",
    "boot",
    "wc.kernel",
    "wc.config_sha256",
    "wc.patch",
    "wc.modules",
];
/// Format 5 stores the controller's instance mark in `nvme.mark`.
const NVME_MARK: &str = "nvme.mark";

/// Format 5 stores the network interface's instance mark in `eni.mark`.
const ENI_MARK: &str = "eni.mark";

const NVME: [&str; 11] = [
    "nvme.volume",
    "nvme.bdf",
    "nvme.nsid",
    "nvme.sector_size",
    "nvme.capacity",
    "nvme.original_driver",
    "nvme.original_override",
    "nvme.kind",
    "nvme.serial",
    "nvme.pci",
    NVME_MARK,
];
const ENI: [&str; 17] = [
    "eni.id",
    "eni.mac",
    "eni.ipv4",
    "eni.subnet",
    "eni.cidr",
    "eni.device_number",
    "eni.network_card",
    "eni.netdev",
    "eni.bdf",
    "eni.original_driver",
    "eni.original_override",
    "eni.mtu",
    "eni.up",
    "eni.addresses",
    "eni.routes",
    "eni.next_hops",
    ENI_MARK,
];

/// Whether `bdf` is a canonical PCI address, `dddd:bb:dd.f` in lowercase
/// hexadecimal with the device below 32 and the function below 8, the one
/// spelling SPDK and sysfs agree on.
pub(super) fn canonical_bdf(bdf: &str) -> bool {
    let bytes = bdf.as_bytes();
    let hex = |range: std::ops::Range<usize>| {
        bytes[range]
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
    };
    bytes.len() == 12
        && bytes[4] == b':'
        && bytes[7] == b':'
        && bytes[10] == b'.'
        && hex(0..4)
        && hex(5..7)
        && (b'0'..=b'1').contains(&bytes[8])
        && hex(8..10)
        && (b'0'..=b'7').contains(&bytes[11])
}

/// A serial a bind records: one an operator may state, or a volume ID's
/// `vol` form, which [`serial_of`] returns unchanged.
fn recorded_serial(serial: &str) -> bool {
    is_serial(serial) || serial_of(serial).as_deref() == Some(serial)
}

/// A kernel driver name: nonempty, of alphanumerics, `_` and `-`.
fn driver_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn split(text: &str) -> Vec<String> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.split(';').map(str::to_owned).collect()
    }
}

/// One field a reader looks up: its key and the value the file gives it.
/// Every accessor of a `Field` refuses a missing value with `Format`
/// naming the key.
type Field<'t> = (&'static str, Option<&'t str>);

/// Pairs each of a section's keys with the value the file gives it.
fn fields<'t, const N: usize>(
    keys: [&'static str; N],
    values: [Option<&'t str>; N],
) -> [Field<'t>; N] {
    std::array::from_fn(|index| (keys[index], values[index]))
}

/// The field's value.
fn given((key, value): Field<'_>) -> Result<&str, MappingsError> {
    value.ok_or(MappingsError::Format(key))
}

/// The field's value as an owned string.
fn owned(field: Field<'_>) -> Result<String, MappingsError> {
    given(field).map(str::to_owned)
}

/// The field's value parsed as `T`; `Format` naming the field when it
/// does not parse.
fn parse<T: std::str::FromStr>(field: Field<'_>) -> Result<T, MappingsError> {
    given(field)?
        .parse()
        .map_err(|_| MappingsError::Format(field.0))
}

fn number<T: std::str::FromStr + ToString>(field: Field<'_>) -> Result<T, MappingsError> {
    canonical_number(given(field)?.as_bytes()).ok_or(MappingsError::Format(field.0))
}

/// The field's value when `valid` accepts it; `Format` naming the field
/// when `valid` refuses it.
fn checked(field: Field<'_>, valid: fn(&str) -> bool) -> Result<String, MappingsError> {
    Some(given(field)?)
        .filter(|value| valid(value))
        .map(str::to_owned)
        .ok_or(MappingsError::Format(field.0))
}

/// The field's value, `None` when it is empty.
fn optional(field: Field<'_>) -> Result<Option<String>, MappingsError> {
    given(field).map(|value| {
        Some(value)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    })
}

/// `mark` parses a canonical decimal instance mark for format 5 and returns `None` for format 4.
fn mark(field: Field<'_>, marked: bool) -> Result<Option<InstanceMark>, MappingsError> {
    match marked {
        true => number(field).map(|mark| Some(InstanceMark::of(mark))),
        false => Ok(None),
    }
}

impl Mappings {
    /// The proof accepts a first line `format=<n>` with `n` from 1 to `READS.1`. For `n` in [`READS`] it
    /// requires the entire file to be UTF-8 text that [`Self::parse`] accepts.
    pub(crate) const FAMILY: Family<'static> = Family {
        names: &|name| name == MAPPINGS_NAME.as_bytes(),
        bound: MAPPINGS_BYTES,
        whole: &Self::staged_whole,
    };

    fn staged_whole(_: &[u8], file: &File) -> io::Result<bool> {
        Self::staged(file).map(|staged| staged.is_some())
    }

    /// `staged` classifies a staged `mappings` file by [`FAMILY`](Self::FAMILY)'s proof. It returns `None`
    /// when the proof refuses the bytes, `Some(None)` for a first line `format=<n>` with `1 <= n < READS.0`,
    /// and `Some(Some(record))` when [`Self::parse`] accepts a file whose first line states a format in
    /// [`READS`].
    fn staged(file: &File) -> io::Result<Option<Option<Self>>> {
        let bytes = Self::read_opened(file, MAPPINGS_BYTES, |_| true)?;
        Ok(match Self::stated_format(&bytes) {
            Some(version) if reads(version) => std::str::from_utf8(&bytes)
                .ok()
                .and_then(|text| Self::parse(text).ok())
                .map(Some),
            Some(version) if (1..READS.0).contains(&version) => Some(None),
            _ => None,
        })
    }

    /// OWN-VOLUME: `staged_beside` is the owner lock's proof for a staged `mappings` file. It accepts what
    /// [`FAMILY`](Self::FAMILY)'s proof accepts, with one added condition for a staged record whose format
    /// lies in [`READS`]: the `mappings` entry of `directory` is absent, or is a witness whose volume equals
    /// the staged volume, or whose ENI equals the staged ENI when both records name only an ENI. A witness
    /// is a regular file on the directory's mount that `owner` or root owns and that neither its group nor
    /// others can write. The proof checks file type, mount, ownership, and mode on the same descriptor it uses
    /// to decode the witness. A witness volume ID must use the `vol-` form. A cut write stages the directory's
    /// own record, so the sweep keeps a complete staged record beside every other `mappings` entry.
    ///
    /// # Errors
    ///
    /// `staged_beside` returns `InvalidData` carrying [`Foreign`] when the witness names another volume or
    /// ENI. When an existing `mappings` entry fails a witness check, `staged_beside` returns `InvalidData`
    /// naming the cause. It propagates the read errors of the staged file.
    pub(super) fn staged_beside(
        directory: &HeldDirectory,
        owner: u32,
        file: &File,
    ) -> io::Result<bool> {
        use std::os::unix::fs::MetadataExt;
        let staged = match Self::staged(file)? {
            None => return Ok(false),
            Some(None) => return Ok(true),
            Some(Some(staged)) => staged,
        };
        let unread = |error: MappingsError| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the record beside it does not read: {error:?}"),
            )
        };
        let opened = match directory.regular_placed(OsStr::new(MAPPINGS_NAME), false) {
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => return Ok(true),
            Err(placed) if super::Misplaced::of(&placed).is_some() => return Err(placed),
            opened => opened.map_err(|error| unread(MappingsError::Io(error)))?,
        };
        let no_witness = |why: String| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the record beside it is no witness: {why}"),
            )
        };
        let mut refused = None;
        let bytes = Self::read_opened(&opened, MAPPINGS_BYTES, |entry| {
            let admitted = (entry.uid() == owner || entry.uid() == 0) && entry.mode() & 0o022 == 0;
            refused = (!admitted).then(|| (entry.uid(), entry.mode() & 0o7777));
            admitted
        });
        if let Some((user, mode)) = refused {
            return Err(no_witness(format!(
                "it is user {user}'s, with mode {mode:04o}, where user {owner} or root is to own it and no \
                 other user is to write it"
            )));
        }
        let (beside, _) = bytes
            .map_err(MappingsError::Io)
            .and_then(Self::decoded)
            .map_err(unread)?;
        let volume = |record: &Self| record.nvme.as_ref().map(|nvme| nvme.volume.clone());
        let interface = |record: &Self| record.eni.as_ref().map(|bound| bound.eni.id.clone());
        let cause = match (volume(&staged), volume(&beside)) {
            (Some(staged), Some(beside)) => {
                if volume_id_of(&beside).as_ref() != Some(&beside) {
                    return Err(no_witness(format!("it names no volume ID: {beside:?}")));
                }
                (staged != beside).then_some(Foreign::Volume)
            }
            (None, None) => {
                let beside = interface(&beside).unwrap_or_default();
                if !is_eni_id(&beside) {
                    return Err(no_witness(format!("it names no ENI ID: {beside:?}")));
                }
                (interface(&staged) != Some(beside)).then_some(Foreign::Eni)
            }
            _ => Some(Foreign::Controller),
        };
        match cause {
            None => Ok(true),
            Some(cause) => Err(io::Error::new(io::ErrorKind::InvalidData, cause)),
        }
    }

    /// `stated_format` returns `n` when the first line of `bytes` is `format=<n>` and ends with a line feed.
    /// It accepts `n` as `0` or as ASCII digits without a leading zero that fit `u32`.
    pub(crate) fn stated_format(bytes: &[u8]) -> Option<u32> {
        let end = bytes.iter().position(|&byte| byte == b'\n')?;
        (bytes[..end].strip_prefix(b"format=")).and_then(canonical_number::<u32>)
    }

    /// `other_format` returns `Some(format)` when the record at `path` states a positive format version
    /// outside [`READS`]. The function limits the read to `MAPPINGS_BYTES` and returns `None`
    /// when the open or the read fails.
    pub fn other_format(path: &Path) -> Option<u32> {
        let bytes = Self::read_bytes(path, MAPPINGS_BYTES, |_| true).ok()?;
        Self::other_stated(&bytes)
    }

    fn other_stated(bytes: &[u8]) -> Option<u32> {
        Self::stated_format(bytes).filter(|stated| *stated != 0 && !reads(*stated))
    }

    /// The first recorded device's address: the controller's, else the ENI's.
    pub(crate) fn first_bdf(&self) -> &str {
        match (&self.nvme, &self.eni) {
            (Some(nvme), _) => &nvme.bdf,
            (None, Some(eni)) => &eni.eni.bdf,
            (None, None) => "",
        }
    }

    /// The fields in file order, every recorded section present.
    fn fields(&self) -> io::Result<Vec<(&'static str, String)>> {
        let w = &self.wc;
        let list = |items: &[String]| {
            if items
                .iter()
                .any(|item| item.is_empty() || item.contains(';'))
            {
                Err(io::Error::from(io::ErrorKind::InvalidInput))
            } else {
                Ok(items.join(";"))
            }
        };
        let modules: Vec<String> = w.modules.iter().map(WcModule::format).collect();
        let format = match self.marks == Marks::default() {
            true => UNMARKED,
            false => FORMAT,
        };
        let mut fields: Vec<(&str, String)> = HEAD
            .into_iter()
            .zip([
                format.to_owned(),
                self.instance.clone(),
                self.boot.clone(),
                w.kernel.clone(),
                w.config_sha256.clone(),
                w.patch.clone(),
                list(&modules)?,
            ])
            .collect();
        if let Some(n) = &self.nvme {
            fields.extend(NVME.into_iter().zip([
                n.volume.clone(),
                n.bdf.clone(),
                n.nsid.to_string(),
                n.sector_size.to_string(),
                n.capacity.to_string(),
                n.original_driver.clone(),
                n.original_override.clone().unwrap_or_default(),
                n.kind.name().to_owned(),
                n.serial.clone(),
                format_pci(n.pci),
            ]));
            fields.extend(
                self.marks
                    .nvme
                    .map(|mark| (NVME_MARK, mark.number().to_string())),
            );
        }
        if let Some(binding) = &self.eni {
            let e = &binding.eni;
            let hops: Vec<String> = binding
                .next_hops
                .iter()
                .map(|(ip, mac)| format!("{ip}@{}", format_mac(mac)))
                .collect();
            fields.extend(ENI.into_iter().zip([
                e.id.clone(),
                format_mac(&e.mac),
                e.ipv4.to_string(),
                e.subnet.clone(),
                format!("{}/{}", e.cidr.0, e.cidr.1),
                e.device_number.to_string(),
                e.network_card.to_string(),
                e.netdev.clone(),
                e.bdf.clone(),
                binding.original_driver.clone(),
                binding.original_override.clone().unwrap_or_default(),
                binding.net.mtu.to_string(),
                u8::from(binding.net.up).to_string(),
                list(&binding.net.addresses)?,
                list(&binding.net.routes)?,
                list(&hops)?,
            ]));
            fields.extend(
                self.marks
                    .eni
                    .map(|mark| (ENI_MARK, mark.number().to_string())),
            );
        }
        Ok(fields)
    }

    /// Writes the file atomically, readable by its owner only.
    ///
    /// The file's mode is 0600 whatever the process's umask: the write sets
    /// it on the staging file ahead of its first byte. It does not read the
    /// mode back, and holds it against no change behind the write.
    ///
    /// # Errors
    ///
    /// The I/O error of the first failed step, or `InvalidInput` for a file
    /// recording no device, a value that would forge a field, a record
    /// [`Mappings::read`] would refuse or read as another, or a `path`
    /// whose last name ends in `.tmp`, in `.displaced` or in `.removing` in
    /// any ASCII case, the suffixes of a staging name, of a displaced name
    /// and of a removal's name. A
    /// failure before the rename leaves `path` unchanged.
    /// The write stages the bytes in an unnamed file of `path`'s directory
    /// and links that file at the staging name `path` plus `.tmp` once it
    /// is synced. If the file system rejects
    /// `O_TMPFILE`, the write fails with an error identifying `O_TMPFILE`
    /// as the cause. On failure after the link, cleanup unlinks the
    /// staging name if a second lookup still finds the write's file there.
    /// If another entry takes the staging name between the lookup and the
    /// unlink, cleanup removes that entry. A failed directory open or sync
    /// after the rename leaves the new file in place and visible, its
    /// durability unconfirmed.
    ///
    /// Between its steps the write compares two names with the file it
    /// wrote. Where the temporary file's name links another file ahead of
    /// the rename, the write returns `InvalidData`, and `path` and that
    /// file stay. Where `path` links another file than the one written
    /// behind the rename, the write runs the directory sync and returns an
    /// error of kind `Other`.
    pub fn write(&self, path: &Path) -> io::Result<()> {
        check_record_name(HeldDirectory::split(path)?.1)?;
        Self::write_bytes(path, self.encoded()?.as_bytes())
    }

    /// `write_in` replaces the entry `name` in the directory `directory` holds, even when that directory's path
    /// names another directory during the call.
    ///
    /// # Errors
    ///
    /// `write_in` returns `InvalidInput` for a record [`write`](Self::write) refuses, and the errors of
    /// [`write_bytes_in`](Self::write_bytes_in).
    pub(crate) fn write_in(&self, directory: &HeldDirectory, name: &OsStr) -> io::Result<()> {
        check_record_name(name)?;
        Self::write_bytes_in(directory, name, self.encoded()?.as_bytes())
    }

    /// # Errors
    ///
    /// `encoded` returns `InvalidInput` for a record with no device, a field value containing a line feed or
    /// `=`, a text longer than `MAPPINGS_BYTES`, and a text that `Self::parse` rejects or parses as a different
    /// record.
    fn encoded(&self) -> io::Result<String> {
        if self.nvme.is_none() && self.eni.is_none() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut text = String::new();
        for (key, value) in self.fields()? {
            if value.contains(['\n', '=']) {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            text.extend([key, "=", &value, "\n"]);
        }
        if text.len() as u64 > MAPPINGS_BYTES {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        // The record must read back as itself, so no device moves under a
        // record its reader refuses or reads as another.
        if !matches!(Self::parse(&text), Ok(read) if read == *self) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(text)
    }

    /// `read_bytes` reads the regular file at `path` in full when `accept` admits the opened file's metadata.
    /// `read_bytes` returns `ELOOP` when the final component of `path` is a symbolic link.
    ///
    /// # Errors
    ///
    /// `read_bytes` propagates open errors, including `NotFound` for an absent file.
    /// `read_bytes` reports a post-open `fstat` failure with `NotFound` as `Other`, retaining the operation,
    /// path, and OS error as the cause.
    /// It returns
    /// `InvalidData` for directories, special files, metadata `accept` refuses, or files longer than `bound` bytes,
    /// checked against the opened file's length before the read and against the bytes read after it.
    pub(crate) fn read_bytes(
        path: &Path,
        bound: u64,
        accept: impl FnOnce(&fs::Metadata) -> bool,
    ) -> io::Result<Vec<u8>> {
        let file = HeldDirectory::regular_at(path, false)?;
        Self::read_through(Opened::Named(path.as_os_str()), &file, bound, accept)
    }

    /// When `accept` admits the metadata, the read starts at `file`'s current offset.
    ///
    /// # Errors
    ///
    /// The metadata and read errors, and `InvalidData` as [`read_bytes`](Self::read_bytes) returns it for the file
    /// it opened.
    pub(crate) fn read_opened(
        file: &File,
        bound: u64,
        accept: impl FnOnce(&fs::Metadata) -> bool,
    ) -> io::Result<Vec<u8>> {
        Self::read_through(Opened::Descriptor(file), file, bound, accept)
    }

    fn read_through(
        opened: Opened<'_>,
        file: &File,
        bound: u64,
        accept: impl FnOnce(&fs::Metadata) -> bool,
    ) -> io::Result<Vec<u8>> {
        let meta = opened.read("fstat", || file.metadata())?;
        if !meta.is_file() || !accept(&meta) || meta.len() > bound {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
        opened.read("read", || {
            file.take(bound.saturating_add(1)).read_to_end(&mut bytes)
        })?;
        let read = bytes.len() as u64;
        if read > bound || read < meta.len() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(bytes)
    }

    pub(crate) fn write_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
        Self::write_kept(path, bytes).map(drop)
    }

    /// Replaces the file at `path` with `bytes` as [`write_bytes`](Self::write_bytes) does and returns the written
    /// file, open for writing. The handle names the file this call wrote even after another writer renames a file
    /// over `path`, which a later open of `path` would follow.
    ///
    /// # Errors
    ///
    /// If [`check_record_name`] rejects the name, `write_kept` returns `InvalidInput`.
    /// Beside the errors of its steps, the write refuses with an error that carries [`Unconfirmed::Staging`]
    /// where the staging name links another file ahead of the rename, and one that carries
    /// [`Unconfirmed::Installed`] where the record's name links another file behind it. The second refusal follows
    /// the rename. After the rename succeeds, `write_kept` checks the record's name once. A confirmation error
    /// takes precedence even if the subsequent directory sync also fails.
    pub(crate) fn write_kept(path: &Path, bytes: &[u8]) -> io::Result<File> {
        let (parent, name) = HeldDirectory::split(path)?;
        check_record_name(name)?;
        let directory = HeldDirectory::open(parent)?;
        Self::cleared(&directory, name, parent)?;
        Self::kept_in(directory, name, bytes, false, None)
    }

    fn cleared(
        directory: &HeldDirectory,
        name: &OsStr,
        shown: &Path,
    ) -> io::Result<Option<KeptStaging>> {
        let mut staging = name.to_owned();
        staging.push(STAGING_SUFFIX);
        match directory.link_metadata(&staging) {
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => return Ok(None),
            _ => {}
        }
        let judged = filesystem_user()
            .and_then(|user| Ok((user, super::lock::overflow_uid()?)))
            .map_err(Keeping::Unexamined)
            .and_then(|users| {
                let listed = directory
                    .names_where(|listed| listed == staging.as_bytes())
                    .map_err(Keeping::Unexamined)?;
                if listed.is_empty() {
                    return Err(Keeping::Spelling);
                }
                let (pinned, meta) = pinned_own(directory, &staging, users)?;
                if meta.len() > 0 {
                    return Err(Keeping::Bytes(meta.len()));
                }
                #[cfg(test)]
                if let Some(act) = SAMPLED.take() {
                    act();
                }
                let held = super::held_directory::reopened(&staging, &pinned, false)
                    .or_else(|_| super::held_directory::reopened_write_only(&staging, &pinned))
                    .map_err(Keeping::Unopened)?;
                match held.try_lock() {
                    Ok(()) => {}
                    Err(fs::TryLockError::WouldBlock) => return Err(Keeping::Live),
                    Err(fs::TryLockError::Error(error)) => return Err(Keeping::Unexamined(error)),
                }
                // A writer that held the lock at the first read can have written and let go since, so the
                // cleanup rereads the length on the locked descriptor.
                let locked = held.metadata().map_err(Keeping::Unexamined)?;
                if locked.len() > 0 {
                    return Err(Keeping::Bytes(locked.len()));
                }
                unlinked(directory, &staging, &pinned).map(|()| users.0)
            });
        let shown = shown.display();
        match judged {
            Ok(user) => Ok(Some(KeptStaging(Kept::Removed(staging, user, 0)))),
            Err(Keeping::Unopened(absent) | Keeping::Unlinked(absent))
                if absent.kind() == io::ErrorKind::NotFound =>
            {
                Ok(None)
            }
            Err(
                Keeping::Unopened(error) | Keeping::Unexamined(error) | Keeping::Unlinked(error),
            ) => {
                let text = format!(
                    "the entry at the staging name {staging:?} in {shown} could not be judged, and the write \
                     made no step: {error}"
                );
                Err(io::Error::new(error.kind(), text))
            }
            Err(cause) => Err(Precondition::error(
                format!(
                    "the staging name {staging:?} in {shown} holds an entry this write did not make: {cause}; \
                     the write leaves that entry and the record as they stand"
                ),
                io::Error::from_raw_os_error(libc::EEXIST),
            )),
        }
    }

    /// `write_private` runs the steps of [`write_kept`](Self::write_kept), which set the unnamed staging file's
    /// mode to 0600 ahead of the write, and reads the mode back on the same descriptor. The file it publishes read
    /// mode 0600 at that look, and the write holds the mode against no change behind it.
    ///
    /// # Errors
    ///
    /// Beside the errors of [`write_kept`](Self::write_kept), the change of mode's among them, the error of the
    /// read behind that change, and `PermissionDenied` where the mode does not read back as 0600, as on a file
    /// system that takes no mode. Each leaves the record's name as it stood, with nothing staged.
    #[cfg(test)]
    pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<File> {
        let (parent, name) = HeldDirectory::split(path)?;
        check_record_name(name)?;
        Self::kept_in(HeldDirectory::open(parent)?, name, bytes, true, None)
    }

    /// Replaces the entry `name` of the held directory `directory` with `bytes` as
    /// [`write_private`](Self::write_private) does, for a caller that replaces the file it read under that
    /// name, `read`, as one whose bytes are a conversion of what it read. The write replaces that file and no
    /// other (REPLACES-READ): a file that another writer put under the name behind the read stands there when
    /// the write returns, with its inode and its bytes, and the write refuses.
    ///
    /// The write takes the steps of `write_private` through the staging file's link and the look at the
    /// staging name. Then, in the directory it holds:
    ///
    /// 1. It looks at the record's name. Where the name links another file than `read`, or none, it refuses
    ///    with nothing renamed.
    /// 2. It moves its file from the staging name to the record's displaced name, the record's name with
    ///    [`DISPLACED_SUFFIX`] behind it, by a rename that replaces no entry (`RecordStep::Rename`). An entry
    ///    that stands at the displaced name refuses the write.
    /// 3. It exchanges the displaced name with the record's name in one call (`RecordStep::Exchange`). The
    ///    record's name then links the written file, and the entry that stood there stands at the displaced
    ///    name, which no staging sweep reads.
    /// 4. The write probes the displaced name for `read` and the record's name for the written file
    ///    (`RecordStep::Probe`). If both probes match, the write unlinks the entry at the displaced name
    ///    (`RecordStep::Unlink`), checks whether the record's name still links the written file, and syncs the
    ///    directory. If a probe finds another file or fails, the write exchanges the two names a second time,
    ///    unlinks the displaced name if it links the written file, and refuses. If the record's name links no
    ///    entry at the second exchange, the write renames the displaced entry to the record's name with
    ///    `RENAME_NOREPLACE`.
    ///
    /// The move of step 2 renames the write's own file, and nothing of or over the record's name. Where the
    /// directory's file system or the kernel refuses the exchange, the write renames nothing of or over the
    /// record's name, unlinks its own file and refuses: it has no publication but the exchange.
    ///
    /// What a crash leaves at the record's name, at the staging name and at the displaced name, with `W` the
    /// written file, `R` the file read and `X` another file that took the record's name:
    ///
    /// | A crash | Record | Staging | Displaced |
    /// | --- | --- | --- | --- |
    /// | ahead of the link | `R` | none | none |
    /// | behind the link, ahead of the move | `R` | `W` | none |
    /// | behind the move, ahead of the exchange | `R` | none | `W` |
    /// | behind the exchange, ahead of the look or of the unlink of `R` | `W` | none | `R` |
    /// | behind the look at `X`, ahead of the swap back | `W` | none | `X` |
    /// | behind the swap back, ahead of the unlink of `W` | `X` | none | `W` |
    /// | behind either unlink, ahead of the directory sync | `W`, or `X` | none | none |
    /// | behind the directory sync | `W` | none | none |
    ///
    /// No rename of the write is synced by itself, so a power cut ahead of the directory sync can leave any
    /// earlier row; a write that refuses makes no directory sync, so behind its return a power cut can leave
    /// any row that stood ahead of the refusal. Behind a crash the owner's next staging sweep removes a whole
    /// file at the staging name. While an entry occupies the displaced name, each conversion stops at step 2.
    /// The entry is the conversion's own file (the
    /// third and the sixth row), the file read (the fourth), or, in the fifth row alone, a file another party
    /// put at the record's name: there the record's name links the written file, and that party's file is
    /// kept at the displaced name and is not lost.
    ///
    /// The probes of step 4 and the unlink are separate calls. The write unlinks an entry that takes the
    /// displaced name between the probes and the unlink. If an entry takes the record's name between the probes
    /// and the unlink, the write returns [`Unconfirmed::Installed`]. The second exchange swaps the two entries
    /// present at the call. If the record's name links a different file at the second exchange, the write moves
    /// that file to the displaced name and returns `NotFound`. The displaced name is the record's name with ten bytes
    /// behind it: where the directory cannot hold a name of that length, the move fails with the file
    /// system's error and nothing is renamed at the record's name.
    ///
    /// # Errors
    ///
    /// Beside the errors of [`write_private`](Self::write_private):
    ///
    /// - An error of kind `NotFound` where the record's name links another file than `read`, or none: at the
    ///   look of step 1, with nothing renamed; at the exchange, where the name links nothing; or at the look of
    ///   step 4, behind the swap back. The record's name links what it linked. The error carries
    ///   [`Unconfirmed::Displaced`] where nothing of the write is left in the directory: it unlinked its own
    ///   file, or found the name that file stood at linking it no longer. It carries
    ///   [`Unconfirmed::DisplacedUncleared`], with the kind of the failure, where the look at that name or the
    ///   unlink failed: the write's file may then stand, at the staging name behind step 1 and at the
    ///   displaced name behind steps 3 and 4. The sweep of the watermark log's next open keeps a staged file
    ///   that holds marks beside an absent log, over which that open is refused.
    /// - `AlreadyExists`, with a text that names the displaced name and [`DisplacedTaken`] under it, where an
    ///   entry stands there at step 2. Nothing is changed, and the write's file is unlinked at the staging
    ///   name.
    /// - The exchange's own error, with a text that names the flags where it is `EINVAL` or `ENOSYS`, and the
    ///   error of the look of step 4. The record's name links what it linked, and the write's file is unlinked
    ///   at the displaced name.
    /// - Behind each of those two, a cleanup that fails leaves the write's file where it stands and does not
    ///   change the error.
    /// - The error of a swap back that failed, with a text: the record's name may link the written file, and
    ///   the entry it displaced may stand at the displaced name.
    /// - An error of kind `NotFound` with a text and no cause that [`Unconfirmed::of`] reads, where the swap
    ///   back found a file other than the written file at the record's name: that file stands at the displaced
    ///   name, and the entry the exchange displaced stands at the record's name. The
    ///   text carries [`Unconfirmed::Displaced`] under it, which [`Unconfirmed::under`] reads.
    /// - The error of the unlink of step 4, other than `NotFound`, with a text: the record's name links the
    ///   written file, and the file read stands at the displaced name.
    /// - An error of kind `NotFound` that carries [`Unconfirmed::Absent`] where the look at the record's name
    ///   behind the publication finds no entry. A directory sync that failed returns ahead of it.
    pub(crate) fn write_kept_over(
        directory: &HeldDirectory,
        name: &OsStr,
        bytes: &[u8],
        read: &File,
    ) -> io::Result<File> {
        Self::kept_in(directory, name, bytes, true, Some(read))
    }

    pub(crate) fn kept_in(
        directory: impl std::borrow::Borrow<HeldDirectory>,
        name: &OsStr,
        bytes: &[u8],
        private: bool,
        read: Option<&File>,
    ) -> io::Result<File> {
        let file = Self::installed_in(
            directory.borrow(),
            name,
            bytes,
            private,
            read,
            &mut RecordStep::Create,
        )?;
        // Behind the publication of a write with a file read, a record's name that links nothing is a lost
        // record, and the look's `NotFound` carries that cause.
        let installed = match read {
            Some(_) => Self::installed(directory.borrow(), name, &file),
            None => directory.borrow().links(name, &file),
        };
        Self::settled(directory, installed)?;
        Ok(file)
    }

    pub(super) fn settled(
        directory: impl std::borrow::Borrow<HeldDirectory>,
        installed: io::Result<bool>,
    ) -> io::Result<()> {
        // A directory passed by value closes when this closure returns, ahead of the directory's sync.
        let opened = step(RecordStep::DirectoryOpen, move || {
            directory.borrow().readable()
        });
        let ran = opened.is_ok();
        let absent = Some(Unconfirmed::Absent);
        let unsynced: fn(io::Error, bool) -> io::Error = match &installed {
            Err(looked) if Unconfirmed::of(looked) != absent => Unlooked::error,
            _ => Unsynced::error,
        };
        let synced = Self::synced(opened).map_err(|failed| unsynced(failed, ran));
        Self::confirmed(installed, synced)
    }

    /// The write of [`write_kept`](Self::write_kept) for a caller that needs the written file behind an error
    /// that follows the rename: the steps of [`kept`](Self::kept) in `kept`'s order, with the written file
    /// returned beside the answer of [`confirmed`](Self::confirmed). `kept` is the one composition of these steps
    /// for a path that a shipped build holds. This second one stands because `kept` drops the file where
    /// `confirmed` refuses, and the measurement cell's seal hands that file to its removal of a record that its
    /// failed publication installed: the removal takes an entry only while the record's name holds that file.
    ///
    /// # Errors
    ///
    /// The outer error is an error of `write_kept` ahead of a completed rename: this call obtained no
    /// successful rename, and it returns no file. The inner result is the answer of `confirmed` behind the
    /// rename. A look at the record's name that read another file than the returned one gives the error that
    /// carries [`Unconfirmed::Installed`], whether or not the directory's open or sync failed as well.
    /// Otherwise a failed open or sync of the directory gives the error that carries [`Unsynced`], and
    /// [`Unlooked`] where the look failed too. Where the look failed and the sync passed, the inner result is
    /// the look's own error, `NotFound` for an absent name included, which carries neither cause. The look says
    /// what it read at the record's name at that moment, and not what the name holds when the call returns.
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn write_kept_answered(
        path: &Path,
        bytes: &[u8],
        told: &mut dyn FnMut(String),
    ) -> io::Result<(File, io::Result<()>)> {
        let (parent, name) = HeldDirectory::split(path)?;
        check_record_name(name)?;
        let directory = HeldDirectory::open(parent)?;
        let removed = Self::cleared(&directory, name, parent)?;
        let written = Self::installed_in(
            &directory,
            name,
            bytes,
            false,
            None,
            &mut RecordStep::Create,
        )
        .map(|file| {
            let installed = directory.links(name, &file);
            (file, Self::settled(directory, installed))
        });
        if let Some(removed) = removed {
            told(removed.located(parent, "").to_string());
        }
        written
    }

    /// Replaces the entry `name` of `directory` with `bytes` through the steps of
    /// [`write_bytes`](Self::write_bytes), with the refusals of [`write_kept`](Self::write_kept): the staging
    /// file, the rename and the sync all act in the held directory, whatever directory its path names by then.
    pub(crate) fn write_bytes_in(
        directory: &HeldDirectory,
        name: &OsStr,
        bytes: &[u8],
    ) -> io::Result<()> {
        Self::written_in(directory, name, bytes, false, &mut RecordStep::Create)
    }

    pub(crate) fn write_private_in(
        directory: &HeldDirectory,
        name: &OsStr,
        bytes: &[u8],
    ) -> io::Result<()> {
        Self::written_in(directory, name, bytes, true, &mut RecordStep::Create)
    }

    pub(crate) fn write_private_reached(
        directory: &HeldDirectory,
        name: &OsStr,
        bytes: &[u8],
        reached: &mut RecordStep,
    ) -> io::Result<()> {
        Self::written_in(directory, name, bytes, true, reached)
    }

    fn written_in(
        directory: &HeldDirectory,
        name: &OsStr,
        bytes: &[u8],
        private: bool,
        reached: &mut RecordStep,
    ) -> io::Result<()> {
        let file = Self::installed_in(directory, name, bytes, private, None, reached)?;
        let installed = directory.links(name, &file);
        if !matches!(installed, Ok(false)) {
            *reached = RecordStep::DirectorySync;
        }
        Self::confirmed(installed, Self::sync_in(directory))
    }

    /// `installed_in` syncs `file` before linking it, so the staging link it creates exposes the complete write
    /// even after a crash. If another entry takes the staging name after the identity check, the rename installs
    /// that entry at `name`.
    ///
    /// The staging file's mode is set to `0o600` on its unnamed descriptor, ahead of the write and the link,
    /// whatever the process's umask took from the mode its create asked for, so the installed record's mode is
    /// `0o600` under any umask. With `private`, the mode is read back on that descriptor as well: the installed
    /// record read mode `0o600` at that look. The write holds the mode against no change behind it.
    ///
    /// With `read`, the file the caller read at `name`, the write is published by the exchange of
    /// [`write_kept_over`](Self::write_kept_over) and by no rename over the record's name: the look at `name`,
    /// the move of the staging file to the displaced name, the exchange, and the look at the entry it
    /// displaced.
    ///
    /// # Errors
    ///
    /// `installed_in` returns `InvalidInput` ahead of its first step for a `name` that [`HeldDirectory::admits`] or
    /// [`check_record_name`] refuses. It returns the error of the change of mode, and with `private` that of the
    /// read behind it and `PermissionDenied` where the mode does not read back as `0o600`, each with nothing staged
    /// and no rename made. With `read`, it returns the errors of [`write_kept_over`](Self::write_kept_over)'s
    /// publication: one that carries [`Unconfirmed::Displaced`] where `name` links another file than `read` or
    /// none, with `name` linking what it linked and nothing of the write left, and one that carries
    /// [`Unconfirmed::DisplacedUncleared`] where the cleanup behind that refusal failed, with the write's file
    /// left where it stands.
    fn installed_in(
        directory: &HeldDirectory,
        name: &OsStr,
        bytes: &[u8],
        private: bool,
        read: Option<&File>,
        reached: &mut RecordStep,
    ) -> io::Result<File> {
        let rename = HeldDirectory::rename;
        let file = Self::published_in(directory, name, bytes, private, read, rename, reached)?;
        file.unlock()?;
        Ok(file)
    }

    /// The steps of [`installed_in`](Self::installed_in) with `publication` as the rename, for the replacing
    /// and the create-only form of the record write. A failure ahead of a completed rename, a create-only
    /// rename's refusal of a taken name among them, leaves the record's name as it stood and unlinks the
    /// staging file where the staging name still links it ([`unstaged`](Self::unstaged)).
    ///
    /// With `read`, the write is of the exchanging form and `publication` does not run. The arm that holds
    /// `read` looks at the record's name and moves the staging file to the displaced name
    /// ([`moved`](Self::moved)). [`exchanged`](Self::exchanged) then exchanges the displaced name with the
    /// record's name, then probes the displaced name for `read` and the record's name for the written file. The look stays in this arm and the exchange
    /// follows it there, so the exchange is reached with a file read alone, and `publication` keeps its type
    /// for the two forms that rename.
    ///
    /// A cleanup that fails changes one refusal alone ([`refused`](Self::refused)):
    /// [`Unconfirmed::Displaced`] becomes [`Unconfirmed::DisplacedUncleared`] with the kind of the cleanup's
    /// failure, and every other error returns as it is, with the write's file left where it stands.
    pub(super) fn published_in(
        directory: &HeldDirectory,
        name: &OsStr,
        bytes: &[u8],
        private: bool,
        read: Option<&File>,
        publication: Publication,
        reached: &mut RecordStep,
    ) -> io::Result<File> {
        let staged = (name, STAGING_SUFFIX);
        let (staging, file) = Self::staged_in(directory, staged, bytes, private, reached)?;
        *reached = RecordStep::Rename;
        let renamed = match read {
            None => step(RecordStep::Rename, || {
                publication(directory, &staging, name)
            }),
            Some(read) => match Self::moved(directory, &staging, name, read) {
                Ok(displaced) => {
                    return Self::exchanged(directory, (&displaced, name), read, file);
                }
                Err(error) => Err(error),
            },
        };
        if let Err(error) = renamed {
            return Err(Self::refused(directory, &staging, &file, error));
        }
        Ok(file)
    }

    /// `renewed_in` syncs the directory after exchanging the entry at `name`. A file system can report a failed
    /// directory writeback once and leave the entry clean, and the exchange makes the entry dirty for the sync.
    /// `bytes` and `read`, the file at `name`, must hold the same record: a crash leaves either file at `name`.
    pub(crate) fn renewed_in(
        directory: &HeldDirectory,
        (name, suffix): (&OsStr, &str),
        bytes: &[u8],
        read: &File,
    ) -> io::Result<File> {
        let (staging, file) = Self::staged_in(
            directory,
            (name, suffix),
            bytes,
            true,
            &mut RecordStep::Create,
        )?;
        let file = Self::exchanged(directory, (&staging, name), read, file)?;
        file.unlock()?;
        Self::settled(directory, Self::installed(directory, name, &file))?;
        Ok(file)
    }

    fn installed(directory: &HeldDirectory, name: &OsStr, file: &File) -> io::Result<bool> {
        match directory.links(name, file) {
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => {
                Err(Unconfirmed::Absent.error())
            }
            installed => installed,
        }
    }

    fn staged_in(
        directory: &HeldDirectory,
        (name, suffix): (&OsStr, &str),
        bytes: &[u8],
        private: bool,
        reached: &mut RecordStep,
    ) -> io::Result<(OsString, File)> {
        *reached = RecordStep::Create;
        HeldDirectory::admits(name)?;
        check_record_name(name)?;
        let mut staging = name.to_owned();
        staging.push(suffix);
        let file = step(RecordStep::Create, || directory.unnamed()).map_err(unnamed_refused)?;
        file.try_lock()?;
        // The create's mode passes through the process's umask, so `fchmod` sets 0600 under any umask, for every
        // form, ahead of the write and with nothing linked. With `private`, the mode is read back from the same
        // descriptor as well: a change that did not take refuses here.
        #[cfg(not(test))]
        let kept = false;
        #[cfg(test)]
        let kept = private && MODE_KEPT.take();
        if !kept {
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        if private {
            use std::os::unix::fs::MetadataExt;
            if file.metadata()?.mode() & 0o7777 != 0o600 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "the staging file's mode does not read back as its owner's alone",
                ));
            }
        }
        *reached = RecordStep::Write;
        StepWriter(&file).write_all(bytes)?;
        *reached = RecordStep::FileSync;
        step(RecordStep::FileSync, || file.sync_all())?;
        *reached = RecordStep::Link;
        Self::linked(directory, &staging, &file)?;
        #[cfg(test)]
        if let Some(act) = LINKED.take() {
            act();
        }
        let error = match directory.links(&staging, &file) {
            Ok(true) => return Ok((staging, file)),
            Ok(false) => Unconfirmed::Staging.error(),
            Err(error) => error,
        };
        Err(Self::refused(directory, &staging, &file, error))
    }

    /// The first half of the publication of a write with `read`, the file its caller read at `name`: the look
    /// at the record's name and, where the name links `read`, the move of the write's file from `staging` to the
    /// record's displaced name, which is returned. The move is a rename of the write's own file that replaces
    /// no entry; it renames nothing at the record's name.
    ///
    /// # Errors
    ///
    /// [`Unconfirmed::Displaced`] where `name` links another file than `read` or none, and the look's own
    /// error, each with nothing renamed. `AlreadyExists`, with a text that names the displaced name and
    /// [`DisplacedTaken`] under it, where an
    /// entry stands there: the move leaves it as it stood. The move's own error otherwise, with a text that
    /// names the flag where it is `EINVAL` or `ENOSYS`. Behind each the write's file stands at `staging`.
    fn moved(
        directory: &HeldDirectory,
        staging: &OsStr,
        name: &OsStr,
        read: &File,
    ) -> io::Result<OsString> {
        match directory.links(name, read) {
            Ok(true) => {}
            Ok(false) => return Err(Unconfirmed::Displaced.error()),
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => {
                return Err(Unconfirmed::Displaced.error());
            }
            Err(error) => return Err(error),
        }
        let mut displaced = name.to_owned();
        displaced.push(DISPLACED_SUFFIX);
        let moved = step(RecordStep::Rename, || {
            directory.rename_noreplace(staging, &displaced)
        });
        match moved {
            Ok(()) => Ok(displaced),
            Err(taken) if taken.kind() == io::ErrorKind::AlreadyExists => {
                Err(DisplacedTaken::refusal(&displaced, taken))
            }
            Err(error) => Err(unflagged(error)),
        }
    }

    /// The second half of the publication of a write with `read`, whose file stands at `displaced`: one call
    /// exchanges `displaced` with `name`. `exchanged` then probes `displaced` for `read` and `name` for the
    /// written file. If both probes match, `exchanged` unlinks the entry at `displaced` and returns the written
    /// file. If a probe finds another file or fails, a second exchange swaps the two names back, and
    /// [`refused`](Self::refused) unlinks `displaced` if it links the written file. If `name` links no entry at
    /// the second exchange, `exchanged` renames the entry at `displaced` to `name` with `RENAME_NOREPLACE`.
    ///
    /// `exchanged` unlinks the entry that `displaced` names at unlink time, even if `displaced` changed after
    /// the probes. The second exchange swaps the two entries present at the call.
    ///
    /// # Errors
    ///
    /// [`Unconfirmed::Displaced`] where the exchange found no entry at `name`, or displaced another file than
    /// `read`; [`Unconfirmed::DisplacedUncleared`] where the cleanup behind either failed. The exchange's own
    /// error otherwise, with a text that names the flag where it is `EINVAL` or `ENOSYS`, and the look's own
    /// error behind the swap back: behind each, `name` links what it linked. The error of a swap back that
    /// failed, and of an unlink of `read` that failed other than by `NotFound`, each with a text that says what
    /// the two names may link. `NotFound` with a text where the swap back moved a file other than the written file to
    /// `displaced`.
    fn exchanged(
        directory: &HeldDirectory,
        (displaced, name): (&OsStr, &OsStr),
        read: &File,
        file: File,
    ) -> io::Result<File> {
        let exchange = || step(RecordStep::Exchange, || directory.exchange(displaced, name));
        let installed = || match directory.links(name, &file) {
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => Ok(false),
            looked => looked,
        };
        let looked = || Ok(directory.links(displaced, read)? && installed()?);
        let error = match exchange() {
            Ok(()) => match step(RecordStep::Probe, looked) {
                Ok(true) => {
                    return match step(RecordStep::Unlink, || directory.unlink(displaced)) {
                        Err(error) if error.kind() != io::ErrorKind::NotFound => {
                            let text = format!(
                                "the record's name links the written file, and the file it replaced stands at \
                                 the displaced name {displaced:?}: its unlink failed"
                            );
                            Err(Precondition::error(text, error))
                        }
                        _ => Ok(file),
                    };
                }
                looked => {
                    let back = exchange().or_else(|failed| match failed.kind() {
                        io::ErrorKind::NotFound => directory.rename_noreplace(displaced, name),
                        _ => Err(failed),
                    });
                    back.map_err(|failed| {
                        let text = format!(
                            "the swap back of the record's name and the displaced name {displaced:?} failed: the \
                             record's name may link the written file, and the entry it displaced may stand at \
                             the displaced name"
                        );
                        Precondition::error(text, failed)
                    })?;
                    // If the swap back places a file other than `file` at the displaced name, the record's name
                    // linked that file immediately before the swap back.
                    if let Ok(false) = directory.links(displaced, &file) {
                        let text = format!(
                            "another file than the written one stood at the record's name behind the exchange: \
                             it stands at the displaced name {displaced:?}, the entry the exchange displaced \
                             stands at the record's name, and the written file stands at neither"
                        );
                        return Err(Precondition::error(text, Unconfirmed::Displaced.error()));
                    }
                    looked
                        .err()
                        .unwrap_or_else(|| Unconfirmed::Displaced.error())
                }
            },
            Err(absent)
                if absent.kind() == io::ErrorKind::NotFound
                    && directory.links(displaced, &file).is_ok_and(|own| own) =>
            {
                Unconfirmed::Displaced.error()
            }
            Err(error) => unflagged(error),
        };
        Err(Self::refused(directory, displaced, &file, error))
    }

    /// The error a write returns behind the refusal `error`, with its file at `at`: the cleanup
    /// ([`unstaged`](Self::unstaged)) runs, and a cleanup that fails changes one refusal alone,
    /// [`Unconfirmed::Displaced`], which becomes [`Unconfirmed::DisplacedUncleared`] with the kind of the
    /// cleanup's failure. Every other error returns as it is, with the write's file left where it stands.
    fn refused(directory: &HeldDirectory, at: &OsStr, file: &File, error: io::Error) -> io::Error {
        let cleared = Self::unstaged(directory, at, file);
        match (Unconfirmed::of(&error), cleared) {
            (Some(Unconfirmed::Displaced), Err(failed)) => {
                Unconfirmed::DisplacedUncleared(failed.kind()).error()
            }
            _ => error,
        }
    }

    /// The cleanup behind a refused publication: unlinks the write's file where `staging`, the name it stands
    /// at, still links `file`. That name is the staging name, or the displaced name behind the move of a write
    /// of the exchanging form.
    /// `Ok` is a confirmed cleanup, with nothing of the write staged: the unlink returned, or the staging name
    /// links nothing or another file, by the look or by an unlink that found no entry.
    ///
    /// # Errors
    ///
    /// Any other error of the look or of the unlink: the staging file may stand.
    fn unstaged(directory: &HeldDirectory, staging: &OsStr, file: &File) -> io::Result<()> {
        let absent = |error: io::Error| match error.kind() {
            io::ErrorKind::NotFound => Ok(()),
            _ => Err(error),
        };
        #[cfg(test)]
        if let Some(errno) = CLEANUP_LOOK_ERRNO.take() {
            return absent(io::Error::from_raw_os_error(errno));
        }
        match directory.links(staging, file) {
            Ok(true) => {}
            Ok(false) => return Ok(()),
            Err(error) => return absent(error),
        }
        #[cfg(test)]
        if let Some(errno) = CLEANUP_UNLINK_ERRNO.take() {
            return absent(io::Error::from_raw_os_error(errno));
        }
        directory.unlink(staging).or_else(absent)
    }

    /// A link error can follow a successful link. `linked` treats the link as made when `staging` names `file`.
    ///
    /// # Errors
    ///
    /// When a link fails and the identity check returns `Ok(false)` or an error, `linked` reports the staging name
    /// for `EEXIST`, and for `ENOENT` a missing procfs at `/proc` or a removed record directory. Where `staging`
    /// is a record's displaced name, as [`renewed_in`](Self::renewed_in) passes for a copy it links there, the
    /// `EEXIST` is the refusal over an entry at that name, with [`DisplacedTaken`] under its text. It returns
    /// other link errors unchanged.
    fn linked(directory: &HeldDirectory, staging: &OsStr, file: &File) -> io::Result<()> {
        let Err(error) = step(RecordStep::Link, || directory.link(file, staging)) else {
            return Ok(());
        };
        if directory.links(staging, file).is_ok_and(|own| own) {
            return Ok(());
        }
        let displaced = staging
            .as_encoded_bytes()
            .ends_with(DISPLACED_SUFFIX.as_bytes());
        let text = match error.raw_os_error() {
            Some(libc::EEXIST) if displaced => {
                return Err(DisplacedTaken::refusal(staging, error));
            }
            Some(libc::EEXIST) => format!(
                "the staging name {staging:?} holds an entry this write did not make; the write leaves that entry \
                 and the record as they stand"
            ),
            Some(libc::ENOENT) => format!(
                "the link at {staging:?} through /proc/thread-self/fd found no entry (ENOENT): procfs is missing at \
                 /proc, or the record's directory was removed"
            ),
            _ => return Err(error),
        };
        Err(Precondition::error(text, error))
    }

    /// The answer of a write whose rename ran: `installed` is the look at the record's name behind the rename,
    /// read as the link itself, and `synced` the directory sync that followed it. A record's name that links
    /// another file than the one written refuses ahead of the sync's own result.
    /// When `installed` fails, `confirmed` returns the `synced` error if both failed, or the `installed` error if
    /// `synced` succeeded.
    pub(super) fn confirmed(installed: io::Result<bool>, synced: io::Result<()>) -> io::Result<()> {
        match installed {
            Ok(true) => synced,
            Ok(false) => Err(Unconfirmed::Installed.error()),
            Err(looked) => synced.and(Err(looked)),
        }
    }

    /// Removes the file at `path` durably.
    ///
    /// # Errors
    ///
    /// `discard` can return a [`HeldDirectory::readable`] or sync error after the unlink succeeds.
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn discard(path: &Path) -> io::Result<()> {
        let (directory, name) = HeldDirectory::containing(path)?;
        Self::discard_in(&directory, name)
    }

    /// # Errors
    ///
    /// `discard_in` returns the unlink error, including `NotFound`, before any sync. An error from opening or
    /// syncing `directory` follows a completed unlink.
    pub(crate) fn discard_in(directory: &HeldDirectory, name: &OsStr) -> io::Result<()> {
        step(RecordStep::Unlink, || directory.unlink(name))?;
        Self::sync_in(directory)
    }

    /// REMOVES-READ: removes the entry `name` of `directory` durably where it is `read`, the file whose bytes the
    /// caller decoded. An unlink takes what its name links at the call, so one of `name` behind a look at it can
    /// take an entry that came between the two. The removal therefore looks at `name`, moves the entry to the
    /// removal's own name ([`removing`]) with no entry replaced, looks at it there and unlinks it there. An entry
    /// that is another file, or that the look or the unlink fails on, goes back to `name` with no entry replaced.
    ///
    /// The unlink takes a name as well, so the removal reads the count of links of `read` behind its look at the
    /// removal's name and once more behind the unlink. A count that is one less is taken to show that `read` lost
    /// a name there. Any other count refuses: another file took the removal's name between the look and the
    /// unlink and lost it, or a link of `read` came or went elsewhere in that span, and the count tells the two
    /// apart no further. The count does not tell a file that was renamed over the entry in that span: the rename
    /// takes the name of `read`, the unlink takes the other file, and the count is one less all the same.
    ///
    /// The comparison is of the file and not of its bytes: a change of `read` in place is removed with it. A
    /// process that ends between the move and the unlink leaves the entry at the removal's name, and
    /// [`returned_in`](Self::returned_in) moves it back.
    ///
    /// # Errors
    ///
    /// With every entry where it stood: [`Unconfirmed::Displaced`] where `name` links another file than `read` or
    /// none, `AlreadyExists` with a text that names the removal's name where an entry stands there, and the
    /// error of a look, of the move or of the unlink. Behind the move, the error of a move back that failed, with
    /// a text that names the removal's name, where the entry may stand. Behind the unlink, an error that carries
    /// [`Unlinked`] where the count of links does not show `read` to be the file that lost its name. An error
    /// from opening or syncing `directory` follows a completed unlink or a completed move back. Behind an unlink
    /// that ran the directory is synced whatever the count shows, and where the count and the sync both fail the
    /// error carries [`Unlinked`] with the sync's failure in its text.
    pub(crate) fn discard_read(
        directory: &HeldDirectory,
        name: &OsStr,
        read: &File,
    ) -> io::Result<()> {
        let shown = step(RecordStep::Unlink, || {
            Self::unlink_read(directory, name, read)
        })?;
        match (shown, Self::sync_in(directory)) {
            (Ok(()), synced) => synced,
            (Err(unshown), Ok(())) => Err(io::Error::other(unshown)),
            (Err(unshown), Err(unsynced)) => Err(io::Error::other(unshown.unsynced(&unsynced))),
        }
    }

    /// The answer of an unlink that ran is what the count of links shows of it; an error is of a removal whose
    /// unlink did not run.
    fn unlink_read(
        directory: &HeldDirectory,
        name: &OsStr,
        read: &File,
    ) -> io::Result<Result<(), Unlinked>> {
        use std::os::unix::fs::MetadataExt;
        let holds = |at: &OsStr| match directory.links(at, read) {
            Ok(true) => Ok(()),
            Err(unread) if unread.kind() != io::ErrorKind::NotFound => Err(unread),
            _ => Err(Unconfirmed::Displaced.error()),
        };
        holds(name)?;
        #[cfg(test)]
        super::replay_control::act_ahead_of("recordMove");
        let aside = removing(name);
        let moved = directory.rename_noreplace(name, &aside);
        moved.map_err(|refused| match refused.kind() {
            io::ErrorKind::AlreadyExists => removal_taken(&aside, refused),
            _ => unmoved(refused),
        })?;
        let links = || read.metadata().map(|held| held.nlink());
        let unlinked = holds(&aside).and_then(|()| links()).and_then(|ahead| {
            #[cfg(test)]
            super::replay_control::act_ahead_of("recordUnlink");
            directory.unlink(&aside).map(|()| ahead)
        });
        let ahead = match unlinked {
            Ok(ahead) => ahead,
            Err(kept) => {
                let back = directory.rename_noreplace(&aside, name);
                back.map_err(|failed| {
                    let text = format!(
                        "the move back from the removal's name {aside:?} to the record's name failed: the entry \
                         that stood at the record's name may stand at the removal's name"
                    );
                    Precondition::error(text, failed)
                })?;
                Self::sync_in(directory)?;
                return Err(kept);
            }
        };
        let name = aside;
        Ok(match links() {
            Ok(behind) if behind.checked_add(1) == Some(ahead) => Ok(()),
            behind => Err(Unlinked {
                name,
                ahead,
                behind: behind.map_err(|unread| unread.to_string()),
                unsynced: None,
            }),
        })
    }

    /// REMOVES-READ: whether a removal can set the record `name` of `directory` aside, which it can where the
    /// removal's own name links nothing. A release looks here ahead of its first act on a device, so an entry
    /// that stands at that name beside the record refuses the release with nothing restored. The entry is read
    /// for no decision: the record at `name` is the directory's record.
    ///
    /// # Errors
    ///
    /// `AlreadyExists`, with a text that names the removal's name, where an entry stands there, and the look's
    /// own error other than `NotFound`.
    pub(crate) fn removal_free(directory: &HeldDirectory, name: &OsStr) -> io::Result<()> {
        let aside = removing(name);
        match directory.link_metadata(&aside) {
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(unread) => Err(unread),
            Ok(_) => Err(removal_taken(&aside, io::ErrorKind::AlreadyExists.into())),
        }
    }

    /// REMOVES-READ: the recovery of a record that an ended removal set aside. Where an entry stands at the
    /// removal's own name of the record `name` and `name` links nothing, `returned_in` judges the entry as the
    /// record's own read does: a regular file on the directory's mount that the directory's rule of trust admits
    /// and that decodes as a record. It then moves the entry back to `name` with no entry replaced, syncs the
    /// directory and returns `true`. It returns `false` with nothing moved where no entry stands at the removal's
    /// name, and where an entry stands at `name`: the record's own read answers for `name` then, and the entry
    /// at the removal's name is read
    /// for no decision. `state_dir` is the path that a refusal of trust names the entry under.
    ///
    /// The caller holds the directory's owner lock, so no removal is under way. The move takes what stands at the
    /// removal's name at its call, and the record's own read, which follows under the same lock, judges what came
    /// to stand at `name` once more.
    ///
    /// # Errors
    ///
    /// With nothing moved: an error that carries [`Unreturned`], whose text names the removal's name, where the look
    /// at `name` fails, where the entry fails the judgment or where the move fails. Behind the move, the error of
    /// opening or syncing `directory`.
    pub(crate) fn returned_in(
        directory: &HeldDirectory,
        state_dir: &Path,
        name: &OsStr,
    ) -> io::Result<bool> {
        let absent = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
        let aside = removing(name);
        match directory.link_metadata(&aside) {
            Err(none) if absent(&none) => return Ok(false),
            _ => {}
        }
        let kept = |cause: io::Error| Unreturned::refusal(&aside, cause);
        // An entry that stands at `name` leaves `name` to the record's own read. A look at `name` that fails shows
        // neither an entry there nor none, so the acquisition ends on it: no sweep, no bind and no answer for an
        // absent record rests on a look that did not read.
        match step(RecordStep::Probe, || directory.link_metadata(name)) {
            Err(none) if absent(&none) => {}
            Ok(_) => return Ok(false),
            Err(unread) => return Err(kept(unread)),
        }
        let pin = match directory.placed(&aside) {
            Err(none) if absent(&none) => return Ok(false),
            pin => pin.map_err(kept)?,
        };
        let trusted = Trusted::of_held(directory)?;
        let judged = trusted.ruled(&state_dir.join(&aside), |rule| {
            Self::read_pinned(&aside, &pin, rule)
        });
        match judged {
            Ok(_) => {}
            Err(MappingsError::Io(unread)) => return Err(kept(unread)),
            Err(refused) => {
                let (name, told) = (aside, format!("{refused:?}"));
                let cause = None;
                let unreturned = Unreturned { name, told, cause };
                return Err(io::Error::new(io::ErrorKind::InvalidData, unreturned));
            }
        }
        match directory.rename_noreplace(&aside, name) {
            Ok(()) => Self::sync_in(directory).map(|()| true),
            Err(taken) if taken.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            Err(unmoved) => Err(kept(unmoved)),
        }
    }

    /// Removes the entry `name` of `directory` durably. An absent entry counts as removed only behind a sync of
    /// the directory, which also carries an earlier unlink that no sync followed. The sync answers for this call
    /// alone: a sync that an earlier call reported as failed stays failed.
    ///
    /// # Errors
    ///
    /// `remove_in` returns the unlink's error, other than `NotFound`, with the entry in place. It returns the
    /// error of the directory's open or sync, `NotFound` included, with the entry unlinked or absent.
    pub(crate) fn remove_in(directory: &HeldDirectory, name: &OsStr) -> io::Result<()> {
        match step(RecordStep::Unlink, || directory.unlink(name)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        Self::sync_in(directory)
    }

    /// Syncs `directory` through a readable descriptor of it, opened through the held one.
    pub(crate) fn sync_in(directory: &HeldDirectory) -> io::Result<()> {
        Self::synced(step(RecordStep::DirectoryOpen, || directory.readable()))
    }

    pub(crate) fn synced(readable: io::Result<File>) -> io::Result<()> {
        let readable = readable?;
        super::record_step::sync_directory(&readable)
    }

    /// Syncs the directory holding `path`, so a rename into it or an unlink
    /// from it is durable.
    ///
    /// # Errors
    ///
    /// The open or sync error.
    pub(crate) fn sync_directory_of(path: &Path) -> io::Result<()> {
        // `Path::parent` of a bare file name is the empty path; the current
        // directory holds the file then.
        let directory = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let directory = step(RecordStep::DirectoryOpen, || File::open(directory))?;
        super::record_step::sync_directory(&directory)
    }

    /// Reads the file at `path`, its lines in any order. A device section
    /// is present when any of its fields is, and then every one of its
    /// fields must be. `read` rejects files larger than `MAPPINGS_BYTES`
    /// before parsing.
    ///
    /// # Errors
    ///
    /// `Io` for an unreadable file or one larger than `MAPPINGS_BYTES`;
    /// `Version` for a file without this
    /// format's `format` line, whatever its other lines; `Format` naming a
    /// missing, repeated or malformed field, `eni.next_hops` as well for a
    /// well-formed next hop that breaks the rule of
    /// [`EniBinding::next_hops`], `eni.ipv4` and `eni.mac` as well for a
    /// well-formed address and MAC that break the rule of
    /// [`EniBinding::eni`], `line` or `key` for a line
    /// without `=` or with an unknown key, or `device` when no device is
    /// recorded.
    #[cfg(any(test, feature = "measure"))]
    pub fn read(path: &Path) -> Result<Self, MappingsError> {
        Self::read_regular(path)
    }

    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn read_regular(path: &Path) -> Result<Self, MappingsError> {
        Self::read_digested(path).map(|(record, _)| record)
    }

    /// [`read`](Self::read) with the SHA-256 of the bytes that read decoded, as [`decoded`](Self::decoded)
    /// returns it: a caller that takes a device from the record holds the digest of the bytes it took the
    /// device from.
    ///
    /// # Errors
    ///
    /// The errors of [`read`](Self::read).
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn read_digested(path: &Path) -> Result<(Self, String), MappingsError> {
        let bytes = Self::read_bytes(path, MAPPINGS_BYTES, |_| true).map_err(MappingsError::Io)?;
        Self::decoded(bytes)
    }

    /// `parsed` applies the parsing rules of [`read`](Self::read), including the conditions for `Version` and
    /// `Format` errors, with one exception: it takes the ENI's address, the ENI's MAC and each next hop by
    /// structure alone, under any address that parses, any six-byte MAC and any repeat of a peer address. The
    /// cell's stop reads a record's devices through it and sends to no next hop and from no ENI, and its verdict
    /// over a record's bytes is the one its start form's reader gives.
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn parsed(text: &str) -> Result<Self, MappingsError> {
        Self::parse_under(text, false)
    }

    /// `read_in` resolves `name` relative to the held directory even if its path now names a different
    /// directory.
    #[cfg(test)]
    pub(crate) fn read_in(directory: &HeldDirectory, name: &OsStr) -> Result<Self, MappingsError> {
        Self::read_in_where(directory, name, |_| true)
    }

    /// REMOVES-READ, for a read that moves nothing: pins the record `name` of `directory` by `pin`, and where
    /// `name` links nothing, the entry at the removal's own name ([`removing`]), which a removal that ended between
    /// its move and its unlink left there. That entry is the directory's record until an acquisition of the
    /// owner lock moves it back ([`returned_in`](Self::returned_in)), so a reader that went by `name` alone would
    /// take a directory that holds a record for one that holds none. A record that goes back to `name` between
    /// the two looks is pinned by a third look, at `name`. The answer holds the name that was pinned, which is
    /// the name that the caller's refusal names. An entry at the record's displaced name is pinned by no look.
    ///
    /// The entry at the removal's own name is pinned by [`HeldDirectory::placed`] for every caller, which is the
    /// pin of the recovery: a reader that moves nothing takes from that name no entry on another mount than the
    /// directory's, which the owner lock would refuse to take back.
    ///
    /// # Errors
    ///
    /// `NotFound` where neither name links an entry, and every other error of `pin`, for the name that gave it.
    pub(crate) fn pinned_or_set_aside(
        directory: &HeldDirectory,
        name: &OsStr,
        pin: fn(&HeldDirectory, &OsStr) -> io::Result<File>,
    ) -> io::Result<(OsString, File)> {
        let set_aside = |aside: &OsStr| directory.placed(aside);
        Self::at_either(name, |name| pin(directory, name), set_aside)
    }

    /// Whether a directory holds a record: an entry at the record's name `name`, or an entry at the removal's own
    /// name ([`removing`]), where a removal that ended between its move and its unlink leaves the record until an
    /// acquisition of the owner lock moves it back. `look` reads the entry at a name of the directory and
    /// follows no link. Nothing is moved, and nothing of an entry is read. An entry at the record's displaced
    /// name is no record.
    ///
    /// # Errors
    ///
    /// Every error of `look` other than `NotFound`.
    pub(crate) fn stands<T>(
        name: &OsStr,
        look: impl Fn(&OsStr) -> io::Result<T>,
    ) -> io::Result<bool> {
        match Self::at_either(name, &look, &look) {
            Ok(_) => Ok(true),
            Err(none) if none.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(unread) => Err(unread),
        }
    }

    /// The three looks of [`pinned_or_set_aside`](Self::pinned_or_set_aside) and of [`stands`](Self::stands):
    /// `at_name` at `name`, `set_aside` at the removal's own name where `name` links nothing, and `at_name` once
    /// more where that name links nothing either, for a record that went back between the first two.
    pub(crate) fn at_either<T>(
        name: &OsStr,
        at_name: impl Fn(&OsStr) -> io::Result<T>,
        set_aside: impl Fn(&OsStr) -> io::Result<T>,
    ) -> io::Result<(OsString, T)> {
        let named = |found| (name.to_owned(), found);
        let absent = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
        match at_name(name) {
            Err(none) if absent(&none) => {}
            stands => return stands.map(named),
        }
        let aside = removing(name);
        match set_aside(&aside) {
            Err(none) if absent(&none) => at_name(name).map(named),
            found => found.map(|found| (aside, found)),
        }
    }

    /// [`read_in`](Self::read_in) where `accept` admits the metadata of the file the read opened: the bytes
    /// decoded are those of the descriptor `accept` judged, whatever file the entry names by then. Where `name`
    /// links nothing, the read takes the entry at the removal's own name, where an ended removal leaves a record
    /// ([`pinned_or_set_aside`](Self::pinned_or_set_aside)).
    ///
    /// # Errors
    ///
    /// The errors of [`read_in`](Self::read_in), and `Io` of kind `InvalidData` for metadata `accept` refuses.
    pub(crate) fn read_in_where(
        directory: &HeldDirectory,
        name: &OsStr,
        accept: impl FnOnce(&fs::Metadata) -> bool,
    ) -> Result<Self, MappingsError> {
        let pinned = Self::pinned_or_set_aside(directory, name, HeldDirectory::pinned);
        let (name, pin) = pinned.map_err(MappingsError::Io)?;
        Self::read_pinned(&name, &pin, accept)
    }

    /// `ruled_in` uses the held directory's owner to construct the trust rule for `mappings`. Where `mappings`
    /// links nothing, the read takes a record that an ended removal set aside, at the removal's own name
    /// ([`pinned_or_set_aside`](Self::pinned_or_set_aside)), and a refusal of trust names the entry under the
    /// name that was pinned.
    ///
    /// # Errors
    ///
    /// `ruled_in` returns `MappingsError::Io` before opening `mappings` if `directory.metadata()` or
    /// `Trusted::read(owner)` fails.
    pub(crate) fn ruled_in(
        directory: &HeldDirectory,
        state_dir: &Path,
    ) -> Result<Self, MappingsError> {
        let trusted = Trusted::of_held(directory).map_err(MappingsError::Io)?;
        let name = OsStr::new(MAPPINGS_NAME);
        let pinned = Self::pinned_or_set_aside(directory, name, HeldDirectory::pinned);
        let (name, pin) = pinned.map_err(MappingsError::Io)?;
        trusted.ruled(&state_dir.join(&name), |rule| {
            Self::read_pinned(&name, &pin, rule)
        })
    }

    /// Each call reads `mappings` from the directory that `state_dir` identifies at open time, and where that
    /// name links nothing, a record that an ended removal set aside, as [`ruled_in`](Self::ruled_in) does.
    ///
    /// # Errors
    ///
    /// `ruled_at` returns `MappingsError::Io` wrapping `ENOTDIR` when `state_dir` resolves to a non-directory.
    pub fn ruled_at(state_dir: &Path) -> Result<Self, MappingsError> {
        let directory = HeldDirectory::open(state_dir).map_err(MappingsError::Io)?;
        Self::ruled_in(&directory, state_dir)
    }

    pub(crate) fn read_pinned(
        name: &OsStr,
        pin: &File,
        accept: impl FnOnce(&fs::Metadata) -> bool,
    ) -> Result<Self, MappingsError> {
        Self::read_digested_pinned(name, pin, accept).map(|(record, _)| record)
    }

    /// `read_digested_pinned` returns the record and the SHA-256 digest of the exact bytes it decoded.
    pub(crate) fn read_digested_pinned(
        name: &OsStr,
        pin: &File,
        accept: impl FnOnce(&fs::Metadata) -> bool,
    ) -> Result<(Self, String), MappingsError> {
        let file = reopened_regular(name, pin, false).map_err(MappingsError::Io)?;
        let bytes = Self::read_through(Opened::Named(name), &file, MAPPINGS_BYTES, accept);
        Self::decoded_held(bytes.map_err(MappingsError::Io)?)
    }

    /// [`read_bytes`](Self::read_bytes) for the entry `name` of `directory`, with the same open flags, checks,
    /// bound and errors.
    pub(crate) fn read_bytes_in(
        directory: &HeldDirectory,
        name: &OsStr,
        bound: u64,
        accept: impl FnOnce(&fs::Metadata) -> bool,
    ) -> io::Result<Vec<u8>> {
        let file = directory.regular(name, false)?;
        Self::read_through(Opened::Named(name), &file, bound, accept)
    }

    /// Decodes the bytes of one read of a record and returns, beside the record, their SHA-256 as 64 lowercase
    /// hexadecimal digits. Each read of `Mappings` that opens the record's file decodes here; `parsed` parses
    /// a text that its caller read and takes no digest. The digest is taken in this call from the bytes it
    /// decodes, every byte of them as the file held them, and no second read of the file serves it, so a
    /// record and its digest always come from one read. THE RELEASE'S RECORD rests on this pairing. A caller
    /// that wants no digest drops it.
    pub(crate) fn decoded(bytes: Vec<u8>) -> Result<(Self, String), MappingsError> {
        Self::decoded_with(bytes, |_| MappingsError::Version)
    }

    fn decoded_held(bytes: Vec<u8>) -> Result<(Self, String), MappingsError> {
        Self::decoded_with(bytes, other_version)
    }

    fn decoded_with(
        bytes: Vec<u8>,
        version: impl FnOnce(&str) -> MappingsError,
    ) -> Result<(Self, String), MappingsError> {
        let text = String::from_utf8(bytes)
            .map_err(|_| MappingsError::Io(io::ErrorKind::InvalidData.into()))?;
        match Self::parse(&text) {
            Ok(record) => Ok((record, sha256(text.as_bytes()))),
            Err(MappingsError::Version) => Err(version(&text)),
            Err(refused) => Err(refused),
        }
    }

    fn parse(text: &str) -> Result<Self, MappingsError> {
        Self::parse_under(text, true)
    }

    /// The parse of a record's text. `strict` gates the rules that hold a well-formed value to what a station
    /// can be: each next hop names one station and each hop address one MAC, the ENI's address is one it can
    /// hold in its recorded subnet and one of the addresses the record saves, the ENI's MAC names one
    /// station, and the ENI stands at another PCI address than the controller. Every read that feeds a start, a bind,
    /// a release or a write is strict.
    fn parse_under(text: &str, strict: bool) -> Result<Self, MappingsError> {
        // A file of another format can name keys outside this format, so its
        // version is checked before its keys.
        let stated = |line: &str| line.strip_prefix("format=").and_then(read_format);
        let Some(marked) = text.lines().find_map(stated) else {
            return Err(MappingsError::Version);
        };
        let mut head = [None; HEAD.len()];
        let mut nvme = [None; NVME.len()];
        let mut eni = [None; ENI.len()];
        for line in text.lines() {
            let (key, value) = line.split_once('=').ok_or(MappingsError::Format("line"))?;
            // Every `NVME` key starts with `nvme.` and every `ENI` key with
            // `eni.`, and no `HEAD` key does, so a key's prefix names the one
            // section that can hold it.
            let (keys, values): (&[&'static str], &mut [Option<&str>]) = if key.starts_with("nvme.")
            {
                (&NVME, &mut nvme)
            } else if key.starts_with("eni.") {
                (&ENI, &mut eni)
            } else {
                (&HEAD, &mut head)
            };
            let index = keys
                .iter()
                .position(|field| *field == key)
                .filter(|_| marked || ![NVME_MARK, ENI_MARK].contains(&key))
                .ok_or(MappingsError::Format("key"))?;
            if value.contains('=') || values[index].replace(value).is_some() {
                return Err(MappingsError::Format(keys[index]));
            }
        }
        let present = |values: &[Option<&str>]| values.iter().any(Option::is_some);
        let mut marks = Marks::default();
        let nvme = if present(&nvme) {
            let [
                volume,
                bdf,
                nsid,
                sector_size,
                capacity,
                original_driver,
                original_override,
                kind,
                serial,
                pci,
                instance,
            ] = fields(NVME, nvme);
            let binding = NvmeBinding {
                volume: owned(volume)?,
                bdf: checked(bdf, canonical_bdf)?,
                nsid: number(nsid)?,
                sector_size: number(sector_size)?,
                capacity: number(capacity)?,
                original_driver: checked(original_driver, driver_name)?,
                original_override: optional(original_override)?,
                kind: DeviceKind::parse(given(kind)?).ok_or(MappingsError::Format(kind.0))?,
                serial: checked(serial, recorded_serial)?,
                pci: parse_pci(given(pci)?).ok_or(MappingsError::Format(pci.0))?,
            };
            marks.nvme = mark(instance, marked)?;
            Some(binding)
        } else {
            None
        };
        let eni = if present(&eni) {
            let [
                id,
                mac,
                ipv4,
                subnet,
                cidr,
                device_number,
                network_card,
                netdev,
                bdf,
                original_driver,
                original_override,
                mtu,
                up,
                addresses,
                routes,
                next_hops,
                instance,
            ] = fields(ENI, eni);
            let cidr = parse_cidr(given(cidr)?).ok_or(MappingsError::Format(cidr.0))?;
            // The binder resolves one MAC for each hop address, a peer's own inside the subnet and the subnet's
            // router outside it, and the start's stations send to the MAC recorded for a peer's address. So a
            // second MAC for one hop address is refused here: a second entry of a peer would be dropped there
            // with no line said, and two peers behind the router would be sent to two stations.
            let mut first_mac = BTreeMap::new();
            let next_hops = split(given(next_hops)?)
                .iter()
                .map(|hop| {
                    let (ip, mac) = hop.split_once('@')?;
                    let ip: Ipv4Addr = ip.parse().ok()?;
                    let mac = parse_mac(mac)?;
                    let stands = !strict
                        || (unicast(mac)
                            && *first_mac.entry(next_hop(cidr, ip)).or_insert(mac) == mac);
                    stands.then_some((ip, mac))
                })
                .collect::<Option<Vec<_>>>()
                .ok_or(MappingsError::Format(next_hops.0))?;
            let mtu = number::<NonZeroU32>(mtu)?;
            let up = match given(up)? {
                "1" => true,
                "0" => false,
                _ => return Err(MappingsError::Format(up.0)),
            };
            let binding = EniBinding {
                eni: Eni {
                    id: owned(id)?,
                    // The start's stations send from this MAC and this address, and release finds the returned
                    // device by the MAC. A MAC that names no station or a group of them, or an address the ENI
                    // cannot hold in its subnet, stands for no one host.
                    mac: parse_mac(given(mac)?)
                        .filter(|&station| !strict || unicast(station))
                        .ok_or(MappingsError::Format(mac.0))?,
                    ipv4: Some(parse(ipv4)?)
                        .filter(|&address| !strict || valid_eni_ipv4(cidr, address))
                        .ok_or(MappingsError::Format(ipv4.0))?,
                    subnet: owned(subnet)?,
                    cidr,
                    device_number: number(device_number)?,
                    network_card: number(network_card)?,
                    netdev: owned(netdev)?,
                    bdf: checked(bdf, canonical_bdf)?,
                },
                original_driver: checked(original_driver, driver_name)?,
                original_override: optional(original_override)?,
                net: NetState {
                    mtu,
                    up,
                    addresses: split(given(addresses)?),
                    routes: split(given(routes)?),
                },
                next_hops,
            };
            // A bind publishes its record only where the device's captured addresses hold the ENI's address,
            // so a record whose saved addresses lack it, an empty list among them, is one no bind wrote.
            if strict && !binding.net.holds(binding.eni.ipv4) {
                return Err(MappingsError::Format(ipv4.0));
            }
            // A release tells the two devices of a record apart by their addresses.
            if strict
                && nvme
                    .as_ref()
                    .is_some_and(|nvme| nvme.bdf == binding.eni.bdf)
            {
                return Err(MappingsError::Format(bdf.0));
            }
            marks.eni = mark(instance, marked)?;
            Some(binding)
        } else {
            None
        };
        if nvme.is_none() && eni.is_none() {
            return Err(MappingsError::Format("device"));
        }
        let [_, instance, boot, kernel, config_sha256, patch, modules] = fields(HEAD, head);
        let modules = split(given(modules)?)
            .iter()
            .map(|module| WcModule::parse(module))
            .collect::<Option<Vec<_>>>()
            .ok_or(MappingsError::Format(modules.0))?;
        Ok(Self {
            instance: owned(instance)?,
            boot: owned(boot)?,
            wc: WcManifest {
                kernel: owned(kernel)?,
                config_sha256: owned(config_sha256)?,
                patch: owned(patch)?,
                modules,
            },
            nvme,
            eni,
            marks,
        })
    }

    /// Refuses a file written on another instance or during another boot.
    ///
    /// # Errors
    ///
    /// `Instance`, then `Boot`.
    pub fn check_current(&self, instance: &str, boot: &str) -> Result<(), MappingsError> {
        match (self.instance == instance, self.boot == boot) {
            (false, _) => Err(MappingsError::Instance),
            (true, false) => Err(MappingsError::Boot),
            (true, true) => Ok(()),
        }
    }
}
