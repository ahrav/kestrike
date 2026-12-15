//! The owner's configuration file: `key=value` lines, one field a line, read into a [`Config`] whose reservation
//! limits, bounds and periods their own constructors accepted.
//!
//! Invariants:
//!
//! - REFUSE-BEFORE-ACCESS: [`Config::load`] takes a path and holds no disk, store or port, so each refusal returns
//!   before any device or store access.
//! - NAMED-NOT-QUOTED: a refusal of the loader's own rules names the key or the line number it stopped at and
//!   holds no text of the file. A constructor's refusal is carried as the constructor returns it, with the
//!   numbers that constructor compared.
//! - ONE-BODY-A-RULE: each cross-field rule is its constructor's, [`ReservationLimits::new`], [`Bounds::new`],
//!   [`ReservationLimits::agrees_with`] and [`Periods::new`]. The loader adds the file rules, the format line,
//!   presence, repetition and each value's type.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::net::SocketAddrV4;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;

use super::duties::{PeriodRefusal, Periods};
use crate::bind::{Mappings, named_volatile};
use crate::failover::attachments::InstanceId;
use crate::failover::bounds::{Bounds, BoundsError};
use crate::storage::{ReservationLimits, ReservationLimitsError};

/// The most bytes a configuration file or a principal key file holds.
pub const FILE_BYTES: u64 = 64 << 10;

/// The format this reader understands, the value of the file's `format` line.
const FORMAT: &str = "1";

/// `N_resv`, the reservation command reserve of [`ReservationLimits::new`]: no key of the file, and the reserve
/// every caller of the crate passes.
pub const RESERVATION_COMMANDS: u32 = 2;

/// Why a file was refused before its text was parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileError {
    /// The path is not absolute.
    Relative,
    /// The path's last component is a symbolic link, which the loader does not follow.
    Link,
    /// The file cannot be opened.
    Open,
    /// The path names no regular file.
    Kind,
    /// The file belongs to neither root nor the process's user, or that user cannot be read.
    Owner,
    /// The file's mode grants access to its group or to others.
    Mode,
    /// The file holds more than [`FILE_BYTES`] bytes.
    Size,
    /// The read failed, or returned fewer bytes than the opened file held or more than [`FILE_BYTES`].
    Read,
    /// The bytes are not UTF-8.
    Text,
}

/// The text of the file at the absolute `path`: a regular file of root or of the process's user, closed to group
/// and others, of at most [`FILE_BYTES`] bytes, opened without following a final link. The loader names the file
/// with an open that opens nothing of it, judges its kind there and reads through that descriptor, so neither a
/// refusal nor a load opens a device node or another special file, whatever the path names by then. The rules
/// cover the file and its own name; who may write the directories above it is the operator's to hold.
pub(super) fn read(path: &Path) -> Result<String, FileError> {
    if !path.is_absolute() {
        return Err(FileError::Relative);
    }
    // An `O_PATH` open holds the name's file and runs no open of it, a device's driver least of all; on a final
    // link it holds the link itself.
    let named = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| FileError::Open)?;
    let kind = named.metadata().map_err(|_| FileError::Open)?.file_type();
    if kind.is_symlink() {
        return Err(FileError::Link);
    }
    if !kind.is_file() {
        return Err(FileError::Kind);
    }
    let user = fs::metadata("/proc/self")
        .map_err(|_| FileError::Owner)?
        .uid();
    // The held descriptor's entry under `/proc/self/fd` opens the regular file the look judged and no other.
    let held = PathBuf::from(format!("/proc/self/fd/{}", named.as_raw_fd()));
    // `read_opened` asks `accept` about a regular file and no other, so `Kind` stands until it asks.
    let mut admitted = Err(FileError::Kind);
    let read = File::open(held).and_then(|file| {
        Mappings::read_opened(file, FILE_BYTES, |meta| {
            admitted = admit(meta.uid(), meta.mode(), meta.len(), user);
            admitted.is_ok()
        })
    });
    let bytes = read.map_err(|error| match admitted {
        Ok(()) => FileError::Read,
        Err(refusal) if error.kind() == io::ErrorKind::InvalidData => refusal,
        Err(_) => FileError::Open,
    })?;
    String::from_utf8(bytes).map_err(|_| FileError::Text)
}

/// The file rules over an opened regular file's owner, mode and length, for a process of `user`.
fn admit(owner: u32, mode: u32, len: u64, user: u32) -> Result<(), FileError> {
    if owner != 0 && owner != user {
        return Err(FileError::Owner);
    }
    if mode & 0o077 != 0 {
        return Err(FileError::Mode);
    }
    if len > FILE_BYTES {
        return Err(FileError::Size);
    }
    Ok(())
}

/// A key of the file: a field of the format's table, or `client.<n>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Field(&'static str),
    Client(u16),
}

/// Why a configuration was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigError {
    File(FileError),
    /// The first `format` line names another format than this reader's.
    Format,
    /// The line at this number, counted from 1, holds no `=`.
    Line(usize),
    /// The line at this number, counted from 1, names a key outside the format.
    Unknown(usize),
    Repeated(Key),
    Missing(Key),
    /// The key's value is outside its type.
    Value(Key),
    /// Of `registrant_max`, `report_deadline_us` and `preempt_deadline_us`.
    Limits(ReservationLimitsError),
    /// Of the six bounds.
    Bounds(BoundsError),
    /// The reservation limits and the bounds disagree on one of these two keys. One key of the file feeds both
    /// sides of each, so no file reaches this refusal: it holds the loader to passing both constructors the
    /// same two values.
    Disagree([Key; 2]),
    /// Of the four periods under the bounds.
    Periods(PeriodRefusal),
}

/// One client of the owner: its principal, its address and its base port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Client {
    pub principal: u32,
    pub address: SocketAddrV4,
}

/// An owner's configuration. Every other value an owner needs is a constant of its caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// The absolute state directory, by its text outside `/run` and `/var/run` and with no `..` component. A
    /// link or a mount that leads under either root is the owner lock's directory check to refuse.
    pub state: PathBuf,
    /// The absolute path of the principal key file. The key source holds the file to the file rules; the
    /// directories above it are the operator's to hold.
    pub keys: PathBuf,
    /// The owner endpoint's identifier.
    pub endpoint: u32,
    /// The owner's base port.
    pub port: u16,
    /// The clients in peer order: `client.<n>` is peer `n`. The loader holds each to its type; that no two
    /// clients share a principal is the key ring's rule, which
    /// [`PrincipalKeys::load`](super::keys::PrincipalKeys::load) runs.
    pub clients: Vec<Client>,
    /// The principals granted PUT. That each is a client and is listed once is the grant's rule, which the key
    /// source runs behind the ring's.
    pub put: Vec<u32>,
    /// The absolute hugepage directory. The loader neither opens it nor reads its metadata.
    pub hugepages: PathBuf,
    /// Whether this host is on the no-IOMMU allowlist.
    pub no_iommu: bool,
    pub limits: ReservationLimits,
    pub bounds: Bounds,
    /// The clock error the bounds were checked under, which they do not keep.
    pub clock_error_us: u64,
    pub periods: Periods,
    /// The three sizing values are held to their type alone: their ranges are the storage constructors' to
    /// refuse.
    pub volume_bytes: u64,
    pub keys_max: u64,
    pub object_bytes: u64,
    /// The instance ID of the owner's own attachment record, which stands in for the listing a control plane
    /// gives for the volume. The loader does not compare it with the assignment's instance: the listing's check
    /// does, where the listing is read. A run under a configured listing is no evidence that a control plane
    /// reports the loss of an attachment.
    pub attachment: InstanceId,
}

/// The keys of the format in the order [`Config::parse`] reads them, `client.<n>` apart.
const FIELDS: [&str; 23] = [
    "format",
    "state",
    "keys",
    "endpoint",
    "port",
    "put",
    "hugepages",
    "no_iommu",
    "registrant_max",
    "retry_max",
    "window_us",
    "report_deadline_us",
    "report_period_us",
    "clock_error_us",
    "preempt_deadline_us",
    "view_us",
    "listing_us",
    "store_deadline_us",
    "listing_deadline_us",
    "volume_bytes",
    "keys_max",
    "object_bytes",
    "attachment",
];

/// The two keys [`ReservationLimits::agrees_with`] compares between the limits and the bounds.
const AGREED: [Key; 2] = [
    Key::Field("registrant_max"),
    Key::Field("report_deadline_us"),
];

/// One field of the table: its key and the value the file gives it.
type Field<'t> = (&'static str, Option<&'t str>);

/// The field's value read by `read`: `Missing` for an absent field, `Value` for one `read` refuses.
fn typed<T>(
    (key, value): Field<'_>,
    read: impl FnOnce(&str) -> Option<T>,
) -> Result<T, ConfigError> {
    let value = value.ok_or(ConfigError::Missing(Key::Field(key)))?;
    read(value).ok_or(ConfigError::Value(Key::Field(key)))
}

fn number<T: FromStr>(field: Field<'_>) -> Result<T, ConfigError> {
    typed(field, |text| text.parse().ok())
}

/// Whether `path` holds a `..` component, behind which its text no longer names the directories it leads through.
fn climbs(path: &Path) -> bool {
    path.components().any(|part| part == Component::ParentDir)
}

fn absolute(text: &str) -> Option<PathBuf> {
    // No path the system takes holds a NUL byte, so such a value names no directory or file.
    Some(PathBuf::from(text)).filter(|path| path.is_absolute() && !text.contains('\0'))
}

/// `<principal>@<ipv4>:<port>`.
fn client(text: &str) -> Option<Client> {
    let (principal, address) = text.split_once('@')?;
    Some(Client {
        principal: principal.parse().ok()?,
        address: address.parse().ok()?,
    })
}

/// `<principal>;...`, empty for no principal.
fn principals(text: &str) -> Option<Vec<u32>> {
    if text.is_empty() {
        return Some(Vec::new());
    }
    text.split(';')
        .map(|principal| principal.parse().ok())
        .collect()
}

fn agreed(limits: ReservationLimits, bounds: &Bounds) -> Result<(), ConfigError> {
    if limits.agrees_with(bounds) {
        Ok(())
    } else {
        Err(ConfigError::Disagree(AGREED))
    }
}

/// The value of each field of [`FIELDS`] and of each `client.<n>` the text holds.
type Lines<'t> = ([Option<&'t str>; FIELDS.len()], BTreeMap<u16, &'t str>);

/// Splits `text` into its fields once its `format` line names [`FORMAT`].
fn lines(text: &str) -> Result<Lines<'_>, ConfigError> {
    // A file of another format can name keys outside this one, so its format is read before its keys.
    match text.lines().find_map(|line| line.strip_prefix("format=")) {
        None => return Err(ConfigError::Missing(Key::Field("format"))),
        Some(FORMAT) => {}
        Some(_) => return Err(ConfigError::Format),
    }
    let mut fields = [None; FIELDS.len()];
    let mut clients = BTreeMap::new();
    for (at, line) in text.lines().enumerate() {
        let (key, value) = line.split_once('=').ok_or(ConfigError::Line(at + 1))?;
        let unknown = ConfigError::Unknown(at + 1);
        let (repeated, key) = match key.strip_prefix("client.") {
            Some(peer) => {
                let peer = peer.parse().map_err(|_| unknown)?;
                (clients.insert(peer, value).is_some(), Key::Client(peer))
            }
            None => {
                let index = FIELDS.iter().position(|field| *field == key);
                let index = index.ok_or(unknown)?;
                let repeated = fields[index].replace(value).is_some();
                (repeated, Key::Field(FIELDS[index]))
            }
        };
        if repeated {
            return Err(ConfigError::Repeated(key));
        }
    }
    Ok((fields, clients))
}

/// The clients in peer order: `client.0` and each next number with no gap.
fn peers(clients: BTreeMap<u16, &str>) -> Result<Vec<Client>, ConfigError> {
    let mut peers = Vec::with_capacity(clients.len());
    for (at, (peer, value)) in (0..=u16::MAX).zip(clients) {
        if peer != at {
            return Err(ConfigError::Missing(Key::Client(at)));
        }
        peers.push(client(value).ok_or(ConfigError::Value(Key::Client(peer)))?);
    }
    if peers.is_empty() {
        return Err(ConfigError::Missing(Key::Client(0)));
    }
    Ok(peers)
}

impl Config {
    /// Reads the configuration file at the absolute `path`.
    ///
    /// # Errors
    ///
    /// In order: `File` for a file the file rules refuse; `Missing` for a text with no `format` line and `Format`
    /// for one whose first names another format; at the first offending line `Line`, `Unknown` or `Repeated`;
    /// `Missing` or `Value` for the first field in the table's order that is absent or outside its type, the
    /// clients behind `port`; then `Limits`, `Bounds` and `Periods` from the constructors. No file returns
    /// `Disagree`.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        Self::parse(&read(path).map_err(ConfigError::File)?)
    }

    fn parse(text: &str) -> Result<Self, ConfigError> {
        let (fields, clients) = lines(text)?;
        let [
            _,
            state,
            keys,
            endpoint,
            port,
            put,
            hugepages,
            no_iommu,
            registrant_max,
            retry_max,
            window_us,
            report_deadline_us,
            report_period_us,
            clock_error_us,
            preempt_deadline_us,
            view_us,
            listing_us,
            store_deadline_us,
            listing_deadline_us,
            volume_bytes,
            keys_max,
            object_bytes,
            attachment,
        ] = std::array::from_fn(|index| (FIELDS[index], fields[index]));
        let state = typed(state, |text| {
            absolute(text).filter(|path| !climbs(path) && !named_volatile(path))
        })?;
        let keys = typed(keys, absolute)?;
        let endpoint = number(endpoint)?;
        let port = number(port)?;
        let clients = peers(clients)?;
        let put = typed(put, principals)?;
        let hugepages = typed(hugepages, absolute)?;
        let no_iommu = typed(no_iommu, |text| match text {
            "0" => Some(false),
            "1" => Some(true),
            _ => None,
        })?;
        let registrant_max = number(registrant_max)?;
        let retry_max = number(retry_max)?;
        let window_us = number(window_us)?;
        let report_deadline_us = number(report_deadline_us)?;
        let report_period_us = number(report_period_us)?;
        let clock_error_us = number(clock_error_us)?;
        let preempt_deadline_us = number(preempt_deadline_us)?;
        let view_us = number(view_us)?;
        let listing_us = number(listing_us)?;
        let deadlines = (number(store_deadline_us)?, number(listing_deadline_us)?);
        let volume_bytes = number(volume_bytes)?;
        let keys_max = number(keys_max)?;
        let object_bytes = number(object_bytes)?;
        let attachment = typed(attachment, InstanceId::new)?;
        let limits = ReservationLimits::new(
            registrant_max,
            RESERVATION_COMMANDS,
            report_deadline_us,
            preempt_deadline_us,
        )
        .map_err(ConfigError::Limits)?;
        let bounds = Bounds::new(
            registrant_max,
            retry_max,
            window_us,
            report_deadline_us,
            report_period_us,
            clock_error_us,
        )
        .map_err(ConfigError::Bounds)?;
        agreed(limits, &bounds)?;
        let periods =
            Periods::new(&bounds, view_us, listing_us, deadlines).map_err(ConfigError::Periods)?;
        Ok(Self {
            state,
            keys,
            endpoint,
            port,
            clients,
            put,
            hugepages,
            no_iommu,
            limits,
            bounds,
            clock_error_us,
            periods,
            volume_bytes,
            keys_max,
            object_bytes,
            attachment,
        })
    }
}

#[cfg(test)]
#[path = "config_tests.rs"]
pub(crate) mod tests;
