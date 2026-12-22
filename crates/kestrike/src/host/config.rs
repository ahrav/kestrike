//! The owner's configuration file: `key=value` lines, one field a line, read into a [`Config`] whose reservation
//! limits, bounds and periods their own constructors accepted.
//!
//! Invariants:
//!
//! - REFUSE-BEFORE-ACCESS: [`Config::load`] takes a path and holds no disk, store or port, so each refusal returns
//!   before any device or store access.
//! - NAMED-NOT-QUOTED: a refusal of the loader's own rules names the key or the line number it stopped at and
//!   holds no text of the file; a file rule's refusal of the directories above the file names the path that
//!   failed. A constructor's refusal is carried as the constructor returns it, with the numbers that constructor
//!   compared, beside the keys whose values the loader handed it. The line a refusal prints for an operator,
//!   its `Display`, adds the rule that was failed to that key, line number or path. It adds no text of the
//!   file: the numbers it holds are the rule's bounds and the ones a constructor's refusal carries.
//! - FORMAT-FIRST: the file's first line is cut from its bytes and judged alone, so a file of another format is
//!   refused as its format whatever its other bytes hold. Every later line is judged by itself: a value that is
//!   no text is refused by its key.
//! - ONE-BODY-A-RULE: each cross-field rule is its constructor's, [`ReservationLimits::new`], [`Bounds::new`],
//!   [`ReservationLimits::agrees_with`] and [`Periods::new`], and the rule over the directories above a file is
//!   [`private_state_dir`]'s. The loader adds the file rules, the format line, presence, repetition and each
//!   value's type.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io;
use std::net::SocketAddrV4;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;

use super::duties::{LISTING_DEADLINE_US, PeriodRefusal, Periods, VIEW_US};
use crate::bind::{Mappings, named_volatile, overflow_uid, private_state_dir};
use crate::failover::attachments::InstanceId;
#[cfg(kestrike_lab)]
use crate::failover::attachments::{ControlPlane, Unlisted};
use crate::failover::bounds::{Bounds, BoundsError, Parameter};
use crate::failover::reconcile::LISTING_HOLD_US;
#[cfg(kestrike_lab)]
use crate::failover::records::VolumeId;
use crate::storage::{ReservationLimits, ReservationLimitsError};

/// The most bytes a configuration file or a principal key file holds.
pub const FILE_BYTES: u64 = 64 << 10;

/// The most clients a configuration names, the keys one key file of [`FILE_BYTES`] bytes holds whatever its
/// principals: a line of that file is at most 76 bytes, the 10 digits of the longest principal, `=`, the 64
/// hexadecimal digits of a key and a line feed, and 65,536 bytes hold 862 such lines, 862 × 76 = 65,512, and
/// not 863.
pub const CLIENTS_MAX: u16 = 862;

/// The format this reader understands, the value of the file's `format` line.
const FORMAT: &str = "1";

/// `N_resv`, the reservation command reserve of [`ReservationLimits::new`]: no key of the file, and the reserve
/// every caller of the crate passes.
pub const RESERVATION_COMMANDS: u32 = 2;

/// Why a file was refused before its lines were read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileError {
    /// The path is not absolute.
    Relative,
    /// Another user than root and the caller's can write a directory above the file, or retarget an entry the
    /// path's resolution reads: the first such path, as [`private_state_dir`] returns it for the file's parent.
    Above(PathBuf),
    /// The path's last component is a symbolic link, which the loader does not follow.
    Link,
    /// The file cannot be opened.
    Open,
    /// The path names no regular file.
    Kind,
    /// The file belongs to neither root nor the caller's user, or [`user`] refused the caller: its user cannot
    /// be read, or cannot be told from a user its namespace leaves unmapped.
    Owner,
    /// The file's mode grants access to its group or to others.
    Mode,
    /// The file holds more than [`FILE_BYTES`] bytes.
    Size,
    /// The read failed, or returned fewer bytes than the opened file held or more than [`FILE_BYTES`].
    Read,
}

impl fmt::Display for FileError {
    /// The file rule the file failed, for the operator who named the file.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Relative => f.write_str("the file's path is not absolute"),
            Self::Above(path) => write!(
                f,
                "the file's path is refused at {}: each directory above the file, and each entry the path reads, is to stand, to belong to root or to this user and to be closed to writes by its group and by others",
                path.display()
            ),
            Self::Link => f.write_str(
                "the file's path ends in a symbolic link, which the loader does not follow",
            ),
            Self::Open => f.write_str(
                "the file cannot be opened: no entry stands at its path, this user may not read it, or a lease is held on it",
            ),
            Self::Kind => f.write_str("the file's path names no regular file"),
            Self::Owner => f.write_str(
                "the file belongs to neither root nor this user, or this user cannot be read or cannot be told from a user its namespace leaves unmapped",
            ),
            Self::Mode => f.write_str(
                "the file's mode grants access to its group or to others, where it is to grant them none, as mode 0600 does",
            ),
            Self::Size => write!(f, "the file holds more than {FILE_BYTES} bytes"),
            Self::Read => f.write_str(
                "the file's read failed, or returned another count of bytes than the opened file held",
            ),
        }
    }
}

/// The bytes of the file at the absolute `path`: a regular file of root or of the caller's user, which is
/// [`user`]'s, closed to group and others, of at most [`FILE_BYTES`] bytes, opened without following a final
/// link, in a directory that passes [`private_state_dir`], so no other user can give the file's name, or a name
/// above it, to another file. The loader names the file with an open that opens nothing of it, judges its kind
/// and the file rules there and reads through that descriptor, so neither a refusal nor a load opens a device
/// node or another special file, whatever the path names by then, and a file the rules refuse is refused by its
/// rule with no open of it, which leaves a lease on it with its holder. That the read is of the named file and
/// of no special file holds where `/proc` is the kernel's process file system, through which the loader reaches
/// the descriptor it holds and reads its user. The open that reads waits for no holder of a lease: a file the
/// rules admit, under a lease that open would break, is refused as `Open`. The read of a regular file's bytes
/// has no bound in time.
pub(super) fn read(path: &Path) -> Result<Vec<u8>, FileError> {
    if !path.is_absolute() {
        return Err(FileError::Relative);
    }
    let user = user()?;
    // The root directory has no parent and is no regular file.
    let above = path.parent().ok_or(FileError::Kind)?;
    private_state_dir(above, user).map_err(FileError::Above)?;
    // An `O_PATH` open holds the name's file and runs no open of it, a device's driver least of all; on a final
    // link it holds the link itself.
    let named = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| FileError::Open)?;
    let look = named.metadata().map_err(|_| FileError::Open)?;
    let kind = look.file_type();
    if kind.is_symlink() {
        return Err(FileError::Link);
    }
    if !kind.is_file() {
        return Err(FileError::Kind);
    }
    // The file rules run on the look, ahead of the open that reads, which asks them again of the file it
    // opened: a file they refuse is never opened, so its refusal is its rule's and no lease on it is broken.
    admit(look.uid(), look.mode(), look.len(), user)?;
    // The held descriptor's entry under the calling thread's `/proc/thread-self/fd` opens the regular file the
    // look judged and no other: `/proc/self/fd` reads the thread-group leader's table, which is another table
    // for a thread that does not share its descriptors.
    let held = PathBuf::from(format!("/proc/thread-self/fd/{}", named.as_raw_fd()));
    // `read_opened` asks `accept` about a regular file and no other, so `Kind` stands until it asks.
    let mut admitted = Err(FileError::Kind);
    // `O_NONBLOCK` fails the open where it would have to break a lease, which a blocking open waits out; on
    // the reads of a regular file it changes nothing.
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(held);
    let read = opened.and_then(|file| {
        Mappings::read_opened(&file, FILE_BYTES, |meta| {
            admitted = admit(meta.uid(), meta.mode(), meta.len(), user);
            admitted.is_ok()
        })
    });
    read.map_err(|error| match admitted {
        Ok(()) => FileError::Read,
        Err(refusal) if error.kind() == io::ErrorKind::InvalidData => refusal,
        Err(_) => FileError::Open,
    })
}

/// The calling thread's effective user, which procfs reports as the owner of `/proc/thread-self`: `/proc/self`
/// names the thread-group leader, whose credentials can differ. `Owner` where that owner or the kernel's
/// overflow user ID cannot be read, and where [`mapped`] refuses the two.
pub(super) fn user() -> Result<u32, FileError> {
    let user = fs::metadata("/proc/thread-self")
        .map_err(|_| FileError::Owner)?
        .uid();
    mapped(user, overflow_uid().map_err(|_| FileError::Owner)?)
}

/// `user`, where the two owners the file rules trust can be told from a user the caller's user namespace
/// leaves unmapped. Every such user reads as the kernel's overflow user ID `overflow`, so a caller of that ID
/// cannot tell its own files from another user's, and neither can any caller tell root's where that ID is 0.
/// The loader reads no map of the namespace: it refuses such a caller in the initial user namespace as well,
/// which leaves no user unmapped.
fn mapped(user: u32, overflow: u32) -> Result<u32, FileError> {
    if user == overflow || overflow == 0 {
        return Err(FileError::Owner);
    }
    Ok(user)
}

/// The lines of `bytes`, as `str::lines` cuts a text: at each line feed, without the carriage return ahead of
/// that line feed, and with no empty line behind a final line feed. A carriage return that no line feed follows
/// stays in its line, the file's last line among them.
pub(super) fn lines_of(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split_inclusive(|byte| *byte == b'\n')
        .map(|line| match line.strip_suffix(b"\n") {
            Some(line) => line.strip_suffix(b"\r").unwrap_or(line),
            None => line,
        })
}

/// The file rules over an opened regular file's owner, mode and length, for a caller of `user`.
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

impl fmt::Display for Key {
    /// The key as a file spells it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Field(name) => f.write_str(name),
            Self::Client(peer) => write!(f, "client.{peer}"),
        }
    }
}

/// Why a configuration was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    File(FileError),
    /// The file's first line is a `format` line of another format than this reader's.
    Format,
    /// The line at this number, counted from 1, holds no `=`.
    Line(usize),
    /// The line at this number, counted from 1, names a key outside the format.
    Unknown(usize),
    /// The key names a client at or past [`CLIENTS_MAX`].
    Clients(Key),
    Repeated(Key),
    /// The key has no line; for `format`, the file's first line is no `format` line.
    Missing(Key),
    /// The key's value is outside its type, a value that is no text among them.
    Value(Key),
    /// [`ReservationLimits::new`] refused the values of these keys.
    Limits(&'static [Key], ReservationLimitsError),
    /// [`Bounds::new`] refused the values of these keys.
    Bounds(&'static [Key], BoundsError),
    /// The reservation limits and the bounds disagree on one of these two keys. One key of the file feeds both
    /// sides of each, so no file reaches this refusal: it holds the loader to passing both constructors the
    /// same two values.
    Disagree([Key; 2]),
    /// [`Periods::new`] refused the values of these keys: the four periods, under the bounds of the six keys
    /// behind them.
    Periods(&'static [Key], PeriodRefusal),
}

/// The fields of the format as a refusal's line lists them, each in backquotes: `client.<n>` is no field.
struct Fields;

impl fmt::Display for Fields {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut fields = FIELDS.iter();
        if let Some(field) = fields.next() {
            write!(f, "`{field}`")?;
        }
        fields.try_for_each(|field| write!(f, ", `{field}`"))
    }
}

/// What the loader takes as a key's value, as a refusal's line states it: the type [`Config::parse`] reads the
/// value into.
struct Takes(Key);

impl fmt::Display for Takes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let number = |f: &mut fmt::Formatter<'_>, most: u64| {
            write!(
                f,
                "a whole number of at most {most} in decimal digits, with no space, unit or separator"
            )
        };
        match self.0 {
            // A later `format` line reaches its type only with a value that is no text.
            Key::Field("format") => write!(f, "`{FORMAT}`"),
            Key::Client(_) => write!(
                f,
                "`<principal>@<IPv4 address>:<port>` with a principal of at most {} and a port of at most {}",
                u32::MAX,
                u16::MAX
            ),
            Key::Field("state") => f.write_str(
                "an absolute path with no `..` component, outside `/run` and `/var/run`",
            ),
            Key::Field("keys" | "hugepages") => f.write_str("an absolute path"),
            Key::Field("put") => write!(
                f,
                "a list of the principals granted PUT, each a whole number of at most {}, with `;` between two of them and nothing for no principal",
                u32::MAX
            ),
            Key::Field("no_iommu") => f.write_str("`0` or `1`"),
            Key::Field("attachment") => f.write_str(
                "an instance ID, `i-` and 8 or 17 of the digits `0` to `9` and `a` to `f`",
            ),
            Key::Field("port") => number(f, u64::from(u16::MAX)),
            Key::Field("endpoint" | "registrant_max" | "retry_max") => {
                number(f, u64::from(u32::MAX))
            }
            Key::Field(_) => number(f, u64::MAX),
        }
    }
}

/// The key whose value the loader hands [`Bounds::new`] as `parameter`.
fn bound(parameter: Parameter) -> &'static str {
    match parameter {
        Parameter::RegistrantMax => "registrant_max",
        Parameter::RetryMax => "retry_max",
        Parameter::Window => "window_us",
        Parameter::ReportDeadline => "report_deadline_us",
        Parameter::ReportPeriod => "report_period_us",
    }
}

impl fmt::Display for ConfigError {
    /// The refusal as a line for the operator who wrote the file: the key, the line number or the path the
    /// loader stopped at, and the rule that was failed there (NAMED-NOT-QUOTED). A constructor's refusal is
    /// stated as that constructor's check over the keys whose values the loader handed it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(refusal) => refusal.fmt(f),
            Self::Format => write!(
                f,
                "the file's first line names another format than `format={FORMAT}`, the one this build reads"
            ),
            Self::Line(at) => write!(
                f,
                "line {at} holds no `=`: each line is one `key=value`, and a line of notes or an empty line is no line of the format"
            ),
            Self::Unknown(at) => write!(
                f,
                "line {at} names no key of the format: the bytes ahead of its `=` are to spell, to the letter, one of {Fields} or `client.<n>` with a client's number"
            ),
            Self::Clients(key) => write!(
                f,
                "`{key}` is past the last client a file names, `client.{}`",
                CLIENTS_MAX - 1
            ),
            Self::Repeated(key) => write!(f, "`{key}` has more than one line"),
            Self::Missing(Key::Field("format")) => write!(
                f,
                "the file's first line is not `format={FORMAT}`, the line a file of this format opens with"
            ),
            Self::Missing(key @ Key::Field(_)) => write!(
                f,
                "`{key}` has no line: a file gives one line to each of {Fields}, and one to each client"
            ),
            Self::Missing(key @ Key::Client(_)) => write!(
                f,
                "`{key}` has no line: a file names at least one client, and numbers its clients from `client.0` with no gap"
            ),
            Self::Value(key) => write!(f, "the value of `{key}` is not {}", Takes(*key)),
            Self::Limits(_, ReservationLimitsError::Registrants) => write!(
                f,
                "`registrant_max` is to be at least 1 and at most {}",
                u16::MAX
            ),
            Self::Limits(_, ReservationLimitsError::Commands) => f.write_str(
                "the reservation command reserve is below 2, and no key of the file sets it",
            ),
            Self::Limits(_, ReservationLimitsError::Deadline) => f.write_str(
                "`report_deadline_us` and `preempt_deadline_us` are each to be above 0",
            ),
            Self::Bounds(_, BoundsError::Zero(parameter)) => {
                write!(f, "`{}` is to be above 0", bound(*parameter))
            }
            Self::Bounds(_, BoundsError::Overflow) => f.write_str(
                "`report_period_us`, `report_deadline_us` and `clock_error_us` sum past the largest number of 64 bits",
            ),
            Self::Bounds(
                _,
                BoundsError::WindowTooShort {
                    window,
                    needed_above,
                },
            ) => write!(
                f,
                "`window_us`, {window}, is to be above {needed_above}, the sum of `report_period_us`, `report_deadline_us` and `clock_error_us`"
            ),
            Self::Disagree([one, other]) => write!(
                f,
                "the reservation limits and the bounds disagree on `{one}` or `{other}`"
            ),
            Self::Periods(_, PeriodRefusal::View) => {
                write!(f, "`view_us` is to be above 0 and at most {VIEW_US}")
            }
            Self::Periods(_, PeriodRefusal::Listing) => write!(
                f,
                "`listing_us` is to be at least `view_us`, and `listing_us`, `listing_deadline_us`, the larger of `listing_deadline_us` and `store_deadline_us`, and `store_deadline_us` are to sum below {LISTING_HOLD_US}"
            ),
            Self::Periods(_, PeriodRefusal::ListingDeadline) => write!(
                f,
                "`listing_deadline_us` is to be above 0 and at most {LISTING_DEADLINE_US}"
            ),
            Self::Periods(_, PeriodRefusal::Deadlines) => f.write_str(
                "`store_deadline_us` is to be above 0, and twice `store_deadline_us` and the larger of `listing_deadline_us` and `store_deadline_us` are to sum below `view_us`",
            ),
            Self::Periods(_, PeriodRefusal::Window) => f.write_str(
                "`report_deadline_us`, `view_us`, the larger of `listing_deadline_us` and twice `store_deadline_us`, and twice `store_deadline_us` are to sum below `window_us`",
            ),
        }
    }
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
    /// link into either root, and a second mount of a root itself, is the owner lock's directory check to
    /// refuse. A bind mount of a directory below a root passes that check, as its doc states, so that the
    /// state directory stands on storage that outlasts a boot is the operator's to hold.
    pub state: PathBuf,
    /// The absolute path of the principal key file. The key source holds the file, and the directories above
    /// it, to the file rules. A writer gives each revision of the keys a file name of its own and never
    /// rewrites a file a configuration names, as the key source's contract for a writer states; no loader
    /// checks that.
    pub keys: PathBuf,
    /// The owner endpoint's identifier.
    pub endpoint: u32,
    /// The owner's base port.
    pub port: u16,
    /// The clients in peer order, at most [`CLIENTS_MAX`]: `client.<n>` is peer `n`. The loader holds each to
    /// its type; that no two clients share a principal is the key ring's rule, which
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

/// The keys whose values the loader hands [`ReservationLimits::new`].
const LIMITS: [Key; 3] = [
    Key::Field("registrant_max"),
    Key::Field("report_deadline_us"),
    Key::Field("preempt_deadline_us"),
];

/// The keys whose values the loader hands [`Bounds::new`].
const BOUNDS: [Key; 6] = [
    Key::Field("registrant_max"),
    Key::Field("retry_max"),
    Key::Field("window_us"),
    Key::Field("report_deadline_us"),
    Key::Field("report_period_us"),
    Key::Field("clock_error_us"),
];

/// The keys whose values the loader hands [`Periods::new`]: the four periods, then the keys of the bounds.
const PERIODS: [Key; 10] = [
    Key::Field("view_us"),
    Key::Field("listing_us"),
    Key::Field("store_deadline_us"),
    Key::Field("listing_deadline_us"),
    BOUNDS[0],
    BOUNDS[1],
    BOUNDS[2],
    BOUNDS[3],
    BOUNDS[4],
    BOUNDS[5],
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

/// The value of each field of [`FIELDS`] and of each `client.<n>` the file holds.
type Lines<'t> = ([Option<&'t str>; FIELDS.len()], BTreeMap<u16, &'t str>);

/// Where a key's value is kept: the place of a field in [`FIELDS`], or a client's number.
#[derive(Clone, Copy)]
enum Slot {
    Field(usize),
    Client(u16),
}

/// The slot the bytes ahead of a line's `=` name, `None` for bytes that are no key of the format.
fn slot(key: &[u8]) -> Option<Slot> {
    let key = std::str::from_utf8(key).ok()?;
    match key.strip_prefix("client.") {
        Some(peer) => peer.parse().ok().map(Slot::Client),
        None => (FIELDS.iter().position(|field| *field == key)).map(Slot::Field),
    }
}

/// Splits the file's bytes into its fields once its first line names [`FORMAT`].
fn lines(bytes: &[u8]) -> Result<Lines<'_>, ConfigError> {
    let mut lines = lines_of(bytes).enumerate();
    // A file of another format can name keys outside this one and hold bytes that are no text, so its first
    // line is judged alone, ahead of every other byte.
    let first = lines
        .next()
        .and_then(|(_, line)| line.strip_prefix(b"format="));
    match first {
        None => return Err(ConfigError::Missing(Key::Field("format"))),
        Some(format) if format == FORMAT.as_bytes() => {}
        Some(_) => return Err(ConfigError::Format),
    }
    let mut fields = [None; FIELDS.len()];
    fields[0] = Some(FORMAT);
    let mut clients = BTreeMap::new();
    for (at, line) in lines {
        let cut = line.iter().position(|byte| *byte == b'=');
        let cut = cut.ok_or(ConfigError::Line(at + 1))?;
        let slot = slot(&line[..cut]).ok_or(ConfigError::Unknown(at + 1))?;
        let key = match slot {
            Slot::Field(index) => Key::Field(FIELDS[index]),
            // The key is judged ahead of its value, so a client past the ceiling is refused at its own line.
            Slot::Client(peer) if peer >= CLIENTS_MAX => {
                return Err(ConfigError::Clients(Key::Client(peer)));
            }
            Slot::Client(peer) => Key::Client(peer),
        };
        let value = std::str::from_utf8(&line[cut + 1..]).map_err(|_| ConfigError::Value(key))?;
        let repeated = match slot {
            Slot::Field(index) => fields[index].replace(value).is_some(),
            Slot::Client(peer) => clients.insert(peer, value).is_some(),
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
    /// In order: `File` for a file the file rules refuse; `Missing` for a file whose first line is no `format`
    /// line and `Format` for one whose first line names another format; at the first offending line behind it
    /// `Line`, `Unknown`, `Clients` for a client at or past [`CLIENTS_MAX`], `Value` for a value that is no text,
    /// or `Repeated`; `Missing` or `Value` for the first field in the table's order that is absent or outside
    /// its type, the clients behind `port`; then `Limits`, `Bounds` and `Periods` from the constructors, each
    /// with the keys it was handed. No file returns `Disagree`.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        Self::parse(&read(path).map_err(ConfigError::File)?)
    }

    fn parse(bytes: &[u8]) -> Result<Self, ConfigError> {
        let (fields, clients) = lines(bytes)?;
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
        .map_err(|refusal| ConfigError::Limits(&LIMITS, refusal))?;
        let bounds = Bounds::new(
            registrant_max,
            retry_max,
            window_us,
            report_deadline_us,
            report_period_us,
            clock_error_us,
        )
        .map_err(|refusal| ConfigError::Bounds(&BOUNDS, refusal))?;
        agreed(limits, &bounds)?;
        let periods = Periods::new(&bounds, view_us, listing_us, deadlines)
            .map_err(|refusal| ConfigError::Periods(&PERIODS, refusal))?;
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

    /// The configured listing of `volume`: the listing a lab owner reads in place of a control plane's, which
    /// names the `attachment` of the configuration it is called on and no other record. That this value is the
    /// loaded configuration, and not one built around another instance, the host's verified one among them,
    /// is the caller's to hold: the listing's check compares the two.
    #[cfg(kestrike_lab)]
    pub fn listing(&self, volume: VolumeId) -> LabListing {
        LabListing {
            volume,
            attachment: self.attachment,
        }
    }
}

/// The configured listing: the attachment records of one volume as the owner's configuration states them, one
/// record of the configured instance ([`Config::attachment`]). It stands in for the listing a control plane
/// gives, makes no call and never changes, so it reports no attachment the configuration does not name and no
/// loss of the one it names: a run under it is no evidence that a control plane reports the loss of an
/// attachment. Its check against the host's verified instance is the listing's check, where the listing is
/// read.
#[cfg(kestrike_lab)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LabListing {
    volume: VolumeId,
    attachment: InstanceId,
}

#[cfg(kestrike_lab)]
impl ControlPlane for LabListing {
    /// The configured instance, as the one attachment record of the listing's own volume. A listing of another
    /// volume is [`Unlisted`]: the configuration states nothing of it.
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        if *volume != self.volume {
            return Err(Unlisted);
        }
        Ok(vec![self.attachment.as_str().to_owned()])
    }
}

#[cfg(test)]
#[path = "config_tests.rs"]
pub(crate) mod tests;
