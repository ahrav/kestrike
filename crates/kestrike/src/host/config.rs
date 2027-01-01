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
//!   compared, beside the keys whose values the loader handed it.
//! - FORMAT-FIRST: the file's first line is cut from its bytes and judged alone, so a file of another format is
//!   refused as its format whatever its other bytes hold. Every later line is judged by itself: a value that is
//!   no text is refused by its key.
//! - ONE-BODY-A-RULE: each cross-field rule is its constructor's, [`ReservationLimits::new`], [`Bounds::new`],
//!   [`ReservationLimits::agrees_with`] and [`Periods::new`], and the rule over the directories above a file is
//!   [`private_state_dir`]'s. The loader adds the file rules, the format line, presence, repetition, each value's
//!   type and the ceiling on the clients, [`CLIENTS_MAX`]. The loader requires each key of [`FIELDS`] and uses
//!   the documented default for each omitted key of [`DEFAULTED`].
//! - OPTIONAL-STATES-A-RATE: the two keys of the volume's rate, `volume_iops` and `volume_bytes_per_sec`, are
//!   absent together or present together, each a count above zero. An absent pair is read as no statement,
//!   never as a rate, and one key without the other is refused by both keys.
//! - OWNERS-COUNTED: The loader accepts `owners` from 1 through 255 and defaults to [`OWNERS`] (1). Owner `k`
//!   answers at endpoint number `endpoint + k`. When `endpoint + (owners - 1)` exceeds `u32::MAX`, the loader
//!   returns `Endpoints` with `endpoint` and `owners`, in that order.
//! - REQUEST-WITHIN-CALL: `store_request_deadline_us`, the deadline the owner's binary builds its store client
//!   with for one request, is a count above zero and at most `store_deadline_us`, the deadline of one store
//!   call that the periods were accepted under. A store call of the table's class is one request, or one
//!   group of requests under one deadline, so a file this rule accepts states a client whose request
//!   timeout is no longer than the store call's deadline. That is a comparison of two values of the file
//!   and no bound on elapsed time: the transport returns at its deadline plus the slack of its blocking
//!   waits, the request is prepared ahead of the deadline's start, and a call on a connection that is new
//!   or was idle fetches credentials, connects and shakes hands under that one timeout. That slack, the
//!   work around the request and the watermark log's write behind a raised mark count against the same
//!   deadline, and no rule of the loader measures them.
//! - OWN-HOST-LISTED: the file names each owner host by a `host.<n>` line, its number with its instance,
//!   and the own number, `host`, has such a line, which names the instance of `attachment`: the own host's
//!   instance stands in the file twice, and a seed's record of the own host's first attach and the
//!   configured listing name one instance. No two `host.<n>` lines name one instance, so the lookup of a
//!   host's instance answers no instance for two hosts.
//! - CLOCK-NAMED: the key `clock` names the clock provider that a lab owner reads, by one of two words matched
//!   byte for byte: `segment`, the bounded-clock daemon's segment through `SegmentV2`, and `fixture`, the lab
//!   clock's fixed trusted reading (`lab_clock`). A file without the key reads as `fixture`, so a file written
//!   ahead of the key keeps the provider its volume was written under. The loader holds the word to its type
//!   and opens no segment: the owner binary's start builds both providers of an incarnation from the value,
//!   and no other program of the tree reads it.
//! - STORE-PACED: the key `store_call_us` is the least time, in microseconds, that a lab build gives each request of
//!   its store session's client, at most the file's `store_deadline_us`. A file without the key gives none. A build
//!   without the lab cfg opens no such session and refuses the key by its name.
//! - PERIOD-ABOVE-SERVICE: `report_period_us` is at least [`DEVICE_REPORT_PERIOD_FLOOR_US`], twice the service of
//!   one Report ([`REPORT_SERVICE_US`]).

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io;
use std::net::SocketAddrV4;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;

use super::duties::{PeriodRefusal, Periods};
use crate::bind::{
    HeldDirectory, Mappings, named_volatile, opened_path, overflow_uid, private_state_dir,
};
use crate::failover::attachments::InstanceId;
#[cfg(kestrike_lab)]
use crate::failover::attachments::{ControlPlane, Unlisted};
use crate::failover::bounds::{Bounds, BoundsError, PAIR_CAP_MIN};
use crate::failover::records::Host;
#[cfg(kestrike_lab)]
use crate::failover::records::VolumeId;
use crate::failover::zone_loop::config::{DETACH_SETTLE_FLOOR_US, window_reaches};
use crate::storage::{REPORT_SERVICE_US, ReservationLimits, ReservationLimitsError};

pub const DEVICE_REPORT_PERIOD_FLOOR_US: u64 = 2 * REPORT_SERVICE_US;

/// The most bytes a configuration file or a principal key file holds.
pub const FILE_BYTES: u64 = 64 << 10;

/// The most clients a configuration names: the keys one key file of [`FILE_BYTES`] bytes holds, whatever its
/// principals, in the spelling the ceiling assumes. In that spelling a line ends in a bare line feed and its
/// principal is written in at most ten digits, with no sign and no leading zero, so a line needs no more than
/// 76 bytes: the 10 digits of the longest principal, `=`, the 64 hexadecimal digits of a key and the line feed.
/// 65,536 bytes hold 862 such lines, 862 × 76 = 65,512, and not 863, with or without a line feed behind the
/// last: the key loader takes a last line with no line feed, which is one byte shorter. It takes two spellings
/// that lengthen a line as well: a carriage return ahead of the line feed, and a sign or leading zeros on a
/// principal. With the carriage return a line of a ten-digit principal is 77 bytes, and 65,536 bytes hold 851
/// such lines, 851 × 77 = 65,527, and not 852: a key file of 852 ten-digit principals in that spelling is
/// refused as [`FileError::Size`], though a configuration of as many clients loads. The longest line the key
/// loader takes is bounded by the file alone, and the ceiling counts lines of the assumed spelling.
pub const CLIENTS_MAX: u16 = 862;

/// The format this reader understands, the value of the file's `format` line.
const FORMAT: &str = "1";

/// `N_resv`, the reservation command reserve of [`ReservationLimits::new`]: no key of the file, and the reserve
/// every caller of the crate passes.
pub const RESERVATION_COMMANDS: u32 = 2;

/// The loader's `engine_bytes` for a file that omits the key: 268,435,456 bytes. The plan of an owner on `nvme` or
/// `hdd` adds the bytes of the tables of shared tail pages.
pub const ENGINE_BYTES: u64 = 1 << 28;

/// The loader's `owners` for a file that omits the key.
pub const OWNERS: u8 = 1;

/// The clock provider that the key `clock` names for a lab owner. Reading the word opens neither the
/// segment nor the marker device: the loader opens the configuration file, and the owner binary's start
/// builds its providers from this value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockSource {
    /// `clock=segment`: the bounded-clock daemon's segment, read through the production reader.
    Segment,
    /// `clock=fixture`, and a file with no `clock` line: the fixture's fixed trusted reading.
    Fixture,
}

/// Why a file was refused before its lines were read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileError {
    /// The path is not absolute.
    Relative,
    /// [`private_state_dir`] refused the file's parent, and this is the path that rule refused: the parent, a
    /// directory above it, or an entry the resolution of the parent's path reads. The causes are that rule's:
    /// another user than root and the caller's can write or retarget the path; the path cannot be read, as
    /// that of a parent that does not exist; it stands on a file system of another type than the rule accepts;
    /// or the rule's own read of the overflow user ID fails.
    Above(PathBuf),
    /// The path's last component is a symbolic link, which the loader does not follow.
    Link,
    /// The file cannot be opened.
    Open,
    /// The path names no regular file.
    Kind,
    /// The file belongs to neither root nor the caller's user, or the loader's rule on the caller's own user
    /// refused the caller: the calling thread's user or the kernel's overflow user ID cannot be read, or one
    /// of the two owners the rules trust, that user or root, cannot be told from a user the caller's namespace
    /// leaves unmapped.
    Owner,
    /// The file's mode grants access to its group or to others.
    Mode,
    /// The file holds more than [`FILE_BYTES`] bytes.
    Size,
    /// The read failed, or returned fewer bytes than the opened file held or more than [`FILE_BYTES`].
    Read,
}

/// The bytes of the file at the absolute `path`: a regular file of root or of the caller's user, which is
/// [`user`]'s, closed to group and others, of at most [`FILE_BYTES`] bytes, opened without following a final
/// link, in a directory that passes [`private_state_dir`], so no other user can give the file's name, or a name
/// above it, to another file. The loader names the file with an open that opens nothing of it, judges its kind
/// and the file rules there and reads through that descriptor, so neither a refusal nor a load opens a device
/// node or another special file, whatever the path names by then, and a file the rules refuse is refused by its
/// rule with no open of it, which leaves a lease on it with its holder. That the read is of the named file and
/// of no special file holds where `/proc` is the kernel's process file system, through which the loader reaches
/// the descriptor it holds and reads its user.
///
/// The rules judge the owner, the mode and the length as the file's mount reports them to the caller, the
/// mount's own view of the file. On an ID-mapped mount the owner is the one the mount maps the file's owner to:
/// a file whose owner the mount maps to root or to the caller's user is admitted as theirs, and one whose owner
/// it maps to another user, or to none, is refused as `Owner`.
///
/// The open that reads waits for no holder of a lease: a file the rules admit, under a lease that open would
/// break, is refused as `Open`. `O_NONBLOCK`, which spares the open that wait, stays set on the descriptor the
/// loader reads through, where it changes nothing: a read of a regular file waits for its file system with the
/// flag as without it. Each of the loader's two opens still waits for the file system's own work, the look-up
/// of the path's directories among it, and neither that wait nor the read of the file's bytes has a bound in
/// time.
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
    let named =
        opened_path(path, libc::O_PATH | libc::O_NOFOLLOW, 0).map_err(|_| FileError::Open)?;
    read_named(&named, user)
}

/// `read_in` reads the entry `name` of `directory` under the file rules of [`read`]. The caller has already
/// checked `directory` and its ancestors, so `read_in` resolves `name` relative to the checked `directory`.
pub(crate) fn read_in(directory: &HeldDirectory, name: &OsStr) -> Result<Vec<u8>, FileError> {
    let user = user()?;
    let named = directory
        .entry(name, libc::O_PATH | libc::O_NOFOLLOW, 0)
        .map_err(|_| FileError::Open)?;
    read_named(&named, user)
}

fn read_named(named: &fs::File, user: u32) -> Result<Vec<u8>, FileError> {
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
/// overflow user ID cannot be read, and where [`mapped`] refuses the two. The overflow user ID is the setting
/// `kernel.overflowuid`, which [`overflow_uid`] reads from `/proc/sys/kernel/overflowuid` at each call. A
/// process file system that hides the setting, as one mounted with `subset=pid` does, leaves it unread, and
/// every caller is then refused as `Owner`. The read of the setting goes through `/proc` as the loader's own
/// reads do, and no bound in time holds it.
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

/// A key of the file: a field of the format's table, `client.<n>`, whose number is one of 32 bits, the width
/// of a principal, or `host.<n>`, whose number is an owner host's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Field(&'static str),
    Client(u32),
    Host(u64),
}

/// Why a configuration was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    File(FileError),
    /// The file's first line is a `format` line of another format than this reader's.
    Format,
    /// The line at this number, counted from 1, holds no `=`.
    Line(usize),
    /// The line at this number, counted from 1, names a key outside the format, a `client.<n>` whose number does
    /// not fit 32 bits and a `host.<n>` whose number is no host's among them.
    Unknown(usize),
    /// The key names a client at or past [`CLIENTS_MAX`], whatever number of 32 bits it holds.
    Clients(Key),
    Repeated(Key),
    /// The key has no line; for `format`, the file's first line is no `format` line.
    Missing(Key),
    /// The key's value is outside its type, a value that is no text among them; or the key is `store_call_us` in a build
    /// without the lab cfg.
    Value(Key),
    /// [`ReservationLimits::new`] refused the values of these keys.
    Limits(&'static [Key], ReservationLimitsError),
    /// [`Bounds::new`] refused the values of these keys.
    Bounds(&'static [Key], BoundsError),
    PairCap(Key),
    WindowSettle(Key),
    DeviceReportPeriod {
        key: Key,
        value: u64,
        floor: u64,
    },
    /// The reservation limits and the bounds disagree on one of these two keys. One key of the file feeds both
    /// sides of each, so no file reaches this refusal: it holds the loader to passing both constructors the
    /// same two values.
    Disagree([Key; 2]),
    /// [`Periods::new`] refused the values of these keys: the four periods, under the bounds of the six keys
    /// behind them.
    Periods(&'static [Key], PeriodRefusal),
    /// The file states one of these two rates of the volume without the other.
    Rates([Key; 2]),
    /// `endpoint + (owners - 1)` exceeds `u32::MAX`. The keys are `endpoint` and `owners`, in that order.
    Endpoints([Key; 2]),
    /// The deadline of one request of the store client, the first key's, is above the deadline of one store
    /// call, the second's (REQUEST-WITHIN-CALL).
    Request([Key; 2]),
    /// The own host's `host.<n>` line, the first key's, names another instance than the second's,
    /// `attachment` (OWN-HOST-LISTED).
    Own([Key; 2]),
    /// The `host.<n>` lines of these two keys, the lower host's first, name one instance
    /// (OWN-HOST-LISTED).
    Twice([Key; 2]),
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
    /// refuse. A bind mount of a directory below a root passes the path and identity rules; the tmpfs check
    /// rejects state directories on tmpfs, including bind mounts of subdirectories of a tmpfs-backed `/run`.
    /// On other file systems, the operator must ensure the state directory survives a reboot.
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
    /// The loader accepts any `u64` for `volume_bytes`, `keys_max`, and `object_bytes`. The plan and storage
    /// constructors enforce sizing limits.
    pub volume_bytes: u64,
    pub keys_max: u64,
    pub object_bytes: u64,
    /// The storage's engine memory limit in bytes, from the key `engine_bytes`. The loader uses [`ENGINE_BYTES`]
    /// when the file omits the key and accepts any `u64`.
    pub engine_bytes: u64,
    /// Whether the file omits the key `engine_bytes`. The plan of a kind that holds the tables of shared tail pages
    /// then adds the bytes of those tables to `engine_bytes`. A key that stands in the file is the whole limit.
    pub engine_absent: bool,
    /// The clock provider a lab owner reads, from the key `clock`, whose value is one of the two words
    /// `segment` and `fixture`, matched byte for byte. The loader uses [`ClockSource::Fixture`] when the
    /// file omits the key.
    pub clock: ClockSource,
    /// The least time of each request of a lab build's store session, from the key `store_call_us`; 0 without the
    /// key.
    pub store_call_us: u64,
    /// The operations the volume is stated to complete in a second, from the optional key `volume_iops`: the
    /// rate the volume is provisioned for, as the control plane states it where it creates the volume. The plan
    /// derives the owner's command table from it, and takes it as a lower bound on what the volume completes.
    /// The loader gives both rates or neither.
    pub volume_iops: Option<u64>,
    /// The bytes the volume is stated to transfer in a second, from the optional key `volume_bytes_per_sec`.
    pub volume_bytes_per_sec: Option<u64>,
    /// Between 1 and 255 owners share the configured device. The loader uses [`OWNERS`] when the file omits
    /// the key `owners`.
    pub owners: u8,
    /// The instance ID of the owner's own attachment record, which stands in for the listing a control plane
    /// gives for the volume. The loader does not compare it with the assignment's instance: the listing's check
    /// does, where the listing is read. A run under a configured listing is no evidence that a control plane
    /// reports the loss of an attachment.
    pub attachment: InstanceId,
    /// The name of the store's table: 3 to 255 ASCII letters, digits, `_`, `-` or `.`.
    pub table: String,
    /// The Region of the store's table: 1 to 32 lowercase ASCII letters, digits or hyphens, the form the
    /// store client's constructor takes for the label it builds its endpoint host from, which judges it again.
    pub region: String,
    /// The host's own number in the records.
    pub host: Host,
    /// The deadline of one request of the store client, in microseconds (REQUEST-WITHIN-CALL).
    pub store_request_deadline_us: u64,
    /// Each owner host's number with its instance, by number, the own host's among them (OWN-HOST-LISTED).
    pub hosts: Vec<(Host, InstanceId)>,
}

/// The keys of the format in the order [`Config::parse`] reads them, `client.<n>` apart.
const FIELDS: [&str; 27] = [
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
    "table",
    "region",
    "host",
    "store_request_deadline_us",
];

/// The keys a file may omit, in the order [`Config::parse`] reads them after [`FIELDS`].
const DEFAULTED: [&str; 4] = ["engine_bytes", "owners", "clock", "store_call_us"];

/// The keys `endpoint` and `owners`, which [`ConfigError::Endpoints`] names.
const ENDPOINTS: [Key; 2] = [Key::Field(FIELDS[3]), Key::Field(DEFAULTED[1])];

/// The keys a file may leave out, in the order [`Config::parse`] reads them: the two rates stated of the volume.
/// A file holds both or neither. One that holds neither plans the owner as one of this format planned it
/// before the keys stood.
const OPTIONAL: [&str; 2] = ["volume_iops", "volume_bytes_per_sec"];

/// The two keys of the volume's rate, which a file states together.
const RATES: [Key; 2] = [Key::Field(OPTIONAL[0]), Key::Field(OPTIONAL[1])];

/// The two keys of REQUEST-WITHIN-CALL: the request's deadline, then the store call's.
const REQUEST: [Key; 2] = [
    Key::Field("store_request_deadline_us"),
    Key::Field("store_deadline_us"),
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

/// The rate an optional field states: `None` for an absent field, and `Value` for one that is no count above
/// zero. A rate of zero states no volume, and a plan would read it as a volume that completes nothing.
fn rate((key, value): Field<'_>) -> Result<Option<u64>, ConfigError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let stated = value.parse().ok().filter(|rate| *rate > 0);
    stated.map(Some).ok_or(ConfigError::Value(Key::Field(key)))
}

/// Whether `path` holds a `..` component, behind which its text no longer names the directories it leads through.
fn climbs(path: &Path) -> bool {
    path.components().any(|part| part == Component::ParentDir)
}

/// `text` where it holds a count of bytes inside `length`, each an ASCII letter, a digit or a byte of `marks`.
fn named(text: &str, length: std::ops::RangeInclusive<usize>, marks: &[u8]) -> Option<String> {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || marks.contains(&byte);
    (length.contains(&text.len()) && text.bytes().all(plain)).then(|| text.to_owned())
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

/// The value of each field of [`FIELDS`], of each field of [`DEFAULTED`], of each field of [`OPTIONAL`], of
/// each `client.<n>` and of each `host.<n>` the file holds.
type Lines<'t> = (
    [Option<&'t str>; FIELDS.len()],
    [Option<&'t str>; DEFAULTED.len()],
    [Option<&'t str>; OPTIONAL.len()],
    BTreeMap<u32, &'t str>,
    BTreeMap<Host, &'t str>,
);

/// Where a key's value is kept: the place of a field in [`FIELDS`], in [`DEFAULTED`] or in [`OPTIONAL`], a
/// client's number, or an owner host's.
#[derive(Clone, Copy)]
enum Slot {
    Field(usize),
    Defaulted(usize),
    Optional(usize),
    Client(u32),
    Host(Host),
}

/// The slot the bytes ahead of a line's `=` name, `None` for bytes that are no key of the format. A client's
/// number is read into the 32 bits [`Key::Client`] holds, so the refusal of a client past the ceiling can name
/// each such number, and a number that does not fit them is no key.
fn slot(key: &[u8]) -> Option<Slot> {
    let key = std::str::from_utf8(key).ok()?;
    if let Some(number) = key.strip_prefix("host.") {
        return number.parse().ok().and_then(Host::new).map(Slot::Host);
    }
    match key.strip_prefix("client.") {
        Some(peer) => peer.parse().ok().map(Slot::Client),
        None => {
            let field = (FIELDS.iter().position(|field| *field == key)).map(Slot::Field);
            let field = field.or_else(|| {
                (DEFAULTED.iter().position(|field| *field == key)).map(Slot::Defaulted)
            });
            field.or_else(|| (OPTIONAL.iter().position(|field| *field == key)).map(Slot::Optional))
        }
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
    let mut defaulted = [None; DEFAULTED.len()];
    let mut optional = [None; OPTIONAL.len()];
    let mut clients = BTreeMap::new();
    let mut hosts = BTreeMap::new();
    for (at, line) in lines {
        let cut = line.iter().position(|byte| *byte == b'=');
        let cut = cut.ok_or(ConfigError::Line(at + 1))?;
        let slot = slot(&line[..cut]).ok_or(ConfigError::Unknown(at + 1))?;
        let key = match slot {
            Slot::Field(index) => Key::Field(FIELDS[index]),
            Slot::Defaulted(index) => Key::Field(DEFAULTED[index]),
            Slot::Optional(index) => Key::Field(OPTIONAL[index]),
            // The key is judged ahead of its value, so a client past the ceiling is refused at its own line.
            Slot::Client(peer) if peer >= u32::from(CLIENTS_MAX) => {
                return Err(ConfigError::Clients(Key::Client(peer)));
            }
            Slot::Client(peer) => Key::Client(peer),
            Slot::Host(host) => Key::Host(host.get()),
        };
        let value = std::str::from_utf8(&line[cut + 1..]).map_err(|_| ConfigError::Value(key))?;
        let repeated = match slot {
            Slot::Field(index) => fields[index].replace(value).is_some(),
            Slot::Defaulted(index) => defaulted[index].replace(value).is_some(),
            Slot::Optional(index) => optional[index].replace(value).is_some(),
            Slot::Client(peer) => clients.insert(peer, value).is_some(),
            Slot::Host(host) => hosts.insert(host, value).is_some(),
        };
        if repeated {
            return Err(ConfigError::Repeated(key));
        }
    }
    Ok((fields, defaulted, optional, clients, hosts))
}

/// The clients in peer order: `client.0` and each next number with no gap.
fn peers(clients: BTreeMap<u32, &str>) -> Result<Vec<Client>, ConfigError> {
    let mut peers = Vec::with_capacity(clients.len());
    for (at, (peer, value)) in (0..=u32::MAX).zip(clients) {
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
    /// `Line`, `Unknown`, `Clients` for a client at or past [`CLIENTS_MAX`] whose number fits 32 bits (a wider
    /// number names no client, and its line is `Unknown`), `Value` for a value that is no text, or `Repeated`;
    /// `Missing` or `Value` for the first field in the table's order that is absent or outside its type, the
    /// clients behind `port`; `Value` for the first `host.<n>` line, by number, whose value is no instance,
    /// then `Missing` for an own host with no such line, `Own` for one whose line names another instance
    /// than `attachment`, and `Twice` for two lines that name one instance; `Value` for a key of
    /// [`DEFAULTED`] that is present and outside its type, in that table's order, with `Endpoints` behind
    /// `owners`; `Value` for a rate of the volume that is present and no count above zero, then `Rates` for
    /// one rate without the other; then `Limits` and `Bounds` from their constructors, each with the keys
    /// it was handed; `PairCap`, naming `registrant_max`, for bounds whose pair cap is below
    /// `PAIR_CAP_MIN`; `WindowSettle`, naming `window_us`, for a window that reaches the detach settle
    /// floor (`window_reaches`); `DeviceReportPeriod`, naming `report_period_us`, for a period below
    /// [`DEVICE_REPORT_PERIOD_FLOOR_US`]; `Periods` from its constructor, with the keys it was handed; and
    /// last `Request` for a request deadline above the store call's. No file returns `Disagree`.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        Self::parse(&read(path).map_err(ConfigError::File)?)
    }

    fn parse(bytes: &[u8]) -> Result<Self, ConfigError> {
        let (fields, [engine_bytes, owners, clock, store_call_us], optional, clients, hosts) =
            lines(bytes)?;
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
            table,
            region,
            host,
            store_request_deadline_us,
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
        let table = typed(table, |text| named(text, 3..=255, b"_-."))?;
        let region = typed(region, |text| {
            named(text, 1..=32, b"-")
                .filter(|region| !region.bytes().any(|byte| byte.is_ascii_uppercase()))
        })?;
        let host = typed(host, |text| text.parse().ok().and_then(Host::new))?;
        let store_request_deadline_us = typed(store_request_deadline_us, |text| {
            text.parse().ok().filter(|us| *us > 0)
        })?;
        let hosts = hosts
            .into_iter()
            .map(|(number, value)| {
                let instance = InstanceId::new(value);
                Ok((
                    number,
                    instance.ok_or(ConfigError::Value(Key::Host(number.get())))?,
                ))
            })
            .collect::<Result<Vec<_>, ConfigError>>()?;
        let own = Key::Host(host.get());
        match hosts.iter().find(|(number, _)| *number == host) {
            None => return Err(ConfigError::Missing(own)),
            Some((_, instance)) if *instance != attachment => {
                return Err(ConfigError::Own([own, Key::Field("attachment")]));
            }
            Some(_) => {}
        }
        for (at, (number, instance)) in hosts.iter().enumerate() {
            let earlier = hosts[..at].iter().find(|(_, earlier)| earlier == instance);
            if let Some((earlier, _)) = earlier {
                let keys = [Key::Host(earlier.get()), Key::Host(number.get())];
                return Err(ConfigError::Twice(keys));
            }
        }
        let engine_absent = engine_bytes.is_none();
        let engine_bytes = match engine_bytes {
            None => ENGINE_BYTES,
            given => number((DEFAULTED[0], given))?,
        };
        let owners = match owners {
            None => OWNERS,
            given => typed((DEFAULTED[1], given), |text| {
                text.parse().ok().filter(|owners| *owners > 0)
            })?,
        };
        if u32::checked_add(endpoint, u32::from(owners) - 1).is_none() {
            return Err(ConfigError::Endpoints(ENDPOINTS));
        }
        let clock = match clock {
            None => ClockSource::Fixture,
            given => typed((DEFAULTED[2], given), |word| match word {
                "segment" => Some(ClockSource::Segment),
                "fixture" => Some(ClockSource::Fixture),
                _ => None,
            })?,
        };
        let store_call_us = match store_call_us {
            None => 0,
            given => typed((DEFAULTED[3], given), |text| {
                let call_us = text.parse().ok();
                call_us.filter(|call_us| cfg!(kestrike_lab) && *call_us <= deadlines.0)
            })?,
        };
        let [volume_iops, volume_bytes_per_sec] =
            std::array::from_fn(|index| (OPTIONAL[index], optional[index]));
        let volume_iops = rate(volume_iops)?;
        let volume_bytes_per_sec = rate(volume_bytes_per_sec)?;
        // The bound on the command table takes the lesser of the two rates, so one without the other would
        // bind the table by half of what the volume guarantees.
        if volume_iops.is_some() != volume_bytes_per_sec.is_some() {
            return Err(ConfigError::Rates(RATES));
        }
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
        if bounds.pair_cap() < PAIR_CAP_MIN {
            return Err(ConfigError::PairCap(Key::Field("registrant_max")));
        }
        if window_reaches(window_us, DETACH_SETTLE_FLOOR_US) {
            return Err(ConfigError::WindowSettle(Key::Field("window_us")));
        }
        if report_period_us < DEVICE_REPORT_PERIOD_FLOOR_US {
            return Err(ConfigError::DeviceReportPeriod {
                key: Key::Field("report_period_us"),
                value: report_period_us,
                floor: DEVICE_REPORT_PERIOD_FLOOR_US,
            });
        }
        agreed(limits, &bounds)?;
        let periods = Periods::new(&bounds, view_us, listing_us, deadlines)
            .map_err(|refusal| ConfigError::Periods(&PERIODS, refusal))?;
        if store_request_deadline_us > periods.store_deadline_us() {
            return Err(ConfigError::Request(REQUEST));
        }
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
            engine_bytes,
            engine_absent,
            clock,
            store_call_us,
            volume_iops,
            volume_bytes_per_sec,
            owners,
            attachment,
            table,
            region,
            host,
            store_request_deadline_us,
            hosts,
        })
    }

    /// How many owner hosts the configuration lists under a number below its own host's (OWN-HOST-LISTED):
    /// 0 for the lowest-numbered owner host.
    pub fn hosts_below(&self) -> usize {
        let below = |(number, _): &&(Host, InstanceId)| *number < self.host;
        self.hosts.iter().filter(below).count()
    }

    /// The instance the file names for the owner host `host`; `None` for a host with no `host.<n>` line. The
    /// seed word reads its own host's instance by it, a lab nomination reads an owner host's instance by it,
    /// as the standby's file lists that host, and no lookup of a peer's instance by a serving owner answers
    /// from it.
    pub fn instance(&self, host: Host) -> Option<InstanceId> {
        let listed = self.hosts.iter().find(|(number, _)| *number == host);
        listed.map(|(_, instance)| *instance)
    }

    /// Returns the configuration for owner `index`. For a single owner, `owner` returns an unchanged clone.
    /// With multiple owners, owner `index` keeps its state in the directory `owner.<index>` under `state` and
    /// answers at endpoint number `endpoint + index`; the clone keeps every other field.
    ///
    /// Returns `None` when `index >= owners` or `endpoint + index` exceeds `u32::MAX`.
    pub fn owner(&self, index: u8) -> Option<Self> {
        if index >= self.owners {
            return None;
        }
        if self.owners == OWNERS {
            return Some(self.clone());
        }
        Some(Self {
            state: self.state.join(format!("owner.{index}")),
            endpoint: self.endpoint.checked_add(u32::from(index))?,
            ..self.clone()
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
