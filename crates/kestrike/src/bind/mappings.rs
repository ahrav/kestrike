//! The inventory `kestrike-bind` writes and the owner reads: one
//! `key=value` line per field, written to a temporary file, synced and
//! renamed into place, so a reader sees either the old file or the new one.
//!
//! A record write publishes its staging file in one of two forms, and its caller chooses by what a standing
//! record means to it. The replacing form ([`Mappings::write`], [`Mappings::write_bytes`],
//! [`Mappings::write_kept`], [`Mappings::write_bytes_in`]) renames the staging file over whatever the record's
//! name links: the form of a caller that owns the record and writes its next state. The create-only form
//! (`Mappings::create_bytes`, `Mappings::create_bytes_in`, in the module `record_create` beside this one)
//! renames it only where the name links nothing
//! and refuses with the cause `Taken` where an entry stands there, which is left as it stood: the form of a
//! caller that writes a record only when it is absent and must replace no file, whoever put it there. Both
//! forms share every step but the rename (`Mappings::published_in`).
//!
//! The file's `format` field names its format, and a reader refuses a file
//! with no `format` line naming [`FORMAT`] before it reads any other key.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::Ipv4Addr;
use std::num::NonZeroU32;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::behind_open::Opened;
use super::eni::{
    Eni, NetState, format_mac, next_hop, parse_cidr, parse_mac, unicast, valid_eni_ipv4,
};
use super::held_directory::HeldDirectory;
use super::host::{STATUS_BYTES, serial_of};
use super::identity::{format_pci, parse_pci};
use super::kind::{DeviceKind, is_serial};
use super::record_step::{RecordStep, StepWriter, step};
use super::wc::{WcManifest, WcModule};
use crate::net::MAX_PEERS;

pub(crate) const MAPPINGS_NAME: &str = "mappings";

pub const KEPT_ACT: &str = "see RB-bind-volume step 3";

/// [`Mappings::write_kept`] links the synced file at the record's path plus this suffix and renames it over the
/// record. [`check_record_name`] reserves each name that ends in the suffix, in any ASCII case, for staging, so a
/// record's name differs from every record's staging name.
pub(crate) const STAGING_SUFFIX: &str = ".tmp";

/// A case-folding directory resolves every ASCII case variant of [`STAGING_SUFFIX`] to one entry, so
/// `staged_record` matches the suffix case-insensitively.
/// Inserting non-ASCII bytes within or after a matching suffix preserves the match.
/// `staged_record` drops trailing periods before the match, as a FAT-family directory does: `record.tmp.` matches.
/// A directory that equates names by a further rule can resolve another spelling to a staging entry.
pub(crate) fn staged_record(name: &[u8]) -> Option<&[u8]> {
    let mut tail = name
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, byte)| byte.is_ascii())
        .skip_while(|(_, byte)| **byte == b'.');
    let at = STAGING_SUFFIX
        .bytes()
        .rev()
        .try_fold(name.len(), |_, expected| {
            let (at, byte) = tail.next()?;
            byte.eq_ignore_ascii_case(&expected).then_some(at)
        })?;
    Some(&name[..at])
}

/// `check_record_name` reserves names recognized by [`staged_record`] for staging entries.
///
/// # Errors
///
/// For a staging name, `check_record_name` returns `InvalidInput` with a message identifying `name` and
/// [`STAGING_SUFFIX`].
pub(crate) fn check_record_name(name: &OsStr) -> io::Result<()> {
    if staged_record(name.as_bytes()).is_none() {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        format!(
            "the record name {name:?} ends in {STAGING_SUFFIX:?}, the staging suffix in any ASCII case, which is \
             reserved for staging files"
        ),
    ))
}

/// `canonical_number` accepts `b"0"` or a sequence of ASCII digits starting with `1`–`9`, provided `T::from_str`
/// accepts the spelling.
pub(crate) fn canonical_number<T: std::str::FromStr + ToString>(digits: &[u8]) -> Option<T> {
    let number: T = std::str::from_utf8(digits).ok()?.parse().ok()?;
    let spelled = digits.first().is_some_and(u8::is_ascii_digit);
    (spelled && number.to_string().as_bytes() == digits).then_some(number)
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
    let folded = record.to_ascii_lowercase();
    families.iter().find_map(
        |family| match ((family.names)(record), (family.names)(&folded)) {
            (true, _) => Some((record, family, true)),
            (false, true) => Some((record, family, false)),
            (false, false) => None,
        },
    )
}

/// `removed_staging` pins `name` once with `O_PATH | O_NOFOLLOW` and attempts to unlink `name` when the pinned
/// entry is a regular file of `owner` with one link and at most `family.bound` bytes, is empty or, read through a
/// read-only open of the pinned file's `/proc/thread-self/fd` path, passes `family.whole`, and `name` still links
/// it. `removed_staging` opens the pinned file for reading only after confirming its regular-file type, owner,
/// single link, and size in `1..=family.bound`. It retains a file whose UID equals `overflow`.
/// `removed_staging` also retains a file when `family.whole` returns an error carrying [`OtherVolume`]. After a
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
        let proved =
            (family.whole)(record, &file).map_err(|error| match OtherVolume::of(&error) {
                true => Keeping::Volume,
                false => Keeping::Unexamined(error),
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
    let pinned = directory
        .entry(name, libc::O_PATH | libc::O_NOFOLLOW, 0)
        .map_err(Keeping::Unopened)?;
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
    Volume,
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
    /// entry, the display reads `removed the staging entry "<name>" in <directory>: <proof>`.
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
            Self::Volume => {
                f.write_str("a whole record of another volume than the record beside it")
            }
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
        let (directory, act) = (self.directory.display(), self.act);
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
    /// the same MAC.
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
    /// The file was written on another instance.
    Instance,
    /// The file was written during another boot.
    Boot,
}

/// The cause a record write carries when the entry it checked is another file than the one it wrote, or than the
/// one its caller read. The write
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
    /// Ahead of the rename the record's name linked another file than the one the caller read there, or none.
    /// The write made no rename and nothing of it is staged: it unlinked its staging file, or found the staging
    /// name linking nothing or another file than its own. The entry at the record's name stands as it stood.
    /// Only [`Mappings::write_kept_over`] returns it, in an error of kind `NotFound`.
    Displaced,
    /// The refusal of [`Displaced`](Self::Displaced) with its cleanup unconfirmed: the look at the staging name,
    /// or the unlink of the staging file, failed with the kind this carries. The write made no rename and the
    /// entry at the record's name stands as it stood, and the write's staging file may stand under the staging
    /// name. A staged watermark that holds marks beside an absent log is kept by the sweep of the log's next
    /// open, which is refused over it. Only [`Mappings::write_kept_over`] returns it, in an error of kind
    /// `NotFound`.
    DisplacedUncleared(io::ErrorKind),
}

impl Unconfirmed {
    /// The cause `error` carries, if a record write built it.
    pub(crate) fn of(error: &io::Error) -> Option<Self> {
        error.get_ref()?.downcast_ref::<Self>().copied()
    }

    fn error(self) -> io::Error {
        let kind = match self {
            Self::Staging => io::ErrorKind::InvalidData,
            Self::Installed => io::ErrorKind::Other,
            Self::Displaced | Self::DisplacedUncleared(_) => io::ErrorKind::NotFound,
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

/// `OtherVolume` is the payload of the `io::Error` that [`Mappings::staged_beside`] returns for a whole staged
/// record whose volume differs from the volume of the record beside it. The sweep reports such an entry as kept
/// with this cause.
#[derive(Debug)]
pub(crate) struct OtherVolume;

impl OtherVolume {
    fn of(error: &io::Error) -> bool {
        (error.get_ref()).is_some_and(|cause| cause.is::<Self>())
    }
}

impl std::fmt::Display for OtherVolume {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the staged record names another volume than the record beside it")
    }
}

impl std::error::Error for OtherVolume {}

#[derive(Debug)]
pub(crate) struct Unsynced(io::Error);

impl Unsynced {
    pub(crate) fn of(error: &io::Error) -> bool {
        (error.get_ref()).is_some_and(|cause| cause.is::<Self>())
    }

    pub(super) fn error(failed: io::Error) -> io::Error {
        io::Error::new(failed.kind(), Self(failed))
    }
}

impl std::fmt::Display for Unsynced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Unsynced {}

/// The rename that publishes a record write's staging file `from` onto the record's name `to` in the held
/// directory: [`HeldDirectory::rename`] for the replacing form, and for the create-only form a rename that
/// leaves a standing entry.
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

/// The format version of the file this reader and writer understand.
const FORMAT: &str = "4";

pub(crate) const FORMAT_VERSION: u32 = {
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
const NVME: [&str; 10] = [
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
];
const ENI: [&str; 16] = [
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

impl Mappings {
    /// The proof accepts a first line `format=<n>` with `n` from 1 to [`FORMAT_VERSION`]. At `FORMAT_VERSION` it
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
    /// when the proof refuses the bytes, `Some(None)` for a first line `format=<n>` with `n` below
    /// [`FORMAT_VERSION`], and `Some(Some(record))` for a file of `FORMAT_VERSION` that [`Self::parse`] accepts.
    fn staged(file: &File) -> io::Result<Option<Option<Self>>> {
        let bytes = Self::read_opened(file, MAPPINGS_BYTES, |_| true)?;
        let Some(end) = bytes.iter().position(|&byte| byte == b'\n') else {
            return Ok(None);
        };
        let version = bytes[..end]
            .strip_prefix(b"format=")
            .and_then(canonical_number::<u32>);
        Ok(match version {
            Some(FORMAT_VERSION) => std::str::from_utf8(&bytes)
                .ok()
                .and_then(|text| Self::parse(text).ok())
                .map(Some),
            Some(version) if (1..FORMAT_VERSION).contains(&version) => Some(None),
            _ => None,
        })
    }

    /// OWN-VOLUME: `staged_beside` is the owner lock's proof for a staged `mappings` file. It accepts what
    /// [`FAMILY`](Self::FAMILY)'s proof accepts, with one added condition for a staged record of
    /// [`FORMAT_VERSION`]: the `mappings` entry of `directory` is absent, or parses and names the staged
    /// record's volume. A cut write stages the directory's own volume, so the sweep keeps a complete staged
    /// record that names a different volume.
    ///
    /// # Errors
    ///
    /// `staged_beside` returns `InvalidData` carrying [`OtherVolume`] when both records parse and name
    /// different volumes. It returns `InvalidData` naming the read's error when the `mappings` entry stands and
    /// fails to read or parse. It propagates the read errors of the staged file.
    pub(super) fn staged_beside(directory: &HeldDirectory, file: &File) -> io::Result<bool> {
        let staged = match Self::staged(file)? {
            None => return Ok(false),
            Some(None) => return Ok(true),
            Some(Some(staged)) => staged,
        };
        let beside = match Self::read_in(directory, OsStr::new(MAPPINGS_NAME)) {
            Ok(beside) => beside,
            Err(MappingsError::Io(absent)) if absent.kind() == io::ErrorKind::NotFound => {
                return Ok(true);
            }
            Err(error) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("the record beside it does not read: {error:?}"),
                ));
            }
        };
        let volume = |record: &Self| record.nvme.as_ref().map(|nvme| nvme.volume.clone());
        match volume(&staged) == volume(&beside) {
            true => Ok(true),
            false => Err(io::Error::new(io::ErrorKind::InvalidData, OtherVolume)),
        }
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
        let mut fields: Vec<(&str, String)> = HEAD
            .into_iter()
            .zip([
                FORMAT.to_owned(),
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
        }
        Ok(fields)
    }

    /// Writes the file atomically, readable by its owner only.
    ///
    /// # Errors
    ///
    /// The I/O error of the first failed step, or `InvalidInput` for a file
    /// recording no device, a value that would forge a field, a record
    /// [`Mappings::read`] would refuse or read as another, or a `path`
    /// whose last name ends in `.tmp` in any ASCII case, the suffix of a
    /// staging name. A failure before the rename leaves `path` unchanged.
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

    /// Reads the opened regular `file` in full when `accept` admits its metadata.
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

    fn cleared(directory: &HeldDirectory, name: &OsStr, shown: &Path) -> io::Result<()> {
        let mut staging = name.to_owned();
        staging.push(STAGING_SUFFIX);
        match directory.link_metadata(&staging) {
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => return Ok(()),
            _ => {}
        }
        let judged = filesystem_user()
            .and_then(|user| Ok((user, super::lock::overflow_uid()?)))
            .map_err(Keeping::Unexamined)
            .and_then(|users| {
                let (pinned, meta) = pinned_own(directory, &staging, users)?;
                if meta.len() > 0 {
                    return Err(Keeping::Bytes(meta.len()));
                }
                let held = super::held_directory::reopened(&staging, &pinned, false)
                    .or_else(|_| super::held_directory::reopened_write_only(&staging, &pinned))
                    .map_err(Keeping::Unopened)?;
                match held.try_lock() {
                    Ok(()) => {}
                    Err(fs::TryLockError::WouldBlock) => return Err(Keeping::Live),
                    Err(fs::TryLockError::Error(error)) => return Err(Keeping::Unexamined(error)),
                }
                unlinked(directory, &staging, &pinned)
            });
        let shown = shown.display();
        match judged {
            Ok(()) => Ok(()),
            Err(Keeping::Unopened(absent) | Keeping::Unlinked(absent))
                if absent.kind() == io::ErrorKind::NotFound =>
            {
                Ok(())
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

    /// `write_private` runs the steps of [`write_kept`](Self::write_kept) and, ahead of the write, sets the
    /// unnamed staging file's mode to 0600 and reads it back on the same descriptor. The file it publishes read
    /// mode 0600 at that look, and the write holds the mode against no change behind it.
    ///
    /// # Errors
    ///
    /// Beside the errors of [`write_kept`](Self::write_kept), the error of the change of mode or of the read
    /// behind it, and `PermissionDenied` where the mode does not read back as 0600, as on a file system that
    /// takes no mode. Each leaves the record's name as it stood, with nothing staged.
    pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<File> {
        let (parent, name) = HeldDirectory::split(path)?;
        check_record_name(name)?;
        Self::kept_in(HeldDirectory::open(parent)?, name, bytes, true, None)
    }

    /// Replaces the file at `path` with `bytes` as [`write_private`](Self::write_private) does, for a caller that
    /// replaces the file it read at `path`: the write makes its rename only where the record's name, in the
    /// directory the write holds, links `read`. A caller whose bytes are a conversion of what it read takes this
    /// write, so a file that another writer put at `path` behind the read is left in place.
    ///
    /// The look at the record's name and the rename are two calls: an entry that takes the name between them is
    /// replaced, as [`write_kept`](Self::write_kept) replaces it.
    ///
    /// # Errors
    ///
    /// Beside the errors of [`write_private`](Self::write_private), an error of kind `NotFound` where, behind the
    /// staging file's sync, the record's name links another file than `read` or links none. The write then
    /// makes no rename. The error carries [`Unconfirmed::Displaced`] where nothing of the write is staged: it
    /// unlinked its staging file, or found the staging name linking that file no longer. It carries
    /// [`Unconfirmed::DisplacedUncleared`], with the kind of the failure, where the look at the staging name or
    /// the unlink failed: the staging file may then stand, and the sweep of the watermark log's next open keeps
    /// a staged file that holds marks beside an absent log, over which that open is refused.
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
        let file = Self::installed_in(directory.borrow(), name, bytes, private, read)?;
        let installed = directory.borrow().links(name, &file);
        // A directory passed by value closes when this closure returns, ahead of the directory's sync.
        let synced = Self::synced(step(RecordStep::DirectoryOpen, move || {
            directory.borrow().readable()
        }));
        Self::confirmed(installed, synced.map_err(Unsynced::error))?;
        Ok(file)
    }

    /// Replaces the entry `name` of `directory` with `bytes` through the steps of
    /// [`write_bytes`](Self::write_bytes), with the refusals of [`write_kept`](Self::write_kept): the staging
    /// file, the rename and the sync all act in the held directory, whatever directory its path names by then.
    pub(crate) fn write_bytes_in(
        directory: &HeldDirectory,
        name: &OsStr,
        bytes: &[u8],
    ) -> io::Result<()> {
        Self::written_in(directory, name, bytes, false)
    }

    pub(crate) fn write_private_in(
        directory: &HeldDirectory,
        name: &OsStr,
        bytes: &[u8],
    ) -> io::Result<()> {
        Self::written_in(directory, name, bytes, true)
    }

    fn written_in(
        directory: &HeldDirectory,
        name: &OsStr,
        bytes: &[u8],
        private: bool,
    ) -> io::Result<()> {
        let file = Self::installed_in(directory, name, bytes, private, None)?;
        let installed = directory.links(name, &file);
        Self::confirmed(installed, Self::sync_in(directory))
    }

    /// `installed_in` syncs `file` before linking it, so the staging link it creates exposes the complete write
    /// even after a crash. If another entry takes the staging name after the identity check, the rename installs
    /// that entry at `name`.
    ///
    /// With `private`, the staging file's mode is set to `0o600` on its unnamed descriptor and read back there,
    /// ahead of the write and the link, whatever the process's umask took from the mode its create asked for. The
    /// installed record read mode `0o600` at that look, and the write holds the mode against no change behind
    /// it.
    ///
    /// With `read`, the file the caller read at `name`, the rename runs only where `name` links that file behind
    /// the staging file's sync. That look and the rename are two calls as well.
    ///
    /// # Errors
    ///
    /// `installed_in` returns `InvalidInput` ahead of its first step for a `name` that [`HeldDirectory::admits`] or
    /// [`check_record_name`] refuses. With `private`, it returns the error of the change of mode or of the read
    /// behind it, and `PermissionDenied` where the mode does not read back as `0o600`, each with nothing staged
    /// and no rename made. With `read`, it returns an error that carries [`Unconfirmed::Displaced`]
    /// where `name` links another file than `read` or none, with no rename made and nothing staged, and one that
    /// carries [`Unconfirmed::DisplacedUncleared`] where the cleanup behind that refusal failed, with no rename
    /// made and its staging file left where it stands.
    fn installed_in(
        directory: &HeldDirectory,
        name: &OsStr,
        bytes: &[u8],
        private: bool,
        read: Option<&File>,
    ) -> io::Result<File> {
        let file =
            Self::published_in(directory, name, bytes, private, read, HeldDirectory::rename)?;
        file.unlock()?;
        Ok(file)
    }

    /// The steps of [`installed_in`](Self::installed_in) with `publication` as the rename, for both forms of
    /// the record write. A failure ahead of a completed rename, a create-only rename's refusal of a taken name
    /// among them, leaves the record's name as it stood and unlinks the staging file where the staging name
    /// still links it ([`unstaged`](Self::unstaged)). With `read`, the rename runs only where `name` links that
    /// file. A cleanup that fails changes one refusal alone: [`Unconfirmed::Displaced`] becomes
    /// [`Unconfirmed::DisplacedUncleared`] with the kind of the cleanup's failure, and every other error
    /// returns as it is, with the staging file left where it stands.
    pub(super) fn published_in(
        directory: &HeldDirectory,
        name: &OsStr,
        bytes: &[u8],
        private: bool,
        read: Option<&File>,
        publication: Publication,
    ) -> io::Result<File> {
        HeldDirectory::admits(name)?;
        check_record_name(name)?;
        let mut staging = name.to_owned();
        staging.push(STAGING_SUFFIX);
        let file = step(RecordStep::Create, || directory.unnamed()).map_err(unnamed_refused)?;
        file.try_lock()?;
        // The create's mode passes through the process's umask. With `private`, `fchmod` sets 0600 under any umask,
        // and the mode is read back from the same descriptor: a change that did not take refuses here, ahead of
        // the write, with nothing linked.
        if private {
            use std::os::unix::fs::MetadataExt;
            #[cfg(not(test))]
            let kept = false;
            #[cfg(test)]
            let kept = MODE_KEPT.take();
            if !kept {
                file.set_permissions(fs::Permissions::from_mode(0o600))?;
            }
            if file.metadata()?.mode() & 0o7777 != 0o600 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "the staging file's mode does not read back as its owner's alone",
                ));
            }
        }
        StepWriter(&file).write_all(bytes)?;
        step(RecordStep::FileSync, || file.sync_all())?;
        Self::linked(directory, &staging, &file)?;
        #[cfg(test)]
        if let Some(act) = LINKED.take() {
            act();
        }
        let renamed = match directory.links(&staging, &file) {
            Ok(true) => match read.map(|read| directory.links(name, read)) {
                None | Some(Ok(true)) => step(RecordStep::Rename, || {
                    publication(directory, &staging, name)
                }),
                Some(Ok(false)) => Err(Unconfirmed::Displaced.error()),
                Some(Err(absent)) if absent.kind() == io::ErrorKind::NotFound => {
                    Err(Unconfirmed::Displaced.error())
                }
                Some(Err(error)) => Err(error),
            },
            Ok(false) => Err(Unconfirmed::Staging.error()),
            Err(error) => Err(error),
        };
        if let Err(error) = renamed {
            let cleared = Self::unstaged(directory, &staging, &file);
            return Err(match (Unconfirmed::of(&error), cleared) {
                (Some(Unconfirmed::Displaced), Err(failed)) => {
                    Unconfirmed::DisplacedUncleared(failed.kind()).error()
                }
                _ => error,
            });
        }
        Ok(file)
    }

    /// The cleanup behind a refused publication: unlinks the staging file where `staging` still links `file`.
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
    /// for `EEXIST`, and for `ENOENT` a missing procfs at `/proc` or a removed record directory. It returns other
    /// link errors unchanged.
    fn linked(directory: &HeldDirectory, staging: &OsStr, file: &File) -> io::Result<()> {
        let Err(error) = step(RecordStep::Link, || directory.link(file, staging)) else {
            return Ok(());
        };
        if directory.links(staging, file).is_ok_and(|own| own) {
            return Ok(());
        }
        let text = match error.raw_os_error() {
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

    pub(super) fn synced(readable: io::Result<File>) -> io::Result<()> {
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
    pub fn read(path: &Path) -> Result<Self, MappingsError> {
        Self::read_regular(path)
    }

    pub(crate) fn read_regular(path: &Path) -> Result<Self, MappingsError> {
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
    pub(crate) fn read_in(directory: &HeldDirectory, name: &OsStr) -> Result<Self, MappingsError> {
        Self::read_in_where(directory, name, |_| true)
    }

    /// [`read_in`](Self::read_in) where `accept` admits the metadata of the file the read opened: the bytes
    /// decoded are those of the descriptor `accept` judged, whatever file the entry names by then.
    ///
    /// # Errors
    ///
    /// The errors of [`read_in`](Self::read_in), and `Io` of kind `InvalidData` for metadata `accept` refuses.
    pub(crate) fn read_in_where(
        directory: &HeldDirectory,
        name: &OsStr,
        accept: impl FnOnce(&fs::Metadata) -> bool,
    ) -> Result<Self, MappingsError> {
        let bytes = Self::read_bytes_in(directory, name, MAPPINGS_BYTES, accept)
            .map_err(MappingsError::Io)?;
        Self::decoded(bytes)
    }

    /// [`read_bytes`](Self::read_bytes) for the entry `name` of `directory`, with the same open flags, checks,
    /// bound and errors.
    /// Its open is [`HeldDirectory::entry`], which adds `Interrupted` once that open's retries are spent.
    pub(crate) fn read_bytes_in(
        directory: &HeldDirectory,
        name: &OsStr,
        bound: u64,
        accept: impl FnOnce(&fs::Metadata) -> bool,
    ) -> io::Result<Vec<u8>> {
        let file = directory.regular(name, false)?;
        Self::read_through(Opened::Named(name), &file, bound, accept)
    }

    fn decoded(bytes: Vec<u8>) -> Result<Self, MappingsError> {
        let text = String::from_utf8(bytes)
            .map_err(|_| MappingsError::Io(io::ErrorKind::InvalidData.into()))?;
        Self::parse(&text)
    }

    fn parse(text: &str) -> Result<Self, MappingsError> {
        Self::parse_under(text, true)
    }

    /// The parse of a record's text. `strict` gates the rules that hold a well-formed value to what a station
    /// can be: each next hop names one station and each hop address one MAC, the ENI's address is one it can
    /// hold in its recorded subnet and one of the addresses the record saves, and the ENI's MAC names one
    /// station. Every read that feeds a start, a bind,
    /// a release or a write is strict.
    fn parse_under(text: &str, strict: bool) -> Result<Self, MappingsError> {
        // A file of another format can name keys outside this format, so its
        // version is checked before its keys.
        if !text
            .lines()
            .any(|line| line.strip_prefix("format=") == Some(FORMAT))
        {
            return Err(MappingsError::Version);
        }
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
                .ok_or(MappingsError::Format("key"))?;
            if values[index].replace(value).is_some() {
                return Err(MappingsError::Format(keys[index]));
            }
        }
        let present = |values: &[Option<&str>]| values.iter().any(Option::is_some);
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
            ] = fields(NVME, nvme);
            Some(NvmeBinding {
                volume: owned(volume)?,
                bdf: checked(bdf, canonical_bdf)?,
                nsid: parse(nsid)?,
                sector_size: parse(sector_size)?,
                capacity: parse(capacity)?,
                original_driver: checked(original_driver, driver_name)?,
                original_override: optional(original_override)?,
                kind: DeviceKind::parse(given(kind)?).ok_or(MappingsError::Format(kind.0))?,
                serial: checked(serial, recorded_serial)?,
                pci: parse_pci(given(pci)?).ok_or(MappingsError::Format(pci.0))?,
            })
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
            let mtu = parse::<NonZeroU32>(mtu)?;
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
                    device_number: parse(device_number)?,
                    network_card: parse(network_card)?,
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
