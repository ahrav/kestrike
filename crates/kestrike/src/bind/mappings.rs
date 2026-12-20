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

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::Ipv4Addr;
use std::num::NonZeroU32;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use super::eni::{Eni, NetState, format_mac, parse_cidr, parse_mac};
use super::held_directory::HeldDirectory;
use super::host::serial_of;
use super::identity::{format_pci, parse_pci};
use super::kind::{DeviceKind, is_serial};
use super::record_step::{RecordStep, StepWriter, step};
use super::wc::{WcManifest, WcModule};
use crate::net::MAX_PEERS;

pub(crate) const MAPPINGS_NAME: &str = "mappings";

/// [`Mappings::write_kept`] writes a record's bytes at the record's path plus this suffix and renames that file over
/// the record. [`check_record_name`] reserves each name that ends in the suffix, in any ASCII case, for staging, so
/// a record's name differs from every record's staging name.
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
    pub eni: Eni,
    pub original_driver: String,
    pub original_override: Option<String>,
    pub net: NetState,
    /// Each peer's address and the MAC of its next hop.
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
    /// A field is missing, repeated, unknown or malformed, or no device is recorded.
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
    /// The write made no rename and removed its staging file: the entry at the record's name stands as it
    /// stood. Only [`Mappings::write_kept_over`] returns it, in an error of kind `NotFound`.
    Displaced,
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
            Self::Displaced => io::ErrorKind::NotFound,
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
        })
    }
}

impl std::error::Error for Unconfirmed {}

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

/// One `eni.next_hops` entry at its longest, `255.255.255.255@ff:ff:ff:ff:ff:ff`, with its `;` separator.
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
    /// staging name. A failure
    /// before the rename leaves `path` unchanged. If the write fails after
    /// creating its staging file and before its rename call succeeds, the
    /// writer compares the staging name's entry with the created file and,
    /// on a match, unlinks the name in a second call and ignores the
    /// unlink's error. If another entry takes the staging name between the
    /// two calls, a successful unlink removes the entry occupying the
    /// staging name at unlink time. A failed
    /// directory open or sync after the rename leaves the
    /// new file in place and visible, its durability unconfirmed. A failed
    /// unlink of a stale temporary file is ignored, and the exclusive
    /// creation then refuses a file that unlink left.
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
    /// Opening a final symbolic link returns `ELOOP`; opening a FIFO uses nonblocking mode.
    ///
    /// # Errors
    ///
    /// `read_bytes` propagates open, metadata and read errors, including `NotFound` for an absent file. It returns
    /// `InvalidData` for directories, special files, metadata `accept` refuses, or files longer than `bound` bytes,
    /// checked against the opened file's length before the read and against the bytes read after it.
    pub(crate) fn read_bytes(
        path: &Path,
        bound: u64,
        accept: impl FnOnce(&fs::Metadata) -> bool,
    ) -> io::Result<Vec<u8>> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        Self::read_opened(file, bound, accept)
    }

    /// Reads the opened regular `file` in full when `accept` admits its metadata.
    ///
    /// # Errors
    ///
    /// The metadata and read errors, and `InvalidData` as [`read_bytes`](Self::read_bytes) returns it for the file
    /// it opened.
    pub(crate) fn read_opened(
        file: File,
        bound: u64,
        accept: impl FnOnce(&fs::Metadata) -> bool,
    ) -> io::Result<Vec<u8>> {
        let meta = file.metadata()?;
        if !meta.is_file() || !accept(&meta) || meta.len() > bound {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
        file.take(bound.saturating_add(1)).read_to_end(&mut bytes)?;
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
    /// `write_kept` returns `InvalidInput` ahead of its first step for a name [`check_record_name`] refuses.
    /// Beside the errors of its steps, the write refuses with an error that carries [`Unconfirmed::Staging`]
    /// where the staging name links another file ahead of the rename, and one that carries
    /// [`Unconfirmed::Installed`] where the record's name links another file behind it. The second refusal follows
    /// the rename. After the rename succeeds, `write_kept` checks the record's name once. A confirmation error
    /// takes precedence even if the subsequent directory sync also fails.
    pub(crate) fn write_kept(path: &Path, bytes: &[u8]) -> io::Result<File> {
        Self::kept(path, bytes, false, None)
    }

    /// `write_private` runs the steps of [`write_kept`](Self::write_kept) and sets the staging file's mode to 0600
    /// before the rename.
    pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<File> {
        Self::kept(path, bytes, true, None)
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
    /// Beside the errors of [`write_kept`](Self::write_kept), an error of kind `NotFound` that carries
    /// [`Unconfirmed::Displaced`] where, behind the staging file's sync, the record's name links another file
    /// than `read` or links none. The write then makes no rename and unlinks its staging file.
    pub(crate) fn write_kept_over(path: &Path, bytes: &[u8], read: &File) -> io::Result<File> {
        Self::kept(path, bytes, true, Some(read))
    }

    /// The write of [`write_kept`](Self::write_kept); with `private` that of
    /// [`write_private`](Self::write_private), and with `read` as well that of
    /// [`write_kept_over`](Self::write_kept_over).
    fn kept(path: &Path, bytes: &[u8], private: bool, read: Option<&File>) -> io::Result<File> {
        let (parent, name) = HeldDirectory::split(path)?;
        check_record_name(name)?;
        let directory = HeldDirectory::open(parent)?;
        let file = Self::installed_in(&directory, name, bytes, private, read)?;
        let installed = directory.links(name, &file);
        let synced = Self::synced(step(RecordStep::DirectoryOpen, move || {
            directory.readable()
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
        let file = Self::installed_in(directory, name, bytes, false, None)?;
        let installed = directory.links(name, &file);
        Self::confirmed(installed, Self::sync_in(directory))
    }

    /// Writes and syncs the staging file, matches the staging name to it through [`HeldDirectory::links`] and
    /// renames it onto `name`. The match and the rename are two calls: an entry that takes the staging name
    /// between them is installed by the rename, and the caller's look at `name` behind the rename refuses it.
    ///
    /// With `private`, the staging file's mode is set on its descriptor ahead of the write, so the installed
    /// record reads mode `0o600` whatever the process's umask took from the mode its create asked for.
    ///
    /// With `read`, the file the caller read at `name`, the rename runs only where `name` links that file behind
    /// the staging file's sync. That look and the rename are two calls as well.
    ///
    /// # Errors
    ///
    /// `installed_in` returns `InvalidInput` ahead of its first step for a `name` that [`HeldDirectory::admits`] or
    /// [`check_record_name`] refuses. With `read`, it returns an error that carries [`Unconfirmed::Displaced`]
    /// where `name` links another file than `read` or none, with no rename made and its staging file unlinked.
    fn installed_in(
        directory: &HeldDirectory,
        name: &OsStr,
        bytes: &[u8],
        private: bool,
        read: Option<&File>,
    ) -> io::Result<File> {
        Self::published_in(directory, name, bytes, private, read, HeldDirectory::rename)
    }

    /// The steps of [`installed_in`](Self::installed_in) with `publication` as the rename, for both forms of
    /// the record write. A failure ahead of a completed rename, a create-only rename's refusal of a taken name
    /// among them, leaves the record's name as it stood and unlinks the staging file where the staging name
    /// still links it. With `read`, the rename runs only where `name` links that file.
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
        // A fresh, unlinked-first temporary file gets this mode and follows no planted link.
        let _ = step(RecordStep::TemporaryUnlink, || directory.unlink(&staging));
        let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW;
        let file = step(RecordStep::Create, || {
            directory.entry(&staging, flags, 0o600)
        })?;
        // The create's mode passes through the process's umask. With `private`, `fchmod` sets 0600 under any umask.
        let moded = match private {
            true => file.set_permissions(fs::Permissions::from_mode(0o600)),
            false => Ok(()),
        };
        let renamed = moded
            .and_then(|()| StepWriter(&file).write_all(bytes))
            .and_then(|()| step(RecordStep::FileSync, || file.sync_all()))
            .and_then(|()| match directory.links(&staging, &file)? {
                true => Ok(()),
                false => Err(Unconfirmed::Staging.error()),
            })
            .and_then(|()| match read.map(|read| directory.links(name, read)) {
                None | Some(Ok(true)) => step(RecordStep::Rename, || {
                    publication(directory, &staging, name)
                }),
                Some(Ok(false)) => Err(Unconfirmed::Displaced.error()),
                Some(Err(absent)) if absent.kind() == io::ErrorKind::NotFound => {
                    Err(Unconfirmed::Displaced.error())
                }
                Some(Err(error)) => Err(error),
            });
        if let Err(error) = renamed {
            if directory.links(&staging, &file).is_ok_and(|own| own) {
                let _ = directory.unlink(&staging);
            }
            return Err(error);
        }
        Ok(file)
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
    /// missing, repeated or malformed field, `line` or `key` for a line
    /// without `=` or with an unknown key, or `device` when no device is
    /// recorded.
    pub fn read(path: &Path) -> Result<Self, MappingsError> {
        Self::read_regular(path)
    }

    pub(crate) fn read_regular(path: &Path) -> Result<Self, MappingsError> {
        let bytes = Self::read_bytes(path, MAPPINGS_BYTES, |_| true).map_err(MappingsError::Io)?;
        Self::decoded(bytes)
    }

    /// `parsed` applies the same parsing rules as [`read`](Self::read), including the conditions for `Version`
    /// and `Format` errors.
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn parsed(text: &str) -> Result<Self, MappingsError> {
        Self::parse(text)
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
        let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK;
        Self::read_opened(directory.entry(name, flags, 0)?, bound, accept)
    }

    fn decoded(bytes: Vec<u8>) -> Result<Self, MappingsError> {
        let text = String::from_utf8(bytes)
            .map_err(|_| MappingsError::Io(io::ErrorKind::InvalidData.into()))?;
        Self::parse(&text)
    }

    fn parse(text: &str) -> Result<Self, MappingsError> {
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
            let next_hops = split(given(next_hops)?)
                .iter()
                .map(|hop| {
                    let (ip, mac) = hop.split_once('@')?;
                    Some((ip.parse().ok()?, parse_mac(mac)?))
                })
                .collect::<Option<Vec<_>>>()
                .ok_or(MappingsError::Format(next_hops.0))?;
            let mtu = parse::<NonZeroU32>(mtu)?;
            let up = match given(up)? {
                "1" => true,
                "0" => false,
                _ => return Err(MappingsError::Format(up.0)),
            };
            Some(EniBinding {
                eni: Eni {
                    id: owned(id)?,
                    mac: parse_mac(given(mac)?).ok_or(MappingsError::Format(mac.0))?,
                    ipv4: parse(ipv4)?,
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
            })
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
