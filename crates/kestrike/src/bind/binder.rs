//! The module binds and releases the NVMe controller and the dataplane ENI
//! through the kernel's per-device PCI driver files while holding the owner
//! lock of the invoked state directory.
//!
//! Bind checks the write-combining module before either device moves, and
//! records each device's original driver and override, and the ENI's
//! network state and next hops, in the mappings file before its first
//! driver write, so a bind that dies midway leaves a record `--release`
//! restores from.
//!
//! Owners on one host exclude each other per device through the host-wide
//! device locks and identify each other through their mappings files. A bind
//! takes each requested device's lock once, before it checks the other
//! owners' records, and holds it through the record's publication and the
//! driver move. A release takes every recorded device's lock, then refuses
//! when a given other owner's record names one of the devices, before it
//! restores anything.
//!
//! THE RELEASE'S RECORD: a successful release reports, to its caller inside
//! the crate (`Binder::release_digested`), the SHA-256 of exactly the bytes
//! it decoded under the owner lock, taken in the call that decoded them, and
//! of no earlier and no later read of the record. `release`, `release_kept`,
//! `release_expecting` and `kestrike-bind` report no digest.
//!
//! A caller inside the crate can give that call the digest of the record it
//! expects. The release compares it with the digest of its locked read
//! directly behind that read. Where the two differ, the release returns
//! `BindError::RecordChanged` with its own state directory, ahead of every
//! device lock, driver write, network restore and the record's unlink: a
//! release that is given an expected digest changes no driver, network
//! state or record unless the record it decoded under the owner lock has
//! that digest. `release`, `release_kept`, `release_expecting` and
//! `kestrike-bind` give no expected digest. `release`, `release_kept` and a
//! `kestrike-bind` release with neither `--volume` nor `--record` release the
//! record their state directory holds at the locked read, while
//! `release_expecting` and `kestrike-bind --release --volume` release it only
//! where it names the volume the call names.
//!
//! A release that names the identity of the record it was licensed for
//! ([`Binder::release_identified`]) refuses every other record ahead of every
//! device lock. Over a record of the running boot it then asks of each device
//! that it is to restore, ahead of its first driver write, that the device shows
//! the recorded identity or stands under a recorded mark.
//!
//! If opening or syncing the directory fails after a release's unlink, the releasing thread retains the device
//! locks and the release returns the `mappings` step. A release that finds its record absent syncs the
//! directory before it answers, and returns the sync's failure as a refusal. The thread drops the retained
//! locks after a successful sync of that directory, or when the thread ends.

use std::cell::{Cell, RefCell};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File};
use std::io;
use std::net::Ipv4Addr;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::thread;
use std::time::Duration;

use super::behind_open::Opened;
use super::boot_mark::BootMarkRefusal;
use super::checkpoint;
use super::count::recount;
use super::eni::{
    ENA_DRIVER, ENA_PCI, Eni, EniClasses, EniError, HostRoutes, IP_SHOW, IpShows, Listings,
    NetState, Sighting, one_station, replay_order, respells_tos,
};
use super::group::GroupError;
use super::held_directory::{
    HeldDirectory, entry_of, link_target, opened_path, parent_of, same_place,
};
use super::host::{
    ATTRIBUTE_BYTES, Host, InstanceMark, Kernel, batch, rereads_name_after_number, serial_of,
    volume_id_of,
};
use super::identity::{Controller, IdentityError, IdentityRow, LINKS_FOLLOWED, Mounts, SerialRule};
use super::kind::DeviceRequest;
use super::listing;
use super::local_fs;
use super::lock::{DEVICE_LOCKS, DeviceLock, OwnerLock, RouteStepLock, RouteStepRefusal};
use super::mappings::{EniBinding, MAPPINGS_NAME, Mappings, MappingsError, Marks, NvmeBinding};
use super::metadata::Metadata;
use super::names;
use super::owners_root::{self, RootRule};
use super::record_identity::RecordIdentity;
use super::wc::{WcError, WcManifest};
use crate::net::MAX_PEERS;

pub(crate) const VFIO: &str = "vfio-pci";
const KERNEL_DRIVER: &str = "nvme";

thread_local! {
    /// `UNSYNCED` groups the device locks this thread keeps by state directory while a record's removal awaits
    /// a directory sync.
    static UNSYNCED: RefCell<Vec<(PathBuf, Vec<DeviceLock>)>> = const { RefCell::new(Vec::new()) };
}

/// A link listing of a restore, run ahead of its first command and again
/// behind the route listings of its route read: every device of the
/// host, each a JSON object with its interface index, its name and its
/// alternative names. `ip link show` reads no `if<N>` word as an index, so
/// the listing names no device. It is asked without `-details`: the tool
/// prints each member a restore reads without that flag, and the flag
/// adds none of them.
const LINKS: [&str; 3] = ["-json", "link", "show"];

/// `formed_boot_id` returns `true` for the kernel's boot ID form: five
/// groups of 8, 4, 4, 4 and 12 lowercase hexadecimal digits joined by
/// hyphens.
pub(super) fn formed_boot_id(text: &str) -> bool {
    let mut groups = text.split('-');
    let formed = |width: usize| {
        (groups.next()).is_some_and(|group| {
            group.len() == width
                && (group.bytes())
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
    };
    [8, 4, 4, 4, 12].into_iter().all(formed) && groups.next().is_none()
}

/// A recorded device at a release: its address, the original driver its
/// record names, the kernel driver of its kind, and the PCI pairs the
/// record admits at the address.
type Recorded<'m> = (&'m String, &'m String, &'static str, &'m [(u16, u16)]);

type Marked = Option<InstanceMark>;

/// Lookups release makes, `NETDEV_INTERVAL` apart, for the ENI's network
/// device to return under its MAC, and the reruns of its network replay
/// after the device's name changes. One replay is the link listing, the
/// batch of the MTU, the link state and the addresses, the route read and
/// the batch of the routes.
const NETDEV_RETURN: u32 = 50;
const NETDEV_INTERVAL: Duration = Duration::from_millis(100);

/// A bind with an ENI calls [`Metadata::cover`] with the kernel's clock
/// plus `SESSION_SPAN` before its first driver write.
pub const SESSION_SPAN: Duration = Duration::from_secs(300);

/// [`EniError::Metadata`] carries `SESSION_PATH` when [`Metadata::cover`]
/// returns an error.
const SESSION_PATH: &str = "api/token";

/// The dataplane ENI a bind moves, the peers whose next hops it records,
/// and the metadata service that resolves it.
#[derive(Clone, Copy)]
pub struct EniRequest<'r> {
    pub id: &'r str,
    /// The peers, 1 to [`MAX_PEERS`] of them, each the address of one
    /// station ([`one_station`]) inside the ENI's subnet or outside it. A
    /// bind refuses any other list with [`BindError::Request`].
    pub peers: &'r [Ipv4Addr],
    pub metadata: &'r dyn Metadata,
}

/// What one bind moves: the volume's controller, the dataplane ENI, or
/// both, under the approved write-combining kernel and modules.
#[derive(Clone, Copy)]
pub struct BindRequest<'r> {
    pub device: Option<DeviceRequest<'r>>,
    pub eni: Option<EniRequest<'r>>,
    pub posture: VfioPosture,
    pub wc: &'r WcManifest,
    /// The state directories of this host's other owners; a device their
    /// mappings files record refuses.
    pub others: &'r [PathBuf],
}

/// Which VFIO postures this host may bind for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VfioPosture {
    /// Whether this host is on the no-IOMMU allowlist.
    pub allow_no_iommu: bool,
}

impl VfioPosture {
    /// The first string lists possible refusal causes; the second gives the corresponding remedies.
    pub fn refusal(self, program: &str, word: &str) -> (String, String) {
        let carried = match self.allow_no_iommu {
            true => "carries",
            false => "carries no",
        };
        let cause = format!(
            "one of these holds: the mount table cannot be read or fails its check; the IOMMU \
             class /sys/class/iommu or /sys/module/vfio/parameters/enable_unsafe_noiommu_mode \
             could not be read; the host has no guest IOMMU, and that parameter is not Y or the \
             command gives no {word}; the host has a guest IOMMU and the parameter reads Y; the \
             vfio-pci driver is not loaded. The command {carried} {word}"
        );
        let remedy = format!(
            "where a mount covers one of those entries or the mount table cannot be read or fails \
             its check, run {program} in the host's own mount namespace; otherwise load vfio-pci \
             where it is not loaded; a change of \
             /sys/module/vfio/parameters/enable_unsafe_noiommu_mode waits until every binding of \
             this host is released: on a host with a guest IOMMU whose parameter reads Y, set it \
             to N; on a host without one, set it to Y and give {word} only where the host stands \
             on the no-IOMMU allowlist, and bind nothing on any other such host"
        );
        (cause, remedy)
    }
}

/// The ENI's first check hands its second the record the bind writes and
/// what the resolution saw.
struct EniChecked {
    binding: EniBinding,
    seen: Sighting,
    mark: Marked,
}

/// A device's driver and override as last observed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceState {
    pub bdf: String,
    pub driver: Option<String>,
    pub driver_override: Option<String>,
}

/// The outcome of a release that removed its record.
///
/// THE RELEASE'S RECORD: inside the crate, `Binder::release_digested` returns
/// this outcome with the SHA-256 of the record the release consumed: the
/// digest, as 64 lowercase hexadecimal digits, of exactly the bytes the
/// release decoded under the owner lock, taken in the call that decoded
/// them, and of no earlier and no later read of the record. `release_kept`,
/// `release_expecting` and `release_identified` return the outcome without
/// the digest, and `release` returns neither.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Released {
    /// A device passed the release's check at each recorded address, and
    /// each such device has its recorded driver and override. If the record
    /// names an ENI, that ENI has its recorded network state.
    Restored,
    Skipped {
        left: Vec<Left>,
    },
    Cleared {
        /// The boot ID the record held.
        boot: String,
    },
}

type ReleaseRead = Result<(Released, String), io::Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    pub bdf: String,
    pub eni: bool,
    pub taken: bool,
}

/// `EarlierBoot` identifies the condition that prevented the release from
/// clearing a record from an earlier boot of this instance. [`BindError`]
/// prints it as `Mappings(Boot)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EarlierBoot {
    /// The recorded boot ID or the host's boot ID differs from the kernel's
    /// form: five groups of 8, 4, 4, 4 and 12 lowercase hexadecimal digits
    /// joined by hyphens.
    BootId,
    /// The device at the recorded address `bdf` fails the clear's device
    /// rule. The rule requires a PCI vendor and device pair the record
    /// admits, and the driver `kernel` both as the target of the device's
    /// driver link and as the record's original driver.
    Device {
        bdf: String,
        /// The kernel driver of the device's kind: `nvme` for the
        /// controller and `ena` for the ENI.
        kernel: &'static str,
        /// The original driver the record names for the device.
        recorded: String,
        /// The PCI pair read at the address. `None` means that the read of
        /// the vendor ID or of the device ID failed, as at an empty address.
        pci: Option<(u16, u16)>,
        /// The driver link read at the address. `None` means that the read
        /// of the link failed, and `Some(None)` means an absent link, the
        /// state of an unbound device.
        driver: Option<Option<String>>,
    },
    Serial {
        bdf: String,
        found: Result<String, IdentityError>,
    },
}

/// `OtherRecord` describes why another owner's mappings record blocks a bind or release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OtherRecord {
    /// The record belongs to the running boot and names a caller device's PCI address.
    Running,
    /// The record belongs to earlier boot `boot` and names the caller controller's serial or the caller ENI's ID.
    Named { boot: String, at: String },
    /// The record belongs to earlier boot `boot` and names the PCI address of a release's device whose `held` is
    /// `false`.
    Unheld { boot: String },
    /// The record has another instance's ID, or the record's or the host's boot ID is malformed; the record
    /// names a caller device's PCI address.
    Other,
}

/// What a release that names its record's identity read in the place of a
/// recorded device's identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unshown {
    /// The record states this serial, which is not the one that the volume of
    /// the record gives its controller.
    Recorded(String),
    /// The release read the device on this driver, `vfio-pci` or none, where it
    /// shows no serial and no MAC, and the record states no mark for it.
    Nothing(Option<String>),
    /// The look by the recorded volume's serial gave this address. The look
    /// goes by a class name, and the release read no serial at the address.
    At(String),
    /// The controller of the PCI function that the release holds open at the
    /// recorded address shows this serial. `None` stands where no serial was
    /// read of a controller on that function: its file could not be read, or
    /// the class name leads to a controller of another function.
    Serial(Option<String>),
    /// The look for the controller of the recorded volume ended with this
    /// refusal.
    Look(IdentityError),
}

/// `Consulted` is a caller's device in [`Binder::check_unrecorded`].
struct Consulted<'a> {
    bdf: &'a str,
    /// The controller's serial or the ENI's ID.
    name: &'a str,
    /// Each caller driver write at `bdf` reaches the device that carries `name`.
    held: &'a dyn Fn() -> bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Consult {
    Bind,
    Release,
    Clear,
}

/// [`Binder::bind_earlier`] returns the replaced record's boot ID followed by the mappings from the bind
/// operation.
pub type Rebound = (String, Mappings);

/// [`Binder::bind_earlier`] returns `EarlierRecord` when the record holds the running boot's ID or its
/// devices differ from `request`, and preserves the record byte for byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EarlierRecord {
    /// The record holds the running boot's ID.
    ThisBoot,
    /// The record and `request` identify different devices.
    Devices,
}

/// Why a bind or release refused or failed.
#[derive(Debug)]
pub enum BindError {
    /// An [`OwnerLock::acquire`] error, which is `WouldBlock` while a bind, release, or state-directory owner holds the owner lock, and carries [`LockOwnerRefusal`](super::LockOwnerRefusal) where the owner lock's file has another owner than the state directory; another bind, release, or driver holds a requested device's lock; or the device lock directory is a link, grants group or other users access, or has an owner other than the caller's effective user, read as the owner of `/proc/thread-self`; or another [`DeviceLock::acquire`] error, such as a failed read of `/proc/thread-self` or `AlreadyExists` for an existing non-directory entry at the lock directory path.
    /// The host's route-step lock (`RouteStepLock` in `lock.rs`) never answers as `Lock`: it waits for its holder,
    /// and an acquisition of it that fails is a [`Step`](Self::Step) of `network`.
    Lock(io::Error),
    /// Another owner's mappings record blocks the bind or release at `bdf`; `record` gives the reason.
    OtherOwner {
        bdf: String,
        state_dir: PathBuf,
        record: OtherRecord,
    },
    /// The first or the confirming lookup of another owner's mappings record
    /// finds an entry, and the read returns `NotFound`. `state_dir` is the
    /// path supplied in `others`.
    ///
    /// A release that its caller inside the crate gave an expected digest
    /// (`Binder::release_digested`) also returns it, with the binder's own
    /// state directory as `state_dir`, where the record it decoded under the
    /// owner lock has another SHA-256 (THE RELEASE'S RECORD). That release
    /// took no device lock, wrote no driver file, restored no network state
    /// and kept the record. No public call gives an expected digest, so
    /// `release`, `release_kept`, `release_expecting` and `kestrike-bind`
    /// return the variant for another owner's record alone.
    RecordChanged {
        state_dir: PathBuf,
    },
    Marked(BootMarkRefusal),
    /// The binder rejects a request that violates `rule` before checking devices.
    Root {
        state_dir: PathBuf,
        rule: RootRule,
    },
    /// The state directory holds an entry under the mappings record's name
    /// that is no symbolic link, and the requested bind was not performed:
    /// the refusal comes ahead of every check of a device and of every
    /// driver write. `state_dir` is the path the binder was given, and
    /// `requested_volume` the volume the refused request named, `None`
    /// where it named none, as a request of an ENI alone does. The refusal
    /// reads no record: the entry can record another device than the
    /// request's, or a bind that ended midway.
    AlreadyBound {
        state_dir: PathBuf,
        requested_volume: Option<String>,
    },
    /// The request names no device, or an ENI with no peers, with more than
    /// [`MAX_PEERS`], or with a peer that names no single station
    /// ([`one_station`]).
    Request,
    /// The write-combining kernel or modules failed their check; nothing moved after it.
    Wc(WcError),
    Identity(IdentityError),
    Eni(EniError),
    /// A bind that names an ENI could not hold the host's `ip` to the
    /// closed form's floor ([`Binder::admit_ip`]): the run of `ip -V`
    /// failed, or its line stands outside the form or names a version
    /// below the floor. The refusal comes ahead of every other `ip`
    /// process, every device lock and every driver write. It prints as
    /// the refusal's name, `Eni(Unverifiable("version"))`, and carries
    /// the error of the read for its caller: the run's own for a failed
    /// run, and the form's [`listing::Refusal`] for a line it refuses. The
    /// bind tool prints that error in the line of the refusal's cause.
    IpVersion(io::Error),
    /// A bind returns `Changed` when the request resolves to another
    /// controller after either in-use check grants its claim; when the
    /// device is off its kernel driver; when the controller, its driver or
    /// its override differs between the two checks; or when the ENI, its
    /// driver state or its network configuration differs from its first
    /// check. A bind also returns `Changed` when the device answers the
    /// count with a logical block size or a size in bytes other than the
    /// resolved controller's. A release's restore returns `Changed` when the device sits
    /// on a driver outside the set that release may unbind, or when the
    /// driver read fails.
    Changed,
    /// The mount table cannot be read or fails its check; the IOMMU class or
    /// the parameter `enable_unsafe_noiommu_mode` cannot be read or stands
    /// under a mount; `vfio-pci` is not loaded; or the VFIO mode contradicts
    /// the guest IOMMU or the allowlist.
    Posture,
    /// The device's IOMMU group holds anything but the device, its member
    /// listing cannot be read, or it is missing under a guest IOMMU. Only a
    /// listing whose open fails with `NotFound` represents an absent group.
    Group,
    /// The host's instance or boot ID is unreadable.
    Host,
    /// The mappings file is unreadable, malformed, or from another instance
    /// or boot; or another owner's given state directory, or the mappings
    /// file in it, is unreadable or malformed. A file that holds a
    /// well-formed value the read refuses is malformed here, under the
    /// field's name.
    Mappings(MappingsError),
    /// Release checks the PCI vendor and device IDs at the recorded address:
    /// a controller's must equal the recorded pair, which a row of the
    /// recorded kind must hold, and an ENI's must be a supported ENA pair.
    /// Release accepts three driver states there: unbound, bound to
    /// `vfio-pci`, or bound to the recorded original driver. A mismatch
    /// yields `NotRecorded` unless it occurs at the recorded controller's address, `ids` contains at least one PCI
    /// pair, and [`Host::function_left`] returns `true` for that address.
    NotRecorded(DeviceState),
    EarlierBoot(EarlierBoot),
    EarlierRecord(EarlierRecord),
    /// A release that named the volume it expects
    /// ([`Binder::release_expecting`]) read a record that names another
    /// volume, or none, as the record of an ENI alone does. `expected` is
    /// the volume the release named, in its `vol-` form where it has one,
    /// and `recorded` the volume the record names. The refusal follows the
    /// checks of the record's instance and boot and precedes every device
    /// lock, driver write and command, and it keeps the record.
    OtherVolume {
        expected: String,
        recorded: Option<String>,
    },
    /// A release that named the identity of its record
    /// ([`Binder::release_identified`]) read a record of another one: of
    /// another device, of one more or of one less. The refusal stands behind
    /// the checks of the record's instance, boot, manifest and original
    /// drivers and ahead of every device lock, and keeps the record.
    OtherIdentity {
        expected: Box<RecordIdentity>,
        recorded: Box<RecordIdentity>,
    },
    /// A release that named the identity of its record could not tell that
    /// the device in `state` is the record's: `shown` is what it read in the
    /// place of the recorded identity. The refusal precedes every driver
    /// write and keeps the record.
    Unidentified {
        state: DeviceState,
        shown: Unshown,
    },
    /// The ENI's device did not return under its MAC after release, so its network state was not restored.
    Network(DeviceState),
    Unmarked {
        bdf: String,
    },
    Exchanged {
        bdf: String,
    },
    /// A bind failed with the first error, and restoring the devices it moved failed with the second; the record stays for `--release`.
    Unrestored(Box<(BindError, BindError)>),
    /// The kernel refuses to open a recorded device's VFIO group file with
    /// `EBUSY`, as it does while a process holds that file or one of the
    /// group's devices, so its application still runs.
    VfioInUse,
    /// The VFIO group guard of a recorded device on `vfio-pci` cannot be
    /// verified, at the step named: `group` for its IOMMU group, `node` for
    /// the group device sysfs names and the file opened as it, `status` for
    /// the group's status.
    VfioGroup(&'static str),
    /// A driver step or the record's `mappings` step failed; `state` is the device's actual state afterwards.
    /// The `network` step also fails where a replay cannot take the host's
    /// route-step lock (`RouteStepLock` in `lock.rs`), or has waited 180
    /// seconds for it, behind the addresses and ahead of the route read:
    /// its error names the lock and its directory. A bind's `network` step
    /// fails the same way where the bind cannot take that lock, or has
    /// waited 180 seconds for it, ahead of its last capture of the ENI,
    /// with the ENI unmoved.
    Step {
        step: &'static str,
        error: Option<io::Error>,
        state: DeviceState,
    },
    EarlierKept {
        error: io::Error,
        state: DeviceState,
    },
}

impl BindError {
    /// The refusal alone. A step's error holds the device state read as the step failed, which a restore behind
    /// it changes, so a line that names the refusal behind a later failure takes this form.
    fn refusal(&self) -> String {
        match self {
            Self::Step {
                step,
                error: Some(error),
                ..
            } => format!("{step} failed: {error}"),
            Self::Step {
                step, error: None, ..
            } => format!("{step} did not take effect"),
            other => other.to_string(),
        }
    }
}

impl fmt::Display for BindError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Step { state, .. } => write!(f, "{}; device now {state:?}", self.refusal()),
            Self::EarlierKept { error, state } => {
                write!(f, "mappings failed: {error}; device now {state:?}")
            }
            Self::Identity(IdentityError::OpenFile(namespace)) => write!(
                f,
                "{self:?}: the kernel counts an open file of {namespace} or of one of its \
                 partitions that the check's readings did not show"
            ),
            Self::Identity(error) => write!(f, "identity: {error}"),
            Self::Lock(error) => write!(f, "Lock({error:?}): {error}"),
            Self::OtherOwner { bdf, state_dir, .. } => {
                let state_dir = escaped_path(state_dir);
                write!(
                    f,
                    "OtherOwner {{ bdf: {bdf:?}, state_dir: \"{state_dir}\" }}"
                )
            }
            Self::RecordChanged { state_dir } => {
                let state_dir = escaped_path(state_dir);
                write!(f, "RecordChanged {{ state_dir: \"{state_dir}\" }}")
            }
            Self::Marked(refusal) => write!(f, "Marked: {refusal}"),
            Self::Root { state_dir, rule } => {
                let state_dir = escaped_path(state_dir);
                write!(f, "Root({rule:?}) {{ state_dir: \"{state_dir}\" }}")
            }
            Self::AlreadyBound {
                state_dir,
                requested_volume,
            } => {
                let state_dir = escaped_path(state_dir);
                write!(
                    f,
                    "AlreadyBound: a mappings record exists in \"{state_dir}\"; the requested bind"
                )?;
                if let Some(volume) = requested_volume {
                    write!(f, " of volume {volume:?}")?;
                }
                f.write_str(" was not performed")
            }
            Self::Request => f.write_str("Request"),
            Self::Wc(error) => write!(f, "Wc({error})"),
            Self::Eni(error) => write!(f, "Eni({error:?})"),
            Self::IpVersion(_) => write!(f, "Eni({:?})", EniError::Unverifiable("version")),
            Self::Changed => f.write_str("Changed"),
            Self::Posture => f.write_str("Posture"),
            Self::Group => f.write_str("Group"),
            Self::Host => f.write_str("Host"),
            Self::Mappings(MappingsError::Io(error)) if StateDirRefusal::of(error).is_some() => {
                write!(f, "{error}")
            }
            Self::Mappings(MappingsError::Io(error)) => {
                write!(f, "Mappings(Io({error:?})): {error}")
            }
            Self::Mappings(error) => write!(f, "Mappings({error:?})"),
            Self::NotRecorded(state) => write!(f, "NotRecorded({state:?})"),
            Self::EarlierBoot(_) => f.write_str("Mappings(Boot)"),
            Self::EarlierRecord(unmet) => write!(f, "EarlierRecord({unmet:?})"),
            Self::OtherVolume { expected, recorded } => write!(
                f,
                "OtherVolume {{ expected: {expected:?}, recorded: {recorded:?} }}"
            ),
            Self::OtherIdentity { expected, recorded } => {
                let [expected, recorded] = [expected, recorded].map(ToString::to_string);
                write!(
                    f,
                    "OtherIdentity {{ expected: {expected:?}, recorded: {recorded:?} }}"
                )
            }
            Self::Unidentified { state, .. } => write!(f, "Unidentified({state:?})"),
            Self::Network(state) => write!(f, "Network({state:?})"),
            Self::Unmarked { bdf } => write!(f, "Unmarked {{ bdf: {bdf:?} }}"),
            Self::Exchanged { bdf } => write!(f, "Exchanged {{ bdf: {bdf:?} }}"),
            Self::Unrestored(pair) => write!(f, "Unrestored({pair:?})"),
            Self::VfioInUse => f.write_str("VfioInUse"),
            Self::VfioGroup(step) => write!(f, "VfioGroup({step:?})"),
        }
    }
}

impl std::error::Error for BindError {}

impl From<GroupError> for BindError {
    fn from(error: GroupError) -> Self {
        match error {
            GroupError::InUse => Self::VfioInUse,
            GroupError::Unverifiable(step) => Self::VfioGroup(step),
        }
    }
}

/// Which devices a restore may unbind from `vfio-pci`. No restore writes
/// the unbind file of any other driver: only another actor puts a device
/// there.
#[derive(Clone, Copy)]
enum VfioUnbind<'g> {
    /// Any: a failed bind restores the devices it moved itself, under the
    /// device locks it still holds. Given a `HeldDirectory` for a device,
    /// each write of the restore requires that the device's address still
    /// names that directory, and the restore returns `Changed` otherwise.
    Moved(&'g HeldDirectory),
    /// The devices whose VFIO group guard release holds.
    Guarded(&'g [&'g String], &'g HeldDirectory),
}

impl VfioUnbind<'_> {
    fn allows(self, bdf: &str, driver: &str) -> bool {
        driver == VFIO
            && match self {
                Self::Moved(_) => true,
                Self::Guarded(guarded, _) => guarded.iter().any(|held| *held == bdf),
            }
    }
}

/// The validation [`Binder::release`] applies before it restores a device;
/// `kestrike-inspect` prints it with every report.
pub const RELEASE_SCOPE: &str = "kestrike-bind release revalidates the recorded BDF, the host's \
instance and boot identity, the module manifest, the controller's PCI vendor and device ID against the \
record and the identity table of the recorded kind, the ENI's PCI vendor and device ID against the \
supported ENA IDs, the driver state, the network device of an ENI on its recorded driver against the recorded MAC, and the guards, and refuses a device at an address that another given owner's record names, unless that record is of an earlier boot and either names the release's own device or the release's own device is shown at that address, except that over a record of format 5 a device whose function has left its address, with none there or with a function of another mark, is passed over with no question to another record, and the release still opens each given owner's state directory and reads its record, also where it asks nothing of that record; a release leaves a device whose function has left its address, and whatever holds that address, as they are, restores the other devices and removes the record, and over a record of an earlier boot it restores no device and removes the record once the checks of that clear pass; a controller on \
vfio-pci reports no NVMe serial, so over a record of format 4 release identifies the volume by those facts \
alone, and over one of format 5 by the record's mark as well; a release with --record refuses a record of \
other devices than it names and, of a device that it is to restore over a record of the running boot, a controller \
whose recorded serial is not its volume's, a controller on nvme that is not shown to carry the recorded serial and, \
over a record of format 4, a device on vfio-pci or on no driver";

/// What a release's caller names of its record.
#[derive(Clone, Copy)]
enum Named<'n> {
    /// The volume, and whether the caller states that it was detached.
    Volume(&'n str, bool),
    Record(&'n RecordIdentity),
}

/// Binds and releases the configured controller and dataplane ENI.
pub struct Binder<K: Kernel> {
    pub host: Host,
    pub kernel: K,
    pub state_dir: PathBuf,
}

/// The mappings file under `state_dir`.
pub fn mappings_path(state_dir: &Path) -> PathBuf {
    state_dir.join(MAPPINGS_NAME)
}

pub fn escaped_path(path: &Path) -> impl fmt::Display + '_ {
    use std::os::unix::ffi::OsStrExt as _;
    path.as_os_str().as_bytes().escape_ascii()
}

pub fn shell_word(path: &Path) -> Option<String> {
    let plain = |text: &str| {
        !text.is_empty()
            && (text.bytes())
                .all(|byte| byte.is_ascii_alphanumeric() || b"/._-+:@%=,".contains(&byte))
    };
    let text = path.to_str()?;
    if !text.is_ascii() || text.chars().any(char::is_control) {
        return None;
    }
    Some(match plain(text) {
        true => text.to_owned(),
        false => format!("'{}'", text.replace('\'', r"'\''")),
    })
}

/// Checks that only root or `owner` can write `state_dir` or any directory
/// above it, or retarget a link on the way to it, so no other user can swap
/// in a planted lock or mappings file between this check and the opens
/// beneath the directory. Every entry the resolution of `state_dir` opens,
/// a link inside another link's target and the directories above it
/// included, must be owned by root or `owner`, and every directory among
/// them writable by neither group nor others. The kernel reports every owner
/// that the caller's user namespace leaves unmapped as the overflow user ID
/// of `/proc/sys/kernel/overflowuid`, so the check rejects an owner that
/// reads as that ID even when the ID equals root or `owner`.
///
/// Each of those entries must also stand on a file system of a type that
/// [`PathFault::FileSystem`] lists, read through the entry's own descriptor.
/// A link is judged by the file system of the directory that holds it. An
/// entry of a process file system is refused as [`PathFault::Proc`], ahead
/// of its owner and its mode: such a path leads to another directory for
/// another process.
///
/// The walk judges each entry on the descriptor it opened for that entry,
/// before it opens anything below the entry or reads a link's text, so a
/// refusal names the first entry on the way from the root that fails the
/// check, and the walk opens nothing behind that entry. A relative path is
/// walked from the root through the working directory, so the check judges
/// each ancestor of the working directory as well.
///
/// # Errors
///
/// Returns the path of the entry that fails the check, and `state_dir`
/// itself where its resolution cannot be completed or the overflow user ID
/// cannot be read. A component of `state_dir` is named as `state_dir`
/// spells it, and every other entry by its resolved path.
pub fn private_state_dir(state_dir: &Path, owner: u32) -> Result<(), PathBuf> {
    private_held(state_dir, owner).map(drop)
}

/// Checks `state_dir` as [`private_state_dir`] does and returns the descriptor of the entry its walk ended
/// at: an `O_PATH` descriptor of a directory or of another entry that is no link, which the walk judged. It
/// is the entry the walk judged last, but for a path that ends in a link whose text names the directory that
/// holds it, as `.` does: the walk judges
/// that link last and returns the directory that holds it, which it judged ahead of the link. What a caller
/// looks up below that descriptor stands in the judged entry, whatever `state_dir` names behind the walk.
/// The walk says nothing of what the kernel resolves `state_dir` to: a caller that acts below the
/// descriptor holds it against the kernel's answer for the same spelling ([`reached`]).
pub(crate) fn private_held(state_dir: &Path, owner: u32) -> Result<File, PathBuf> {
    let trusted = Trusted::read(owner).map_err(|_| state_dir.to_owned())?;
    let walked = trusted.judged(state_dir);
    walked.map(|(_, held)| held).map_err(|refused| refused.path)
}

/// Checks `state_dir` as [`private_state_dir`] does and returns its
/// canonical form: the resolved path of the entry the walk ended at.
#[cfg(any(test, kestrike_lab))]
pub(crate) fn private_canonical(state_dir: &Path, owner: u32) -> Result<PathBuf, PathBuf> {
    let trusted = Trusted::read(owner).map_err(|_| state_dir.to_owned())?;
    trusted.canonical(state_dir).map_err(|refused| refused.path)
}

/// The owners the state-directory rule trusts: root and `owner`, each only
/// where it differs from the kernel's overflow user ID.
#[derive(Clone, Copy)]
pub(crate) struct Trusted {
    owner: u32,
    overflow: u32,
}

impl Trusted {
    pub(crate) fn read(owner: u32) -> io::Result<Self> {
        let overflow = super::lock::overflow_uid()?;
        Ok(Self { owner, overflow })
    }

    /// Each walk reuses the overflow UID that `Trusted::read` captured.
    pub(crate) fn canonical(self, state_dir: &Path) -> Result<PathBuf, Untrusted> {
        self.judged(state_dir).map(|(path, _)| path)
    }

    /// The walk of [`private_state_dir`] over `state_dir`: the resolved path of the entry it ended at, and the
    /// descriptor the walk opened for that entry and judged.
    pub(crate) fn judged(self, state_dir: &Path) -> Result<(PathBuf, File), Untrusted> {
        judged_walk(state_dir, |component, opened| {
            self.private(component, opened)
        })
    }

    /// `opened` holds the file system type and the metadata the walk read from one descriptor of the entry it
    /// names `component`, a symlink included, so both checks examine the same object even if the
    /// path changes. `fstatfs` on a symlink's `O_PATH` descriptor reports the
    /// file system of the directory that holds the link.
    ///
    /// An entry of a process file system is refused ahead of its owner and its mode. It is told by the type
    /// its descriptor reports and, where that type reads otherwise, by the text `/proc` at the head of its
    /// name or of its resolved path. A step of the walk that failed is returned ahead of both, with its
    /// error: a spelling says nothing of an entry the walk could not examine.
    fn private(self, component: &Path, opened: Result<&Entry, Untrusted>) -> Result<(), Untrusted> {
        let refused = |fault| Untrusted::at(component, fault);
        let Entry {
            path, meta, kind, ..
        } = opened?;
        let spelled = component.starts_with("/proc") || path.starts_with("/proc");
        if spelled || *kind == libc::PROC_SUPER_MAGIC {
            return Err(refused(PathFault::Proc));
        }
        if !local_fs::local(*kind) {
            return Err(refused(PathFault::FileSystem(*kind)));
        }
        let uid = meta.uid();
        if !self.admits(uid) {
            return Err(refused(match uid == self.overflow {
                true => PathFault::Overflow(uid),
                false => PathFault::Owner(uid),
            }));
        }
        if !meta.file_type().is_symlink() && meta.mode() & 0o022 != 0 {
            return Err(refused(PathFault::Writable(meta.mode() & 0o7777)));
        }
        Ok(())
    }

    pub(crate) fn admits(self, uid: u32) -> bool {
        uid != self.overflow && (uid == 0 || uid == self.owner)
    }

    /// Makes the directory `name` with mode `0o700` as an entry of `above`, a directory this rule judged and
    /// the caller holds, and syncs `above`, so that a power cut keeps the name ahead of the first record in
    /// the directory. Where the sync fails, `made` asks for the removal of the empty directory and returns
    /// the sync's error. A directory whose removal fails as well stands with no sync of its name, and the
    /// next call takes it as standing and syncs `above` again.
    ///
    /// `made` returns the entry, opened below `above` with no link followed, once the rule admits it on
    /// that descriptor. `level` is the path a refusal names the entry by.
    ///
    /// An entry can stand under `name` by then, as behind a `..` detour that leads the path back to a
    /// standing level. Whatever the creation answers there, `made` has the kernel resolve `level`
    /// ([`followed`]), as a creation by the path asks what stands. Where the kernel reaches a directory, the
    /// rule's walk judges `level` by its path, as it judges the nearest existing ancestor, and `made` returns
    /// the directory that walk ended at, which the kernel's pin holds to be the same place ([`met`]). A walk
    /// that fails there returns its own refusal, with the error of a step that failed. Where the kernel
    /// reaches no directory, the creation's error stands: for an entry of another kind, for a link with no
    /// target, and for a link that the kernel follows for nobody, whose target the walk would reach. A
    /// lookup that fails otherwise ([`reaches_nothing`]), as one that may not search a directory on the
    /// way, and a failed read of the pin's kind, say nothing of what stands there, and `made` returns that
    /// error as a read that failed.
    ///
    /// `made` syncs `above` for a level that stands as well: a call that made the level can have ended
    /// ahead of its sync, and the caller writes its first record in the level it is given. Nothing is
    /// removed where the open or the sync of `above` fails there. The call made nothing, so the fault is no
    /// creation's: the error returns as a read that failed, under the path of the directory above `level`
    /// ([`above_of`]).
    fn made(self, above: &File, name: &OsStr, level: &Path) -> io::Result<File> {
        let unmade = |error| {
            let fault = StateDirFault::Create(error);
            io::Error::from(StateDirRefusal::new(level.to_owned(), fault))
        };
        let unread = |error| level_refused(Untrusted::unexamined(level, PathFault::Unread, error));
        let parent = HeldDirectory::duplicate(above.as_fd()).map_err(unmade)?;
        if let Err(error) = parent.make_directory(name, 0o700) {
            // The walk below holds its own descriptors beside the kernel's pin.
            drop(parent);
            let pin = match followed(level, Last::Followed) {
                Ok(pin) => pin,
                Err(lookup) if reaches_nothing(&lookup) => return Err(unmade(error)),
                Err(lookup) => return Err(unread(lookup)),
            };
            if !examined(pin.metadata()).map_err(unread)?.is_dir() {
                return Err(unmade(error));
            }
            let (_, stands) = self.judged(level).map_err(level_refused)?;
            met(&pin, &stands).map_err(unread)?;
            drop(pin);
            let unsynced = |error| {
                level_refused(Untrusted::unexamined(
                    above_of(level),
                    PathFault::Unread,
                    error,
                ))
            };
            let parent = HeldDirectory::duplicate(above.as_fd()).map_err(unsynced)?;
            Mappings::sync_in(&parent).map_err(unsynced)?;
            return Ok(stands);
        }
        Mappings::sync_in(&parent).map_err(|error| {
            let _ = parent.remove_directory(name);
            unmade(error)
        })?;
        let pin = libc::O_PATH | libc::O_NOFOLLOW | libc::O_DIRECTORY;
        let held = examined(entry_of(above, name, pin)).map_err(unread)?;
        let opened = Opened::Named(level.as_os_str());
        let meta = examined(opened.read("fstat", || held.metadata())).map_err(unread)?;
        let kind = examined(opened.read("fstatfs", || file_system_type(held.as_fd())));
        let entry = Entry {
            path: level.to_owned(),
            meta,
            kind: kind.map_err(unread)?,
            link: None,
        };
        self.private(level, Ok(&entry)).map_err(level_refused)?;
        Ok(held)
    }

    /// The directory a caller takes for `path`, to make an entry in it: the entry the rule's walk of `path`
    /// ended at, which the kernel resolves the same spelling to ([`reached`]). The walk alone passes what
    /// the kernel does not reach by that spelling: the target of a link that the kernel follows for nobody,
    /// and, for a relative path, a directory under the text of the working directory that is not the
    /// kernel's working directory.
    fn taken(self, path: &Path) -> io::Result<File> {
        let (_, held) = self.judged(path).map_err(level_refused)?;
        let unread = |error| level_refused(Untrusted::unexamined(path, PathFault::Unread, error));
        reached(path, Last::Followed, &held).map_err(unread)?;
        Ok(held)
    }
}

/// Whether `entry` is an entry that an owner the caller trusts owns and
/// that no other user can write: `trusted` admits its owner, and neither
/// its group nor others hold a write bit of it.
pub(crate) fn owned(entry: &fs::Metadata, trusted: Trusted) -> bool {
    trusted.admits(entry.uid()) && entry.mode() & 0o022 == 0
}

/// The name a missing `level` is made under: its last component, where the spelling holds no `.` behind it.
/// The kernel makes no directory under a spelling that ends in `.`: it answers for the entry behind the `.`,
/// which a missing level lacks. `None` for such a spelling, and for one that ends in `..` or names the root:
/// the rule's walk judges that level by its path and makes nothing.
fn made_name(level: &Path) -> Option<&OsStr> {
    let name = level.file_name()?;
    let spelled = level.as_os_str().as_bytes();
    let end = spelled.iter().rposition(|byte| *byte != b'/')?;
    spelled[..=end].ends_with(name.as_bytes()).then_some(name)
}

/// The spelling of the directory above `path`: `.` for a bare name, and `path` itself where it has none.
fn above_of(path: &Path) -> &Path {
    match path.parent() {
        Some(above) if above.as_os_str().is_empty() => Path::new("."),
        Some(above) => above,
        None => path,
    }
}

/// Whether `lookup`, the error of the kernel's resolution of a spelling, answers that the spelling leads to
/// no entry: a name is missing (`ENOENT`), an entry on the way is no directory (`ENOTDIR`), a link is
/// followed for nobody (`ELOOP`), or a name on the way is longer than its file system holds
/// (`ENAMETOOLONG`). Any other error is a lookup that failed and tells nothing of what stands there: `EIO`,
/// a lack of descriptors, and `EACCES`, by which the kernel says that this caller may not search a
/// directory on the way and nothing of what stands behind it.
///
/// A spelling that the kernel declines for its whole length answers `ENAMETOOLONG` as well and says nothing
/// of an entry. No caller asks here of such a spelling: [`prepare_state_dir`] and [`make_state_dir`] read
/// the level by its spelling first and refuse that error there as a read that failed.
fn reaches_nothing(lookup: &io::Error) -> bool {
    matches!(
        lookup.raw_os_error(),
        Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP | libc::ENAMETOOLONG)
    )
}

impl Trusted {
    pub(crate) fn of_held(directory: &HeldDirectory) -> io::Result<Self> {
        Self::read(directory.metadata()?.uid())
    }

    /// `ruled` gives `read` a metadata check that applies [`owned`] with `self`. The callback supplies the
    /// metadata; `ruled` uses `named` as the error path.
    ///
    /// # Errors
    ///
    /// A failed check takes precedence over the result of `read`: `ruled` then returns `Io` of kind
    /// `InvalidData` carrying [`Unruled`]. Otherwise, `ruled` returns that result.
    pub(crate) fn ruled<T>(
        self,
        named: &Path,
        read: impl FnOnce(&dyn Fn(&fs::Metadata) -> bool) -> Result<T, MappingsError>,
    ) -> Result<T, MappingsError> {
        let failed = Cell::new(None);
        let rule = |entry: &fs::Metadata| {
            let admits = owned(entry, self);
            if !admits {
                failed.set(Some((entry.uid(), entry.mode() & 0o7777)));
            }
            admits
        };
        let record = read(&rule);
        match failed.take() {
            Some((owner, mode)) => {
                let path = named.to_owned();
                Err(MappingsError::Io(Unruled { path, owner, mode }.into()))
            }
            None => record,
        }
    }

    /// On success, `of_directory` trusts root and the state directory's `owner` for its mappings record.
    ///
    /// # Errors
    ///
    /// `of_directory` propagates the `io::Error` from `Self::read(owner)`. The inner error is `Overflow` for
    /// an `owner` equal to the overflow user ID. Otherwise, group or other write permission yields
    /// `Writable(mode & 0o7777)`.
    pub(crate) fn of_directory(owner: u32, mode: u32) -> io::Result<Result<Self, PathFault>> {
        let trusted = Self::read(owner)?;
        Ok(if owner == trusted.overflow {
            Err(PathFault::Overflow(owner))
        } else if mode & 0o022 != 0 {
            Err(PathFault::Writable(mode & 0o7777))
        } else {
            Ok(trusted)
        })
    }
}

/// The payload of the error [`Trusted::ruled`] returns for a failed check: the path it was given, and the
/// owner and permission bits of the metadata the check refused.
#[derive(Clone, PartialEq, Eq)]
pub struct Unruled {
    pub path: PathBuf,
    pub owner: u32,
    pub mode: u32,
}

impl Unruled {
    /// Returns the refusal when `error` directly wraps an `Unruled`.
    pub fn of(error: &io::Error) -> Option<&Self> {
        error.get_ref()?.downcast_ref()
    }
}

impl fmt::Debug for Unruled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { path, owner, mode } = self;
        let path = escaped_path(path);
        write!(
            f,
            "Unruled {{ path: \"{path}\", owner: {owner}, mode: {mode:04o} }}"
        )
    }
}

impl fmt::Display for Unruled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { path, owner, mode } = self;
        let path = escaped_path(path);
        write!(
            f,
            "the mappings record \"{path}\" is user {owner}'s, with mode {mode:04o}: the tool acts on a record that root or its state directory's owner owns and no other user can write"
        )
    }
}

impl std::error::Error for Unruled {}

impl From<Unruled> for io::Error {
    fn from(refusal: Unruled) -> Self {
        io::Error::new(io::ErrorKind::InvalidData, refusal)
    }
}

/// `PathFault` names the check an entry on the way to a state directory
/// failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathFault {
    /// The walk failed to open the entry, determine its file system type, or
    /// read its metadata; or a making over a level that stands failed to
    /// open or sync the entry, which is the directory above that level.
    Unread,
    /// `FileSystem` carries the `f_type` that `fstatfs` reported for an
    /// entry whose type is outside the walk's list: tmpfs, ext2/3/4, XFS,
    /// Btrfs, F2FS, bcachefs and overlayfs.
    FileSystem(i64),
    /// Carries the entry's UID. The walk rejects the overflow UID and
    /// otherwise accepts UID 0 or the configured owner UID.
    Owner(u32),
    /// `Overflow` carries the entry's UID, which equals the overflow UID. The
    /// kernel reports that UID for an owner outside the caller's UID mapping,
    /// and for an owner whose mapped UID equals the overflow UID.
    Overflow(u32),
    /// The permission bits of an entry that grants its group or others write
    /// permission.
    Writable(u32),
    /// The walk failed to resolve the path's canonical form, the current
    /// directory or a link's target, or passed more links than the kernel
    /// follows.
    Unresolved,
    /// `Proc` names an entry of a process file system, which the walk refuses ahead of the entry's owner
    /// and mode: an entry whose descriptor reports that file system's type, or one whose name or resolved
    /// path begins with `/proc`.
    Proc,
}

/// The entry a state-directory walk refused, with the check it failed.
pub(crate) struct Untrusted {
    pub(crate) path: PathBuf,
    pub(crate) fault: PathFault,
    /// `cause` holds the error of the call that failed to examine `path`.
    /// It is `None` when `path` fails a rule.
    pub(crate) cause: Option<io::Error>,
}

impl Untrusted {
    fn at(path: &Path, fault: PathFault) -> Self {
        Self {
            path: path.to_owned(),
            fault,
            cause: None,
        }
    }

    fn unexamined(path: &Path, fault: PathFault, error: io::Error) -> Self {
        Self {
            path: path.to_owned(),
            fault,
            cause: Some(error),
        }
    }
}

/// `StateDirFault` says why [`prepare_state_dir`] refused a path.
#[derive(Debug)]
pub enum StateDirFault {
    Untrusted(PathFault),
    Unexamined(PathFault, io::Error),
    Create(io::Error),
}

/// The payload of each `io::Error` that [`prepare_state_dir`] returns for a
/// path it refused. For `Untrusted`, `Display` prints the path and a fixed
/// ownership, write-permission, and file-system requirement. For `Create`,
/// it displays the underlying error.
#[derive(Debug)]
pub struct StateDirRefusal {
    path: PathBuf,
    fault: StateDirFault,
    held: Option<(u32, u32)>,
}

impl StateDirRefusal {
    pub fn new(path: PathBuf, fault: StateDirFault) -> Self {
        let held = None;
        Self { path, fault, held }
    }

    pub fn held_by(mut self, owner: u32, mode: u32) -> Self {
        self.held = Some((owner, mode & 0o7777));
        self
    }

    /// The owner and the permission bits of the refused directory, where the check read both.
    pub fn held(&self) -> Option<(u32, u32)> {
        self.held
    }

    /// Returns the refusal when `error` directly wraps a `StateDirRefusal`.
    pub fn of(error: &io::Error) -> Option<&Self> {
        error.get_ref()?.downcast_ref()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn fault(&self) -> &StateDirFault {
        &self.fault
    }
}

impl fmt::Display for StateDirRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.fault {
            StateDirFault::Untrusted(_) => write!(
                f,
                "{} must be root's or the owner's, writable by them alone, on a local file system type",
                escaped_path(&self.path)
            ),
            StateDirFault::Unexamined(_, error) => {
                write!(f, "{}: {error}", escaped_path(&self.path))
            }
            StateDirFault::Create(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for StateDirRefusal {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.fault {
            StateDirFault::Untrusted(_) => None,
            StateDirFault::Unexamined(_, error) | StateDirFault::Create(error) => Some(error),
        }
    }
}

impl From<StateDirRefusal> for io::Error {
    fn from(refusal: StateDirRefusal) -> Self {
        let kind = match &refusal.fault {
            StateDirFault::Untrusted(_) => io::ErrorKind::PermissionDenied,
            StateDirFault::Unexamined(_, error) | StateDirFault::Create(error) => error.kind(),
        };
        io::Error::new(kind, refusal)
    }
}

#[cfg(test)]
thread_local! {
    /// Each test thread can override file-system detection independently.
    pub(crate) static STAND_IN_TYPE: Cell<Option<TypeReader>> = const { Cell::new(None) };
}

#[cfg(test)]
pub(crate) type TypeReader = fn(BorrowedFd<'_>) -> io::Result<local_fs::Magic>;

#[cfg(test)]
type EntryHook = Box<dyn FnMut(&Path)>;

#[cfg(test)]
thread_local! {
    pub(crate) static OPENED: std::cell::RefCell<Option<EntryHook>> =
        const { std::cell::RefCell::new(None) };
}

/// `file_system_type` reads the type of the file system that holds `held`'s object with `fstatfs`; on a test
/// thread with [`STAND_IN_TYPE`] set, the stand-in answers in its place.
pub(super) fn file_system_type(held: BorrowedFd<'_>) -> io::Result<local_fs::Magic> {
    #[cfg(test)]
    if let Some(stand_in) = STAND_IN_TYPE.get() {
        return stand_in(held);
    }
    local_fs::type_of(held)
}

#[cfg(test)]
thread_local! {
    /// `EIO_AFTER` counts the calls that [`examined`] passes on this test thread before one answers `EIO`.
    pub(crate) static EIO_AFTER: Cell<Option<usize>> = const { Cell::new(None) };
}

/// `examined` returns `answer`. On a test thread with [`EIO_AFTER`] at zero, `examined` clears it and returns `EIO`.
fn examined<T>(answer: io::Result<T>) -> io::Result<T> {
    #[cfg(test)]
    match EIO_AFTER.get() {
        Some(0) => {
            EIO_AFTER.set(None);
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        Some(left) => EIO_AFTER.set(Some(left - 1)),
        None => {}
    }
    answer
}

#[cfg(test)]
thread_local! {
    /// The errno that the kernel's next resolution of a spelling behind the walk answers on this test thread,
    /// in the kernel's place. A mount that follows no link answers `ELOOP` for a spelling through a link.
    pub(crate) static UNFOLLOWED: Cell<Option<i32>> = const { Cell::new(None) };
    /// The spellings that the kernel's resolution declines on this test thread, each with the errno it
    /// answers, in the kernel's place. Every other spelling is resolved as it stands, so a case names each
    /// spelling through one link, as a mount that follows no link declines them.
    pub(crate) static DECLINED: RefCell<Vec<(PathBuf, i32)>> = const { RefCell::new(Vec::new()) };
    /// The text that the walk of a relative path takes for the working directory on this test thread, in the
    /// place of the kernel's answer: the name of a directory that covers the working directory's name, as a
    /// mount over that name gives it.
    pub(crate) static WORKING: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// The text of the working directory, from which the walk of a relative path starts. On a test thread with
/// [`WORKING`] set, the stand-in answers in the kernel's place.
fn working() -> io::Result<PathBuf> {
    #[cfg(test)]
    if let Some(text) = WORKING.with_borrow(Clone::clone) {
        return Ok(text);
    }
    std::env::current_dir()
}

/// What [`followed`] has the kernel do with a link at the end of its spelling.
#[derive(Clone, Copy)]
pub(crate) enum Last {
    /// The kernel follows the link, as it does under a directory's spelling.
    Followed,
    /// The kernel stops at the link, as an open of the spelling with `O_NOFOLLOW` does.
    Unfollowed,
}

/// `followed` has the kernel resolve `spelled` once, as it stands, and returns a pin of the entry the kernel
/// reached: an `O_PATH` descriptor, which opens nothing of the entry. The walk reads each link's text itself
/// and opens each name alone, so it passes a spelling that the kernel declines: one through a link on a
/// mount with `nosymfollow`, one longer than the kernel takes, one with a `.` behind a directory the caller
/// may not search. For such a spelling `followed` returns the lookup's error.
///
/// A lookup that succeeds says that the kernel resolves the spelling to some entry, and nothing of the entry
/// a walk ended at: a caller that goes on with a walk's descriptor holds the pin against it ([`reached`]).
pub(crate) fn followed(spelled: &Path, last: Last) -> io::Result<File> {
    #[cfg(test)]
    if let Some(errno) = UNFOLLOWED.take() {
        return Err(io::Error::from_raw_os_error(errno));
    }
    #[cfg(test)]
    if let Some(errno) = DECLINED.with_borrow(|declined| {
        let named = declined.iter().find(|(named, _)| named == spelled);
        named.map(|(_, errno)| *errno)
    }) {
        return Err(io::Error::from_raw_os_error(errno));
    }
    match last {
        // `O_DIRECTORY` makes the kernel trigger an automount at the end of the spelling, as the walk's open
        // of each entry does. An end that is no directory answers `ENOTDIR` there and is pinned as it is.
        Last::Followed => match opened_path(spelled, libc::O_PATH | libc::O_DIRECTORY, 0) {
            Err(error) if error.raw_os_error() == Some(libc::ENOTDIR) => {
                opened_path(spelled, libc::O_PATH, 0)
            }
            pinned => pinned,
        },
        Last::Unfollowed => opened_path(spelled, libc::O_PATH | libc::O_NOFOLLOW, 0),
    }
}

/// Holds the kernel's `pin` of a spelling ([`followed`]) against `held`, the entry a walk ended at: the two
/// are one place, of one mount, device and inode ([`Place`](super::held_directory::Place)).
///
/// # Errors
///
/// `ESTALE` where they are two places, the errno the walk answers for a `..` that reaches another directory
/// than the one it descended through, and the error of a place's read.
fn met(pin: &File, held: &File) -> io::Result<()> {
    match same_place(pin, held)? {
        true => Ok(()),
        false => Err(io::Error::from_raw_os_error(libc::ESTALE)),
    }
}

/// `reached` has the kernel resolve `spelled` once ([`followed`]) and holds its answer against `held`, the
/// entry a walk of the same spelling ended at ([`met`]). A caller that acts below `held` asks here ahead of
/// the act: the directory it acts in is then the one the kernel resolves the spelling to at that moment,
/// and not only one that the walk's own reading of each link reached. `reached` returns the kernel's pin.
///
/// # Errors
///
/// The lookup's error for a spelling the kernel declines, and the errors of [`met`], `ESTALE` where the
/// kernel resolves the spelling to another place than `held`.
pub(crate) fn reached(spelled: &Path, last: Last, held: &File) -> io::Result<File> {
    let pin = followed(spelled, last)?;
    met(&pin, held)?;
    #[cfg(test)]
    super::replay_control::act_ahead_of("held");
    Ok(pin)
}

/// `path` is `/` for the root and the resolved parent's path joined with the name for each child. The walk
/// reads `meta` and `kind` from the descriptor it opened for the entry. `link` holds that descriptor of a link
/// until the walk reads the link's text from it.
struct Entry {
    path: PathBuf,
    meta: fs::Metadata,
    kind: local_fs::Magic,
    link: Option<File>,
}

/// `opened` holds every entry one walk opened, in order. `chain` indexes the resolved entries from the root to
/// the current one, and `current` is the descriptor of the chain's last entry.
#[derive(Default)]
struct Resolution {
    opened: Vec<Entry>,
    chain: Vec<usize>,
    current: Option<File>,
    links: u32,
}

impl Resolution {
    /// `take` returns an index into `opened`. A root component resets `chain` to the root. `take` opens each
    /// named child through the descriptor of `chain`'s last entry.
    fn take(&mut self, name: &OsStr) -> io::Result<usize> {
        let not_a_directory = || io::Error::from_raw_os_error(libc::ENOTDIR);
        let pin = libc::O_PATH | libc::O_NOFOLLOW;
        match Path::new(name).components().next() {
            Some(Component::RootDir) => {
                let path = PathBuf::from("/");
                self.current = None;
                self.chain.clear();
                let held = examined(opened_path(&path, pin | libc::O_DIRECTORY, 0))?;
                return self.enter(path, held);
            }
            Some(Component::Normal(name)) => {
                let above = self.current.as_ref().ok_or_else(not_a_directory)?;
                // `O_DIRECTORY` makes the kernel trigger an automount at the entry, as it does for a name
                // with more of the path behind it. On `ENOTDIR` or `ELOOP`, `take` retries with `pin` so it
                // can open a non-directory child, including a symlink.
                let held = match examined(entry_of(above, name, pin | libc::O_DIRECTORY)) {
                    Err(error)
                        if matches!(error.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP)) =>
                    {
                        examined(entry_of(above, name, pin))?
                    }
                    opened => opened?,
                };
                let above = self.chain.last().ok_or_else(not_a_directory)?;
                return self.enter(self.opened[*above].path.join(name), held);
            }
            Some(parent) => {
                let at = self.chain.last().ok_or_else(not_a_directory)?;
                if !self.opened[*at].meta.is_dir() {
                    return Err(not_a_directory());
                }
                if let (Component::ParentDir, [.., above, _]) = (parent, &self.chain[..]) {
                    let above = &self.opened[*above];
                    let below = self.current.as_ref().ok_or_else(not_a_directory)?;
                    let held = examined(parent_of(below))?;
                    let opened = Opened::Named(above.path.as_os_str());
                    let reached = examined(opened.read("fstat", || held.metadata()))?;
                    // `..` must reach the inode the walk descended through, whose ancestors `chain` holds.
                    if (reached.dev(), reached.ino()) != (above.meta.dev(), above.meta.ino()) {
                        return Err(io::Error::from_raw_os_error(libc::ESTALE));
                    }
                    let path = above.path.clone();
                    self.chain.truncate(self.chain.len() - 2);
                    return self.enter(path, held);
                }
            }
            None => {}
        }
        self.chain.last().copied().ok_or_else(not_a_directory)
    }

    fn enter(&mut self, path: PathBuf, held: File) -> io::Result<usize> {
        let opened = Opened::Named(path.as_os_str());
        let meta = examined(opened.read("fstat", || held.metadata()))?;
        #[cfg(test)]
        OPENED.with_borrow_mut(|hook| hook.iter_mut().for_each(|hook| hook(&path)));
        let kind = examined(opened.read("fstatfs", || file_system_type(held.as_fd())))?;
        let mut link = None;
        if meta.file_type().is_symlink() {
            link = Some(held);
        } else {
            self.chain.push(self.opened.len());
            self.current = Some(held);
        }
        self.opened.push(Entry {
            path,
            meta,
            kind,
            link,
        });
        Ok(self.opened.len() - 1)
    }

    /// The text of the link at `at`, read once from the descriptor the walk opened for the link, and `None`
    /// for an entry that is no link or whose text the walk has read. A link past the
    /// [`LINKS_FOLLOWED`] the kernel follows answers `ELOOP` with no read.
    fn target(&mut self, at: usize) -> Option<io::Result<PathBuf>> {
        let link = self.opened[at].link.take()?;
        self.links += 1;
        if self.links > LINKS_FOLLOWED {
            return Some(Err(io::Error::from_raw_os_error(libc::ELOOP)));
        }
        let opened = Opened::Named(self.opened[at].path.as_os_str());
        Some(examined(opened.read("readlink", || link_target(&link))))
    }
}

/// `judged_walk` returns the canonical form of `state_dir` and the descriptor its resolution ends at, when
/// `check` admits every entry the walk opens.
///
/// The walk opens each named child through its resolved parent's descriptor, with no link followed, and has
/// `check` judge the entry by what the walk read from that descriptor before it takes another step: before it
/// opens a child of the entry, and before it reads the text of an entry that is a link, which it reads through
/// the link's own descriptor and walks itself. A refusal therefore names the first entry on the way that
/// `check` refuses, and the returned descriptor ends the chain `check` admitted.
///
/// A relative `state_dir` is walked from the root through the text of the working directory, so `check`
/// judges each ancestor of the working directory as well, and the working directory is not held: the walk's
/// end is held to the kernel's working directory only where a caller asks the kernel of the same spelling
/// ([`reached`]). For a
/// last link whose text names the directory that holds it, as `.` does, the directory returned is not the
/// entry `check` judged last: that entry is
/// the link, and the walk returns the directory that holds it, which `check` judged ahead of the link.
///
/// `check` is given a component of `state_dir` under the spelling `state_dir` gives it, the path up to and
/// including that component, and every other entry, a component of the working directory or of a link's
/// text, under its resolved path. Where a step fails, `check` is asked of `state_dir` with the step's error
/// while a component of `state_dir` is still unopened.
fn judged_walk(
    state_dir: &Path,
    check: impl Fn(&Path, Result<&Entry, Untrusted>) -> Result<(), Untrusted>,
) -> Result<(PathBuf, File), Untrusted> {
    fn unfollowed(path: &Path) -> impl Iterator<Item = (OsString, bool)> + '_ {
        let components = path.components().rev();
        components.map(|component| (component.as_os_str().to_owned(), false))
    }
    let unresolved = || Untrusted::at(state_dir, PathFault::Unresolved);
    let unexamined = |fault, error| Untrusted::unexamined(state_dir, fault, error);
    let spelled: Vec<&OsStr> = state_dir.components().map(Component::as_os_str).collect();
    let last = spelled.last().ok_or_else(unresolved)?;
    let trailing = !state_dir.as_os_str().as_bytes().ends_with(last.as_bytes());
    // `given[n]` is `state_dir` up to and including its component `n`, as `state_dir` spells it.
    let mut given: Vec<&Path> = state_dir.ancestors().collect();
    given.retain(|ancestor| !ancestor.as_os_str().is_empty());
    given.reverse();
    let mut pending: Vec<(OsString, bool)> = Vec::new();
    pending.extend(trailing.then(|| (OsString::from("."), true)));
    pending.extend(spelled.iter().rev().map(|name| ((*name).to_owned(), true)));
    if state_dir.is_relative() {
        let start =
            examined(working()).map_err(|error| unexamined(PathFault::Unresolved, error))?;
        pending.extend(unfollowed(&start));
    }
    let count = spelled.len() + usize::from(trailing);
    // A step that failed behind the last component of `state_dir` is returned as it is; an earlier one is
    // `check`'s to name.
    let stopped = |stopped: Untrusted, taken: usize| match taken == count {
        true => stopped,
        false => check(state_dir, Err(stopped))
            .err()
            .unwrap_or_else(unresolved),
    };
    let mut walk = Resolution::default();
    let mut taken = 0;
    let mut judged = Vec::new();
    while let Some((name, marked)) = pending.pop() {
        let at = match walk.take(&name) {
            Ok(at) => at,
            Err(error) => {
                let fault = match marked {
                    true => PathFault::Unread,
                    false => PathFault::Unresolved,
                };
                return Err(stopped(unexamined(fault, error), taken));
            }
        };
        taken += usize::from(marked);
        judged.resize(walk.opened.len(), false);
        // `.` names the entry the walk stands at, which `check` has judged.
        if !std::mem::replace(&mut judged[at], true) {
            let entry = &walk.opened[at];
            let spelling = marked.then(|| given[(taken - 1).min(given.len() - 1)]);
            check(spelling.unwrap_or(&entry.path), Ok(entry))?;
        }
        match walk.target(at) {
            Some(Ok(target)) => pending.extend(unfollowed(&target)),
            Some(Err(error)) => {
                return Err(stopped(unexamined(PathFault::Unresolved, error), taken));
            }
            None => {}
        }
    }
    let (Some(end), Some(held)) = (walk.chain.last(), walk.current) else {
        return Err(unresolved());
    };
    #[cfg(test)]
    super::replay_control::act_ahead_of("walkEnd");
    Ok((walk.opened.swap_remove(*end).path, held))
}

pub(super) fn pinned(path: &Path) -> io::Result<(PathBuf, File)> {
    let opened = |_: &Path, opened: Result<&Entry, Untrusted>| opened.map(drop);
    judged_walk(path, opened).map_err(|refused| {
        let unnamed = || io::Error::from_raw_os_error(libc::ENOENT);
        refused.cause.unwrap_or_else(unnamed)
    })
}

/// Creates `state_dir` where it is missing and checks that only root or
/// `owner` can write `state_dir` or any of its ancestors: the nearest existing ancestor passes
/// [`private_state_dir`] before anything is created beneath it, and the call keeps the descriptor that
/// walk ended at. The kernel resolves that ancestor's spelling once as well, to the directory the walk ended
/// at ([`reached`]): the walk reads each link's text itself, so a spelling that the kernel declines, as one
/// through a link on a mount with `nosymfollow`, is refused with the lookup's error, one that the kernel
/// resolves to another directory is refused as well, and nothing is made. Each missing
/// directory is created with mode `0o700`, top level first, as an entry of the
/// directory above it that the call holds and judged, whatever that directory's path names by then. The
/// made level is then opened below that held directory with no link followed and judged on that
/// descriptor before the next level is made in it. A `name/../` detour can lead the path
/// above a missing level out of the nearest existing ancestor and back to a level that stands, so a
/// level that ends in `..`, and one that stands where its creation is asked, is walked and judged by its
/// path and held against the kernel's resolution of that path, as the nearest existing ancestor is, and
/// the next level is made in that directory. A level spelled with a `.` behind
/// its name is taken by its path as well and made by nobody ([`made_name`]). At its close the whole path
/// passes [`private_state_dir`], and the walk's end, the entry the kernel resolves the path to, and the last
/// level the call made or took are one directory ([`stands`]).
///
/// The call claims the directory no further than its close: a caller that hands the path on, as the bind
/// command does to the binder, has it looked up anew there.
///
/// # Errors
///
/// `prepare_state_dir` propagates errors from `Trusted::read(owner)` before
/// creating any directory. Every other error carries a [`StateDirRefusal`],
/// which identifies the refused path. A path that fails a rule returns a
/// `PermissionDenied` error with the [`PathFault`] of that rule, and its
/// message states the rule's owner, write-bit and file system type
/// requirements for the failing component. A failed directory creation
/// returns an error of the creation error's kind that holds the creation
/// error.
pub fn prepare_state_dir(state_dir: &Path, owner: u32) -> io::Result<()> {
    let trusted = Trusted::read(owner)?;
    let shared = level_refused;
    let unmade = |path: &Path, error: io::Error| {
        io::Error::from(StateDirRefusal::new(
            path.to_owned(),
            StateDirFault::Create(error),
        ))
    };
    let levels: Vec<&Path> = state_dir
        .ancestors()
        .map(|ancestor| {
            if ancestor.as_os_str().is_empty() {
                Path::new(".")
            } else {
                ancestor
            }
        })
        .collect();
    let mut missing = 0;
    for level in &levels {
        match examined(fs::symlink_metadata(level)) {
            Ok(_) => break,
            Err(error) if error.kind() == io::ErrorKind::NotFound => missing += 1,
            Err(error) => {
                return Err(shared(Untrusted::unexamined(
                    level,
                    PathFault::Unread,
                    error,
                )));
            }
        }
    }
    let existing = levels.get(missing).copied().unwrap_or(Path::new("/"));
    let mut above = trusted.taken(existing)?;
    for depth in (0..missing).rev() {
        let level = levels[depth];
        above = match made_name(level) {
            Some(name) => trusted.made(&above, name, level)?,
            // A level that ends in `.` or `..` stands once the level ahead of it does.
            None => trusted.taken(level)?,
        };
    }
    // An entry that is no directory fails as its creation does: one that stood under the name, and one that
    // took the name behind the levels.
    match stands(trusted, state_dir, Some(&above))? {
        true => Ok(()),
        false => Err(unmade(
            state_dir,
            io::Error::from_raw_os_error(libc::EEXIST),
        )),
    }
}

/// Whether a directory stands at `state_dir` for the walk and for the kernel alike, and is the directory the
/// caller prepared. The walk judges every entry of the spelling and ends at an entry that is no link, and the
/// kernel resolves the spelling once to a pin ([`followed`]). The walk admits a private regular file by its
/// owner and mode, so its success alone does not say that a directory stands: an entry of another kind at
/// either end answers `false`, which the caller refuses in its own words. Two directories are then held to
/// be one place ([`met`]): the walk's end and the kernel's pin, and the walk's end and `level`, the
/// directory the caller made or took for `state_dir` and holds.
///
/// # Errors
///
/// The walk's refusal; and, as a [`StateDirRefusal`] of `state_dir`, a lookup's or a read's error, and
/// `ESTALE` where two of the directories are two places: the path leads elsewhere by then than to the
/// directory the walk judged or the caller prepared.
fn stands(trusted: Trusted, state_dir: &Path, level: Option<&File>) -> io::Result<bool> {
    let (_, end) = trusted.judged(state_dir).map_err(level_refused)?;
    let unread = |error| level_refused(Untrusted::unexamined(state_dir, PathFault::Unread, error));
    let pin = followed(state_dir, Last::Followed).map_err(unread)?;
    for entry in [&pin, &end] {
        if !entry.metadata().map_err(unread)?.is_dir() {
            return Ok(false);
        }
    }
    met(&pin, &end).map_err(unread)?;
    if let Some(level) = level {
        met(level, &end).map_err(unread)?;
    }
    Ok(true)
}

/// Admits `state_dir` where a directory stands there, and makes nothing. The call reads the kind of the
/// entry its walk judged and ended at, and the kind of the entry the kernel resolves the spelling to: an
/// entry of another kind at either is refused as its creation would be, and two directories that are not
/// one place are refused ([`stands`]).
pub fn admit_state_dir(state_dir: &Path, owner: u32) -> io::Result<()> {
    match stands(Trusted::read(owner)?, state_dir, None)? {
        true => Ok(()),
        false => {
            let fault = StateDirFault::Create(io::ErrorKind::AlreadyExists.into());
            Err(StateDirRefusal::new(state_dir.to_owned(), fault).into())
        }
    }
}

/// Makes the last component of `state_dir` where it is missing, and no level above it: the parent passes
/// [`private_state_dir`], the kernel resolves the parent's spelling to the directory that walk ended at
/// ([`Trusted::taken`]), and the call makes the component as an entry of that directory, which it holds
/// ([`Trusted::made`]), whatever the parent's path names by then. A relative `state_dir` is therefore made
/// below the kernel's working directory or refused. The call closes as [`prepare_state_dir`] does, at the
/// level it made or took ([`stands`]). Where the component stands, the call syncs the held parent as it
/// does behind a creation, and refuses a failed open or sync of that parent under the parent's path, as a
/// read that failed. A spelling that names no entry to make, as one that ends in `.`, fails as the
/// kernel's creation by the path does where its lookup finds nothing: with the creation's fault and the
/// lookup's error.
pub fn make_state_dir(state_dir: &Path, owner: u32) -> io::Result<()> {
    let trusted = Trusted::read(owner)?;
    let above = trusted.taken(above_of(state_dir))?;
    let absent = match examined(fs::symlink_metadata(state_dir)) {
        Ok(_) => None,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Some(error),
        Err(error) => {
            return Err(level_refused(Untrusted::unexamined(
                state_dir,
                PathFault::Unread,
                error,
            )));
        }
    };
    let level = match (made_name(state_dir), absent) {
        (Some(name), _) => Some(trusted.made(&above, name, state_dir)?),
        // The kernel makes nothing under such a spelling: its creation fails as the lookup did.
        (None, Some(absent)) => {
            let fault = StateDirFault::Create(absent);
            return Err(StateDirRefusal::new(state_dir.to_owned(), fault).into());
        }
        (None, None) => None,
    };
    match stands(trusted, state_dir, level.as_ref())? {
        true => Ok(()),
        false => {
            let fault = StateDirFault::Create(io::Error::from_raw_os_error(libc::EEXIST));
            Err(StateDirRefusal::new(state_dir.to_owned(), fault).into())
        }
    }
}

fn level_refused(refused: Untrusted) -> io::Error {
    let fault = match refused.cause {
        Some(error) => StateDirFault::Unexamined(refused.fault, error),
        None => StateDirFault::Untrusted(refused.fault),
    };
    io::Error::from(StateDirRefusal::new(refused.path, fault))
}

impl<K: Kernel> Binder<K> {
    fn unmarked(&self, lock: &OwnerLock) -> Result<(), BindError> {
        let boot = self.host.shown_instance_and_boot().map(|(_, boot)| boot);
        lock.unmarked_boot(boot.as_deref())
            .map_err(BindError::Marked)?;
        owners_root::unmarked(lock, boot.as_deref())
    }

    fn state(&self, bdf: &str) -> DeviceState {
        DeviceState {
            bdf: bdf.to_owned(),
            driver: self.host.driver(bdf),
            driver_override: self.host.driver_override(bdf).flatten(),
        }
    }

    fn write(
        &self,
        step: &'static str,
        bdf: &str,
        path: PathBuf,
        value: &str,
    ) -> Result<(), BindError> {
        self.kernel
            .write(&path, value)
            .map_err(|error| BindError::Step {
                step,
                error: Some(error),
                state: self.state(bdf),
            })
    }

    fn expect(
        &self,
        step: &'static str,
        bdf: &str,
        driver: &str,
        driver_override: Option<&str>,
    ) -> Result<(), BindError> {
        // An unreadable override attribute verifies nothing, so the read that is judged is the read that is compared.
        let read = self.host.driver_override(bdf);
        let readable = read.is_some();
        let state = DeviceState {
            bdf: bdf.to_owned(),
            driver: self.host.driver(bdf),
            driver_override: read.flatten(),
        };
        if readable
            && state.driver.as_deref() == Some(driver)
            && state.driver_override.as_deref() == driver_override
        {
            Ok(())
        } else {
            Err(BindError::Step {
                step,
                error: None,
                state,
            })
        }
    }

    /// Checks the VFIO posture, and that `bdf` sits alone in its IOMMU group.
    fn vfio_ready(&self, bdf: &str, posture: VfioPosture) -> Result<(), BindError> {
        let sys = &self.host.sys;
        // A class that cannot be read establishes neither posture.
        let guest_iommu = self.host.guest_iommu().ok_or(BindError::Posture)?;
        // A kernel without the parameter has the unsafe mode off; a parameter
        // that cannot be read establishes neither posture, and neither does
        // one a mount of another type covers, whose absence says nothing of
        // the kernel's mode.
        let parameter = sys.join("module/vfio/parameters/enable_unsafe_noiommu_mode");
        let text = self.host.mount_table().map_err(|_| BindError::Posture)?;
        let mounts = Mounts::of(&text, &self.host).map_err(|_| BindError::Posture)?;
        let shown = |entry| self.host.shown(&mounts, entry);
        let no_iommu = match self.host.shown_text(&parameter, ATTRIBUTE_BYTES) {
            Ok(value) => value.trim() == "Y",
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(_) => return Err(BindError::Posture),
        };
        let consistent = if guest_iommu {
            !no_iommu
        } else {
            no_iommu && posture.allow_no_iommu
        };
        let driver = sys.join("bus/pci/drivers").join(VFIO);
        if !shown(&driver).is_ok_and(Path::is_dir) || !consistent {
            return Err(BindError::Posture);
        }
        let members = self.host.pci(bdf).join("iommu_group/devices");
        let listing = self.host.shown_names(&members);
        let listing = listing.map(|members| members.into_iter().map(Ok));
        sole_member(listing, bdf, guest_iommu)
    }

    /// The device's driver and override for the record, which release
    /// restores; an unreadable override records nothing.
    fn original_state(&self, bdf: &str) -> Option<DeviceState> {
        Some(DeviceState {
            bdf: bdf.to_owned(),
            driver: self.host.driver(bdf),
            driver_override: self.host.driver_override(bdf)?,
        })
    }

    /// Every check a bind needs, run once early and again immediately before
    /// the controller leaves its kernel driver; the claim holds the whole
    /// namespace until it drops, and the path beside it is the node the
    /// claim was opened at. The early run passes `closing` as `false`:
    /// its in-use check reads the tables the process table lists and makes
    /// no closing pass, since it only refuses early. The run before the
    /// driver move passes `true`.
    fn preflight(
        &self,
        device: &DeviceRequest<'_>,
        posture: VfioPosture,
        closing: bool,
        asked: &RefCell<Vec<&'static str>>,
    ) -> Result<(Controller, DeviceState, File, Box<Path>, HeldDirectory), BindError> {
        let controller = self.host.resolve(device).map_err(BindError::Identity)?;
        let pause = |span| {
            let ends = self.kernel.now().checked_add(span);
            self.kernel.settle(span);
            ends.is_some_and(|ends| self.kernel.now() >= ends)
        };
        let (claim, node) = self
            .host
            .check_unused_through(&controller.namespace, closing, asked, &pause)
            .map_err(BindError::Identity)?;
        let function = self
            .function(&controller.bdf)
            .map_err(|error| match error.kind() {
                io::ErrorKind::NotFound => BindError::Identity(IdentityError::NotFound),
                _ => BindError::Identity(IdentityError::Attribute("device")),
            })?;
        // A device event can fall inside a granted check, so the request
        // must still resolve to the same controller while the claim is held.
        if self.host.resolve(device).map_err(BindError::Identity)? != controller {
            return Err(BindError::Changed);
        }
        self.vfio_ready(&controller.bdf, posture)?;
        let original = self
            .original_state(&controller.bdf)
            .ok_or(BindError::Identity(IdentityError::Attribute(
                "driver_override",
            )))?;
        if original.driver.as_deref() != Some(KERNEL_DRIVER) {
            return Err(BindError::Changed);
        }
        Ok((controller, original, claim, node, function))
    }

    /// Callers run ENI checks early and repeat them with the first `Sighting`
    /// immediately before the ENI leaves `ena`. The network read finishes
    /// `ip`, the `ip` programs started before; a read without them, or a
    /// repeated read, starts its own.
    fn eni_preflight(
        &self,
        request: &EniRequest<'_>,
        posture: VfioPosture,
        seen: Option<&Sighting>,
        ip: Option<IpShows<'_>>,
        read: &Cell<Listings>,
    ) -> Result<(Eni, NetState, Sighting), BindError> {
        read.take();
        let ip = Cell::new(ip);
        let (found, net, seen) = self
            .host
            .resolve_eni_while(
                &self.kernel,
                request.metadata,
                request.id,
                seen,
                |(netdev, mac)| {
                    let (state, kept) =
                        (self.host).net_state_listed(&self.kernel, ip.take(), netdev, Some(mac));
                    read.set(kept);
                    state
                },
            )
            .map_err(BindError::Eni)?;
        self.vfio_ready(&found.bdf, posture)?;
        Ok((found, net.map_err(BindError::Eni)?, seen))
    }

    /// `start_ip` overlaps the startup of the `ip` programs a network read
    /// finishes with the work before that read: the IPv6 program, the
    /// program of the links and the IPv4 rules and the
    /// address listing start here, and the IPv4 program, which takes one
    /// command a process, starts its processes at its finish and takes
    /// from here the deadline its runs share. A failed start leaves the
    /// read to start its own programs and report any failure from that attempt.
    fn start_ip(&self) -> Option<IpShows<'_>> {
        IpShows::start(&self.kernel, &self.host).ok()
    }

    fn function(&self, bdf: &str) -> io::Result<HeldDirectory> {
        let held = self.host.held(&self.host.pci(bdf))?;
        #[cfg(test)]
        super::replay_control::act_ahead_of("functionHeld");
        HeldDirectory::duplicate(held.as_fd())
    }

    fn names(&self, bdf: &str, function: &HeldDirectory) -> bool {
        fs::metadata(self.host.pci(bdf)).is_ok_and(|now| function.is(&now).unwrap_or(false))
    }

    fn shown(&self, bdf: &str) -> (Option<HeldDirectory>, Option<InstanceMark>) {
        let function = self.function(bdf).ok();
        #[cfg(test)]
        super::replay_control::act_ahead_of("markRead");
        (function, self.host.instance_mark(bdf))
    }

    /// # Errors
    ///
    /// `Eni(Metadata(SESSION_PATH))` when [`Metadata::cover`] returns an
    /// error or the clock cannot represent the end of [`SESSION_SPAN`].
    fn cover_session(&self, eni: Option<&EniRequest<'_>>) -> Result<(), BindError> {
        let Some(eni) = eni else {
            return Ok(());
        };
        let covered = (self.kernel.now().checked_add(SESSION_SPAN))
            .is_some_and(|until| eni.metadata.cover(until).is_ok());
        if covered {
            Ok(())
        } else {
            Err(BindError::Eni(EniError::Metadata(SESSION_PATH.to_owned())))
        }
    }

    /// Reads the version of the host's `ip` through a listing run of
    /// `ip -V` and holds it to the closed form's floor
    /// ([`listing::admitted`]). A bind that names an ENI makes the read
    /// ahead of its first other `ip` process, and a release that restores
    /// one ahead of its first driver write; no other bind and no other
    /// release makes it. The floor has the reasons that
    /// [`listing::FLOOR`] states, and no listing shows them: the closed
    /// form takes the link, address and neighbor listings of an `ip` of
    /// 6.1.0 as it takes those of 6.2.0, so this read is what refuses
    /// such a tool.
    ///
    /// # Errors
    ///
    /// The error of the listing run, and `InvalidData` carrying the
    /// [`listing::Refusal`] of a version line outside its form or below the
    /// floor.
    fn admit_ip(&self) -> io::Result<()> {
        let line = self.kernel.list("ip", &["-V"], "")?;
        listing::admitted(&line).map(drop).map_err(io::Error::from)
    }

    /// Builds the ENI record the bind writes: the resolution, the network
    /// state read beside its metadata requests, and the driver state release
    /// restores, with the peers' next hops left for `bind` to resolve under
    /// the device lock. The host's names files are judged first, ahead of
    /// the first `ip` program ([`names::check`]).
    ///
    /// # Errors
    ///
    /// `Names` for names files outside their closed form;
    /// `IpVersion`, with the error of the read, for a host whose `ip` is
    /// below the closed
    /// form's floor or whose version cannot be read, ahead of every other
    /// `ip` process ([`Self::admit_ip`]). The resolution's, VFIO and
    /// network-state refusals,
    /// `Attribute("local-ipv4s")` for a device whose addresses lack the
    /// metadata's address, and `Attribute("driver_override")` for an
    /// unreadable override.
    fn eni_first_check(
        &self,
        eni: &EniRequest<'_>,
        posture: VfioPosture,
        read: &Cell<Listings>,
    ) -> Result<EniChecked, BindError> {
        names::check(&self.host).map_err(|refusal| BindError::Eni(EniError::Names(refusal)))?;
        self.admit_ip().map_err(BindError::IpVersion)?;
        let ip = self.start_ip();
        let (found, net, seen) = self.eni_preflight(eni, posture, None, ip, read)?;
        let function = self
            .function(&found.bdf)
            .map_err(|error| match error.kind() {
                io::ErrorKind::NotFound => BindError::Eni(EniError::NotFound),
                _ => BindError::Eni(EniError::Attribute("device")),
            })?;
        // The record's mark names the directory this descriptor holds, so the
        // device that carries the ENI's MAC must sit on that directory once
        // it is open.
        let device = (self.host.sys.join("class/net"))
            .join(&found.netdev)
            .join("device");
        if !self
            .host
            .netdev_carries_on(&found.netdev, found.mac, &found.bdf)
            || !fs::metadata(device).is_ok_and(|on| function.is(&on).unwrap_or(false))
        {
            return Err(BindError::Changed);
        }
        let mark = Host::held_mark(&function);
        if !net.holds(found.ipv4) {
            return Err(BindError::Eni(EniError::Attribute("local-ipv4s")));
        }
        let original = self
            .original_state(&found.bdf)
            .ok_or(BindError::Eni(EniError::Attribute("driver_override")))?;
        let binding = EniBinding {
            original_driver: ENA_DRIVER.to_owned(),
            original_override: original.driver_override,
            eni: found,
            net,
            next_hops: Vec::new(),
        };
        Ok(EniChecked {
            binding,
            seen,
            mark,
        })
    }

    /// Repeats the first check's resolution, network-state and VFIO checks
    /// with what that check saw, and refuses with `Changed` when the ENI,
    /// its driver state or its network configuration differs from the
    /// record. The caller holds the ENI's device lock from before this call
    /// through the move it guards, and the host's route-step lock from ahead
    /// of this call to the end of that move ([`Self::move_recorded`]).
    fn eni_second_check(
        &self,
        eni: &EniRequest<'_>,
        posture: VfioPosture,
        checked: EniChecked,
        read: &Cell<Listings>,
    ) -> Result<(), BindError> {
        // The `ip` programs start here, beside this check's metadata round,
        // so their 30-second run deadlines from spawn exclude the bind's
        // work between the two checks.
        let ip = self.start_ip();
        let EniChecked { binding, seen, .. } = checked;
        let found = &binding.eni;
        let original = DeviceState {
            bdf: found.bdf.clone(),
            driver: Some(binding.original_driver.clone()),
            driver_override: binding.original_override.clone(),
        };
        let (again, net, _) = self.eni_preflight(eni, posture, Some(&seen), ip, read)?;
        if again != *found
            || !net.same_configuration(&binding.net)
            || self.original_state(&found.bdf) != Some(original)
        {
            return Err(BindError::Changed);
        }
        Ok(())
    }

    /// Binds the requested devices to `vfio-pci` and records them: each
    /// device's checks and the ENI's network state, with the write-combining
    /// check beside them, whose refusal comes first; then every requested
    /// device's lock, taken once and held until the bind returns, and one
    /// check of the other owners' records against every requested device;
    /// then the ENI's next hops; then the record, and only then the driver
    /// moves, the controller before the ENI, each after its checks and the
    /// loaded modules' identity repeat.
    /// The ENI's second check and its move run under the host's route-step
    /// lock ([`Self::move_recorded`]).
    ///
    /// # Errors
    ///
    /// `Lock` where the state directory's lock cannot be taken, as while a
    /// bind, a release or an owner holds it, ahead of every other refusal.
    /// Behind that lock,
    /// `Mappings` where the entry under the mappings record's name is a
    /// symbolic link or its lookup fails otherwise than with `NotFound`,
    /// and `AlreadyBound` with the state directory and the requested volume
    /// where that entry is anything else than a symbolic link, each ahead
    /// of the request's own check and of every check of a device.
    /// `Request`, ahead of every check of a device, where the request names
    /// no device, or an ENI with no peer, with more than [`MAX_PEERS`], or
    /// with a peer that names no single station ([`one_station`]).
    /// `Eni(Names)` where the request names an ENI and the host's names
    /// files of `ip` are outside their closed form, ahead of the first `ip`
    /// process and of every driver write.
    /// `Lock` also when another holder has a requested device's lock,
    /// `OtherOwner` when one of `request.others` records a requested device,
    /// `RecordChanged` with the directory when a lookup of another owner's
    /// record finds an entry and its read returns `NotFound`,
    /// and `Mappings` when one of `request.others` is not a readable
    /// directory or holds an unreadable, malformed or other-version file,
    /// or when, around a read that finds no record in a directory of
    /// `request.others`, a lookup of the record's name
    /// fails, or that directory then has another device or inode, all
    /// before any neighbor change. A file of `request.others` whose
    /// `eni.next_hops`, `eni.ipv4`, `eni.mac` or `eni.bdf` holds a well-formed value
    /// the read refuses is such a malformed file. A refusal before the record is
    /// written writes no driver attribute;
    /// one in or after the next-hop resolution can leave the ENI's neighbor
    /// entries refreshed. `Step` naming `mappings` with an `InvalidInput`
    /// error where the bind's own record does not read back through the
    /// read, as where its discovery and its next hops pass for an ENI
    /// whose MAC names no single station: that refusal stands behind the
    /// next-hop resolution and ahead of every driver write, and leaves no
    /// record. Driver writes
    /// start only after a device's second check resolves it in the state the
    /// first check recorded, and the controller's only after the count's
    /// second claim read the size a first open sets: the kernel's count of
    /// the namespace's open files found none, unless a file was opened
    /// afresh, or another process set that size, between the count's two
    /// claims
    /// (`Identity(OpenFile)` where one stands that the checks' readings
    /// missed and the claim reads the size the count set). A refusal by a
    /// second check or the count, or a failed driver
    /// step, restores the devices this bind moved where it can, removes the
    /// record once they are restored, and reports the device's actual state
    /// read after the restore. A device another actor has moved onto a third
    /// driver before the bind's unbind write arrives gets no unbind, from
    /// the move or from the rollback, and the bind answers `Unrestored`. A
    /// move that completes while that write waits for the device's lock is
    /// detached by it (`Host::unbind_file`); the bind then fails at its
    /// `bind` step and restores the device. A record that
    /// outlives a refusal before any
    /// driver write blocks every later bind until `release` removes it, so
    /// its removal error outranks the refusal, which the next run
    /// reproduces. `Unrestored` keeps the record for `--release`.
    ///
    /// A bind of an ENI waits up to 180 seconds for the host's
    /// `RouteStepLock` when another owner's release, rollback or bind of an
    /// ENI holds the lock. A bind that fails to acquire the lock, including
    /// on timeout, answers `Step` naming `network`, ahead of the ENI's
    /// second check and of every driver write for the ENI: it restores a
    /// controller it moved and removes the record, as behind every refusal
    /// ahead of a driver write. That cleanup's outcomes are the ones stated
    /// above. A restore that fails answers `Unrestored` and keeps the
    /// record. A removal that fails outranks the refusal where the bind
    /// moved nothing, as a bind of an ENI alone has moved nothing by then,
    /// and answers `Step` naming `mappings` in the lock's place. The record
    /// stays where its unlink failed, and the next bind in the directory
    /// then refuses with `AlreadyBound`; it is gone where the removal failed
    /// behind the unlink.
    ///
    /// Each replay of a rollback that restores the ENI waits up to 180
    /// seconds for the host's `RouteStepLock` when another owner's release,
    /// rollback or bind of an ENI holds the lock. If a replay fails to
    /// acquire `RouteStepLock`, including on timeout, `Unrestored` records
    /// the `network` step's error regardless of the ENI's device name,
    /// unless the controller's restore failed as well: `Unrestored` then
    /// records that restore's error in its place.
    pub fn bind(&self, request: &BindRequest<'_>) -> Result<Mappings, BindError> {
        self.bind_kept(request).0
    }

    /// `bind_kept` returns the staging entries the owner lock's sweep retained, even if the bind later fails.
    pub fn bind_kept(
        &self,
        request: &BindRequest<'_>,
    ) -> (Result<Mappings, BindError>, Vec<super::KeptStaging>) {
        let (bound, kept, ..) = self.bind_captured(request);
        (bound, kept)
    }

    pub fn bind_listed(
        &self,
        request: &BindRequest<'_>,
    ) -> (
        Result<Mappings, BindError>,
        Vec<super::KeptStaging>,
        EniClasses,
        Vec<&'static str>,
    ) {
        let (bound, kept, read, asked) = self.bind_captured(request);
        (bound, kept, read.classes(), asked)
    }

    fn bind_captured(
        &self,
        request: &BindRequest<'_>,
    ) -> (
        Result<Mappings, BindError>,
        Vec<super::KeptStaging>,
        Listings,
        Vec<&'static str>,
    ) {
        let (read, asked) = (Cell::default(), RefCell::default());
        match checkpoint::step("owner", "", || OwnerLock::acquire(&self.state_dir)) {
            Ok(mut lock) => {
                let kept = lock.take_kept();
                let unmarked = self.unmarked(&lock);
                let bound = unmarked.and_then(|()| self.bound(request, &lock, None, &read, &asked));
                drop(lock);
                (bound, kept, read.take(), asked.take())
            }
            Err(error) => (
                Err(BindError::Lock(error)),
                Vec::new(),
                read.take(),
                Vec::new(),
            ),
        }
    }

    pub fn bind_earlier(
        &self,
        request: &BindRequest<'_>,
    ) -> (
        Result<Rebound, BindError>,
        Vec<super::KeptStaging>,
        EniClasses,
        Vec<&'static str>,
    ) {
        let (read, asked) = (Cell::default(), RefCell::default());
        match checkpoint::step("owner", "", || OwnerLock::acquire(&self.state_dir)) {
            Ok(mut lock) => {
                let kept = lock.take_kept();
                let unmarked = self.unmarked(&lock);
                let bound = unmarked.and_then(|()| self.bound_over(request, &lock, &read, &asked));
                drop(lock);
                (bound, kept, read.take().classes(), asked.take())
            }
            Err(error) => (
                Err(BindError::Lock(error)),
                Vec::new(),
                EniClasses::default(),
                Vec::new(),
            ),
        }
    }

    fn bound_over(
        &self,
        request: &BindRequest<'_>,
        lock: &OwnerLock,
        read: &Cell<Listings>,
        asked: &RefCell<Vec<&'static str>>,
    ) -> Result<Rebound, BindError> {
        let earlier = self.earlier_record(request, lock)?;
        let mappings = self.bound(request, lock, Some(&earlier), read, asked)?;
        Ok((earlier.boot, mappings))
    }

    fn own_record(&self, lock: &OwnerLock) -> Result<(Mappings, String), MappingsError> {
        let directory = lock.directory();
        let pin = directory.pinned(OsStr::new(MAPPINGS_NAME));
        let pin = pin.map_err(MappingsError::Io)?;
        let trusted = Trusted::of_held(directory).map_err(MappingsError::Io)?;
        let named = mappings_path(&self.state_dir);
        trusted.ruled(&named, |rule| OwnerLock::mappings_digested_of(&pin, rule))
    }

    fn earlier_record(
        &self,
        request: &BindRequest<'_>,
        lock: &OwnerLock,
    ) -> Result<Mappings, BindError> {
        let (record, _) = checkpoint::step("readRecord", "", || self.own_record(lock))
            .map_err(BindError::Mappings)?;
        let (instance, boot) = self.host.shown_instance_and_boot().ok_or(BindError::Host)?;
        match record.check_current(&instance, &boot) {
            Ok(()) => return Err(BindError::EarlierRecord(EarlierRecord::ThisBoot)),
            Err(MappingsError::Boot) => {}
            Err(error) => return Err(BindError::Mappings(error)),
        }
        if !names(&record, request, &self.host.identity_rows()) {
            return Err(BindError::EarlierRecord(EarlierRecord::Devices));
        }
        if !(formed_boot_id(&record.boot) && formed_boot_id(&boot)) {
            return Err(BindError::EarlierBoot(EarlierBoot::BootId));
        }
        Ok(record)
    }

    /// When `over` is `Some`, the caller must supply the earlier boot's record read under `lock`.
    fn bound(
        &self,
        request: &BindRequest<'_>,
        lock: &OwnerLock,
        over: Option<&Mappings>,
        read: &Cell<Listings>,
        asked: &RefCell<Vec<&'static str>>,
    ) -> Result<Mappings, BindError> {
        let record = OsStr::new(MAPPINGS_NAME);
        let (controller, mut eni) = checkpoint::step("bindPreflight", "", || {
            match lock.directory().link_metadata(record) {
                Ok(entry) if entry.file_type().is_symlink() => {
                    let link = io::Error::from_raw_os_error(libc::ELOOP);
                    return Err(BindError::Mappings(MappingsError::Io(link)));
                }
                Ok(_) if over.is_some() => {}
                Ok(_) => {
                    return Err(BindError::AlreadyBound {
                        state_dir: self.state_dir.clone(),
                        requested_volume: request.device.map(|device| device.volume.to_owned()),
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(BindError::Mappings(MappingsError::Io(error))),
            }
            if (request.device.is_none() && request.eni.is_none())
                || request.eni.is_some_and(|eni| {
                    eni.peers.is_empty()
                        || eni.peers.len() > MAX_PEERS
                        || !eni.peers.iter().copied().all(one_station)
                })
            {
                return Err(BindError::Request);
            }
            owners_root::check(&self.host, lock, request)?;
            let checks = || -> Result<_, BindError> {
                let controller = request
                    .device
                    .map(|device| {
                        self.preflight(&device, request.posture, false, asked).map(
                            |(controller, original, claim, _, function)| {
                                let mark = Host::held_mark(&function);
                                (device, controller, original, claim, mark)
                            },
                        )
                    })
                    .transpose()?;
                let eni = request.eni.map(|eni| {
                    self.eni_first_check(&eni, request.posture, read)
                        .map(|checked| (eni, checked))
                });
                Ok((controller, eni.transpose()?))
            };
            // The write-combining check only reads module state, so it runs on
            // its own thread while the devices are checked, or on this thread
            // after them when that thread cannot start.
            let (host, manifest) = (&self.host, request.wc);
            let (wc, checked) = thread::scope(|scope| {
                let wc =
                    thread::Builder::new().spawn_scoped(scope, move || host.check_wc(manifest));
                let checked = checks();
                let wc = match wc {
                    Ok(handle) => handle
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
                    Err(_) => host.check_wc(manifest),
                };
                (wc, checked)
            });
            wc.map_err(BindError::Wc)?;
            checked
        })?;
        let bdfs: Vec<&str> = controller
            .iter()
            .map(|(_, found, ..)| found.bdf.as_str())
            .chain(
                eni.iter()
                    .map(|(_, checked)| checked.binding.eni.bdf.as_str()),
            )
            .collect();
        // Each device's lock, taken once, spans its ownership check, the
        // record's publication and its driver move, so no other owner that
        // takes the device lock records or moves the device meanwhile.
        let devices = bdfs
            .iter()
            .map(|bdf| checkpoint::step("deviceLock", bdf, || self.lock_device(bdf)))
            .collect::<Result<Vec<_>, _>>()?;
        let held = || true;
        let consulted: Vec<Consulted<'_>> = (controller.iter())
            .map(|(_, found, ..)| (found.bdf.as_str(), found.serial.as_str()))
            .chain(eni.iter().map(|(_, checked)| {
                let eni = &checked.binding.eni;
                (eni.bdf.as_str(), eni.id.as_str())
            }))
            .map(|(bdf, name)| Consulted {
                bdf,
                name,
                held: &held,
            })
            .collect();
        checkpoint::step("consultRecords", "", || {
            self.check_unrecorded(lock, &consulted, request.others, Consult::Bind)
        })?;
        // Resolving the next hops can remove and refresh neighbor entries,
        // a change to the ENI's network state, so it runs once the ownership
        // check passed, under the ENI's device lock, while the ENI is still
        // on `ena` and its network device still names its function.
        if let Some((wanted, checked)) = eni.as_mut() {
            let (binding, mark) = (&mut checked.binding, checked.mark);
            let bdf = binding.eni.bdf.as_str();
            if self.host.driver(bdf).as_deref() != Some(ENA_DRIVER)
                || self.host.netdev_function(&binding.eni.netdev).as_deref() != Some(bdf)
            {
                return Err(BindError::Changed);
            }
            binding.next_hops = checkpoint::step("resolveHops", bdf, || {
                self.exchanged(bdf, mark)?;
                self.host
                    .next_hops(&self.kernel, &binding.eni, wanted.peers)
                    .map_err(BindError::Eni)
            })?;
        }
        let (instance, boot) = self.host.shown_instance_and_boot().ok_or(BindError::Host)?;
        let nvme = controller
            .as_ref()
            .map(|(device, controller, original, ..)| {
                Ok::<_, BindError>(NvmeBinding {
                    volume: volume_id_of(device.volume)
                        .ok_or(BindError::Identity(IdentityError::VolumeId))?,
                    bdf: controller.bdf.clone(),
                    nsid: controller.nsid,
                    sector_size: controller.sector_size,
                    capacity: controller.capacity,
                    original_driver: KERNEL_DRIVER.to_owned(),
                    original_override: original.driver_override.clone(),
                    kind: controller.kind,
                    serial: controller.serial.clone(),
                    pci: controller.pci,
                })
            })
            .transpose()?;
        let marked = |mark: Marked, bdf: &str| {
            let unmarked = || BindError::Unmarked {
                bdf: bdf.to_owned(),
            };
            mark.ok_or_else(unmarked)
        };
        let marks = Marks {
            nvme: (controller.as_ref())
                .map(|(_, found, .., mark)| marked(*mark, &found.bdf))
                .transpose()?,
            eni: (eni.as_ref())
                .map(|(_, checked)| marked(checked.mark, &checked.binding.eni.bdf))
                .transpose()?,
        };
        let mappings = Mappings {
            instance,
            boot,
            wc: request.wc.clone(),
            nvme,
            eni: eni.as_ref().map(|(_, checked)| checked.binding.clone()),
            marks,
        };
        let unkept = |error| BindError::Step {
            step: "mappings",
            error: Some(error),
            state: self.state(mappings.first_bdf()),
        };
        let earlier = over.map(|earlier| Mappings {
            boot: earlier.boot.clone(),
            ..mappings.clone()
        });
        let earlier_again = |earlier: &Mappings, cause: &dyn fmt::Display| {
            checkpoint::step("republish", "", || {
                earlier.write_in(lock.directory(), record)
            })
            .map_err(|failed| {
                let text =
                    format!("{failed}, in the write of the earlier boot's record behind: {cause}");
                io::Error::new(failed.kind(), text)
            })
        };
        if let Err(error) = checkpoint::step("publish", "", || {
            mappings.write_in(lock.directory(), record)
        }) {
            let Some(earlier) = &earlier else {
                return Err(unkept(error));
            };
            let error = earlier_again(earlier, &error).err().unwrap_or(error);
            let kept = (self.own_record(lock)).is_ok_and(|(kept, _)| kept.boot == earlier.boot);
            return Err(match kept {
                true => BindError::EarlierKept {
                    error,
                    state: self.state(mappings.first_bdf()),
                },
                false => unkept(error),
            });
        }
        let mut moved = Vec::new();
        let exchanged = || {
            (mappings.nvme.iter().map(|n| (&n.bdf, mappings.marks.nvme)))
                .chain((mappings.eni.iter()).map(|e| (&e.eni.bdf, mappings.marks.eni)))
                .try_for_each(|(bdf, mark)| self.exchanged(bdf, mark))
        };
        let eni = eni.map(|(wanted, checked)| (wanted, checked, mappings.marks.eni));
        if let Err(error) = self
            .move_recorded(request, controller, eni, &mut moved, read, asked)
            .and_then(|()| exchanged())
        {
            let error = match (self.restore_moved(&mappings, &moved), &earlier) {
                (Ok(()), Some(earlier)) => match earlier_again(earlier, &error.refusal()) {
                    Ok(()) => error,
                    Err(both) => unkept(both),
                },
                (Ok(()), None) => match checkpoint::step("unlink", "", || {
                    Mappings::discard_in(lock.directory(), record)
                }) {
                    Err(discard) => {
                        // If removal and the record's metadata lookup both fail, the thread retains the device
                        // locks because an unlink may still await a directory sync.
                        if lock.directory().link_metadata(record).is_err() {
                            let kept = (self.state_dir.clone(), devices);
                            UNSYNCED.with_borrow_mut(|unsynced| unsynced.push(kept));
                        }
                        match moved.is_empty() {
                            true => unkept(discard),
                            false => {
                                let text = format!(
                                    "{discard}, in the removal of the bind's record behind: {}",
                                    error.refusal()
                                );
                                unkept(io::Error::new(discard.kind(), text))
                            }
                        }
                    }
                    Ok(()) => error,
                },
                (Err(restore), _) => {
                    return Err(BindError::Unrestored(Box::new((error, restore))));
                }
            };
            return Err(match error {
                BindError::Step { step, error, state } => BindError::Step {
                    step,
                    error,
                    state: self.state(&state.bdf),
                },
                other => other,
            });
        }
        Ok(mappings)
    }

    /// Checks the instance mark at `bdf` against `recorded`, the mark from
    /// the bind's first capture.
    fn exchanged(&self, bdf: &str, recorded: Marked) -> Result<(), BindError> {
        match self.host.instance_mark(bdf) == recorded {
            true => Ok(()),
            false => Err(BindError::Exchanged {
                bdf: bdf.to_owned(),
            }),
        }
    }

    /// Repeats each device's checks and the loaded modules' identity under
    /// the device locks the caller holds, then moves it, the controller
    /// first, noting each device in `moved` before its first driver write.
    /// Between the controller's checks and its move the kernel counts the
    /// namespace's open files ([`recount`]): the `unbind` write follows
    /// only a claim that read the size a first open sets, whose open found
    /// none outside the binder unless a file was opened afresh, or another
    /// process set that size, between the count's two claims.
    /// Every bind holds a device's lock from its ownership check through its
    /// move, so of two binds naming one device, the second finds it locked,
    /// recorded or on `vfio-pci` and moves nothing.
    ///
    /// ROUTE-STEP: from ahead of a bind's last capture of an ENI to the end
    /// of that interface's move, no replay of another owner, a release's or
    /// a failed bind's rollback's, runs its route step. The ENI's second
    /// check and its move run under the host's route-step lock
    /// ([`Self::route_step`]), taken behind the controller's move and let
    /// go by an unlock when the ENI's move has ended or failed, ahead of a
    /// rollback's own acquisition, which then waits for no copy of this
    /// hold's open file (`RouteStepHold` in `lock.rs`). The detach takes
    /// the ENI's addresses off the host, and where no other interface of
    /// the host holds an address the kernel removes with it each
    /// main-table route whose preferred source is that address, on
    /// whatever device the route stands, and refuses such a route from
    /// then on. A route of another owner's replay that names
    /// such a source therefore stands at the capture, which refuses the
    /// bind with the ENI unmoved where its listings show the route
    /// ([`HostRoutes`] states what two listings that agree can still leave
    /// out), or is asked of
    /// the kernel behind the detach, which refuses it, so that the replay
    /// fails its `network` step with its record kept. The lock orders the
    /// replays and the binds that take it and is no snapshot of the host's
    /// routes. The capture reads its listings of routes and rules again until
    /// two runs that count agree, with no run that counts between them,
    /// and hold each line of the runs before them
    /// ([`Kernel::start_settled_listing`]), so no one change of the
    /// route table between two of the kernel's replies hides a route from
    /// both. Two runs that agree and lack a route that a run of the read
    /// before them printed, as a route that leaves the table between two
    /// runs is, do not settle the read, which
    /// refuses the bind with `"ip"` where no two later runs agree and hold
    /// that route: a route that every run of the read
    /// leaves out, one that left ahead of every run's listing of it among
    /// them, and a route
    /// that another program writes, pass the capture; on IPv6 the deletion
    /// of a route that left so can still move the census and keep a run
    /// from counting. An acquisition that
    /// fails, behind a wait of 180 seconds among others, fails the bind's
    /// `network` step ahead of the capture: the ENI is noted in no `moved`
    /// and gets no driver write.
    fn move_recorded(
        &self,
        request: &BindRequest<'_>,
        controller: Option<(DeviceRequest<'_>, Controller, DeviceState, File, Marked)>,
        eni: Option<(EniRequest<'_>, EniChecked, Marked)>,
        moved: &mut Vec<(String, HeldDirectory)>,
        read: &Cell<Listings>,
        asked: &RefCell<Vec<&'static str>>,
    ) -> Result<(), BindError> {
        let session = eni.as_ref().map(|(eni, ..)| eni);
        if let Some((device, controller, original, first_claim, mark)) = controller {
            drop(first_claim);
            let (again, state, claim, node, function) =
                checkpoint::step("secondCapture", &controller.bdf, || {
                    self.preflight(&device, request.posture, true, asked)
                })?;
            if again != controller || state != original {
                return Err(BindError::Changed);
            }
            self.host
                .check_wc_loaded(request.wc)
                .map_err(BindError::Wc)?;
            self.cover_session(session)?;
            self.exchanged(&controller.bdf, mark)?;
            // The walk's readings can miss an open file that no table
            // shows as they read it. The kernel's own count misses none
            // that exists from the count's set of the size to the claim's
            // last open, unless another process set the device's block size
            // between the count's two claims, and its refusal comes
            // before the device is noted as moved and before its first
            // driver write. The count opens the node the check claimed, by
            // the path the check opened.
            let (claim, geometry) = recount(&self.kernel, &node, &controller.namespace, claim)
                .map_err(BindError::Identity)?;
            if geometry != (controller.sector_size, controller.capacity) {
                return Err(BindError::Changed);
            }
            self.exchanged(&controller.bdf, mark)?;
            moved.push((controller.bdf.clone(), function));
            if let Some((bdf, held)) = moved.last() {
                self.move_to_vfio(bdf, KERNEL_DRIVER, Some(claim), held)?;
            }
        } else {
            self.cover_session(session)?;
        }
        if let Some((eni, checked, mark)) = eni {
            let bdf = checked.binding.eni.bdf.clone();
            // ROUTE-STEP: held from here to the end of this block, for the invariant this function's doc states.
            let _route_step = self.route_step(&bdf)?.unlocked_at_drop();
            let function = self.function(&bdf).map_err(|error| match error.kind() {
                io::ErrorKind::NotFound => BindError::Eni(EniError::NotFound),
                _ => BindError::Eni(EniError::Attribute("device")),
            })?;
            checkpoint::step("secondCapture", &bdf, || {
                self.eni_second_check(&eni, request.posture, checked, read)
            })?;
            self.host
                .check_wc_loaded(request.wc)
                .map_err(BindError::Wc)?;
            self.exchanged(&bdf, mark)?;
            moved.push((bdf, function));
            if let Some((bdf, held)) = moved.last() {
                self.move_to_vfio(bdf, ENA_DRIVER, None, held)?;
            }
        }
        if moved.iter().any(|(bdf, held)| !self.names(bdf, held)) {
            return Err(BindError::Changed);
        }
        Ok(())
    }

    fn lock_device(&self, bdf: &str) -> Result<DeviceLock, BindError> {
        DeviceLock::acquire(&self.host.under_root(Path::new(DEVICE_LOCKS)), bdf)
            .map_err(BindError::Lock)
    }

    /// ROUTE-STEP: takes the host's route-step lock ([`RouteStepLock`]) in
    /// the device lock directory for a step on the ENI at `bdf`: a replay's
    /// route step ([`Self::restore_net_at`]), or a bind's last capture of
    /// the ENI and its move ([`Self::move_recorded`]). The caller holds its
    /// owner lock and the ENI's device lock by then and acquires no lock
    /// under this one. The lock waits for its holder, for 180 seconds at
    /// the most.
    ///
    /// # Errors
    ///
    /// The `network` step, with the device's state and an error that names
    /// the lock and its directory and carries a [`RouteStepRefusal`], for
    /// an acquisition that fails, as on a lock directory that no longer
    /// passes its checks or behind a wait that reached its bound.
    fn route_step(&self, bdf: &str) -> Result<RouteStepLock, BindError> {
        let locks = self.host.under_root(Path::new(DEVICE_LOCKS));
        RouteStepLock::acquire(&locks).map_err(|error| BindError::Step {
            step: "network",
            error: Some(RouteStepRefusal::error(&locks, error)),
            state: self.state(bdf),
        })
    }

    /// Refuses with `OtherOwner` when a mappings file in one of `others`
    /// blocks a device in `devices`, and with `Mappings` when one of `others` is
    /// not a readable directory or holds a mappings file that is
    /// unreadable, malformed or of another format version, a file with a
    /// well-formed value the read refuses among the malformed. It visits
    /// `others` in order, reads each present mappings file once,
    /// checks for a match in `devices`, and returns the first refusal. The
    /// caller holds every device lock of `devices`, so each other owner that
    /// takes the device locks keeps its record of those devices unchanged
    /// meanwhile. An entry naming the directory `lock` holds, by device and
    /// inode, is skipped, so one list of every owner's directory serves
    /// each owner. The skip reads the lock's descriptor, so a directory
    /// that the binder's state path names in the locked directory's place
    /// is consulted as another owner's.
    ///
    /// `check_unrecorded` looks up and reads each record through one directory descriptor, and refuses with
    /// `Mappings(Format("state directory"))` when the entry of `others` names another directory once the record
    /// is read or confirmed absent. It returns `RecordChanged` with the entry of `others` when either lookup
    /// finds an entry at the record's name and the read returns `NotFound`.
    ///
    /// KERNEL-LOCAL applies to the binder's own state directory and each entry in `others`. `check_unrecorded`
    /// reads the file system type on the opened descriptor before any other read of the entry, and returns
    /// `Mappings(Io(..))` carrying the entry's [`StateDirRefusal`] when `local_fs::local` refuses the type or
    /// the read fails.
    ///
    /// After the type check, `check_unrecorded` applies [`Trusted::of_directory`] to the owner and mode of the
    /// opened descriptor. `check_unrecorded` returns `Mappings(Io(..))` carrying the entry's
    /// [`StateDirRefusal`] if [`Trusted::of_directory`] rejects the directory. On acceptance, `check_unrecorded`
    /// reads the record through [`Trusted::ruled`].
    fn check_unrecorded(
        &self,
        lock: &OwnerLock,
        devices: &[Consulted<'_>],
        others: &[PathBuf],
        caller: Consult,
    ) -> Result<(), BindError> {
        let io = |error| BindError::Mappings(MappingsError::Io(error));
        let replaced = || BindError::Mappings(MappingsError::Format("state directory"));
        let changed = |state_dir: &PathBuf| BindError::RecordChanged {
            state_dir: state_dir.clone(),
        };
        let absent = |lookup: &io::Result<fs::Metadata>| matches!(lookup, Err(error) if error.kind() == io::ErrorKind::NotFound);
        let own = lock.directory().metadata().map_err(io)?;
        let name = OsStr::new(MAPPINGS_NAME);
        for state_dir in others {
            let held =
                HeldDirectory::open(state_dir).map_err(|error| match fs::metadata(state_dir) {
                    Ok(_) if error.kind() == io::ErrorKind::NotADirectory => replaced(),
                    _ => io(error),
                })?;
            let fault = match held.file_system_type() {
                Ok(kind) if local_fs::local(kind) => None,
                Ok(kind) => Some(StateDirFault::Untrusted(PathFault::FileSystem(kind))),
                Err(error) => Some(StateDirFault::Unexamined(PathFault::Unread, error)),
            };
            if let Some(fault) = fault {
                return Err(io(StateDirRefusal::new(state_dir.clone(), fault).into()));
            }
            if held.is(&own).map_err(io)? {
                continue;
            }
            let user = held.metadata().map_err(io)?;
            let trusted = match Trusted::of_directory(user.uid(), user.mode()).map_err(io)? {
                Ok(trusted) => trusted,
                Err(fault) => {
                    let fault = StateDirFault::Untrusted(fault);
                    let refusal = StateDirRefusal::new(state_dir.clone(), fault);
                    return Err(io(refusal.held_by(user.uid(), user.mode()).into()));
                }
            };
            let ahead = held.link_metadata(name);
            #[cfg(test)]
            super::replay_control::act_ahead_of("consultRead");
            let read =
                |rule: &dyn Fn(&fs::Metadata) -> bool| Mappings::read_in_where(&held, name, rule);
            let mappings = match trusted.ruled(&mappings_path(state_dir), read) {
                Ok(mappings) => Some(mappings),
                Err(MappingsError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
                    match ahead {
                        lookup if absent(&lookup) => {}
                        Err(lookup) => return Err(io(lookup)),
                        Ok(_) => return Err(changed(state_dir)),
                    }
                    #[cfg(test)]
                    super::replay_control::act_ahead_of("confirmAbsent");
                    match held.link_metadata(name) {
                        lookup if absent(&lookup) => {
                            // The sync makes an earlier unlink in that directory durable.
                            Mappings::sync_in(&held).map_err(|error| {
                                let text = format!(
                                    "no record stands in {} and that directory's sync failed: {error}",
                                    state_dir.display()
                                );
                                io(io::Error::other(text))
                            })?;
                            None
                        }
                        Err(lookup) => return Err(io(lookup)),
                        Ok(_) => return Err(changed(state_dir)),
                    }
                }
                Err(error) => return Err(BindError::Mappings(error)),
            };
            let still = HeldDirectory::open(state_dir)
                .and_then(|still| still.metadata())
                .map_err(io)?;
            if !held.is(&still).map_err(io)? {
                return Err(replaced());
            }
            let Some(mappings) = mappings else {
                continue;
            };
            let (instance, boot) = self.host.shown_instance_and_boot().ok_or(BindError::Host)?;
            let current = mappings.check_current(&instance, &boot);
            let formed = formed_boot_id(&mappings.boot) && formed_boot_id(&boot);
            let earlier = matches!(current, Err(MappingsError::Boot)) && formed;
            let recorded = (mappings.nvme.iter())
                .map(|n| (&n.bdf, &n.serial))
                .chain(mappings.eni.iter().map(|e| (&e.eni.bdf, &e.eni.id)));
            for (bdf, name) in recorded {
                let boot = || mappings.boot.clone();
                let at = || bdf.clone();
                let there = |device: &&Consulted<'_>| device.bdf == bdf.as_str();
                let named = |device: &&Consulted<'_>| device.name == name.as_str();
                let unheld =
                    |device: &&Consulted<'_>| there(device) && !named(device) && !(device.held)();
                let running = |device: &&Consulted<'_>| {
                    there(device) && (caller != Consult::Clear || named(device))
                };
                let held = match earlier {
                    true => (devices.iter())
                        .find(|device| caller == Consult::Bind && named(device))
                        .map(|device| {
                            let (boot, at) = (boot(), at());
                            (device, OtherRecord::Named { boot, at })
                        })
                        .or_else(|| {
                            (devices.iter().find(unheld))
                                .map(|device| (device, OtherRecord::Unheld { boot: boot() }))
                        }),
                    false => match &current {
                        Ok(()) => (devices.iter().find(running))
                            .map(|device| (device, OtherRecord::Running)),
                        Err(_) => {
                            (devices.iter().find(there)).map(|device| (device, OtherRecord::Other))
                        }
                    },
                };
                if let Some((device, record)) = held {
                    return Err(BindError::OtherOwner {
                        bdf: device.bdf.to_owned(),
                        state_dir: state_dir.clone(),
                        record,
                    });
                }
            }
        }
        Ok(())
    }

    /// Moves `bdf` from `driver`, the kernel driver the second check found
    /// it on, to `vfio-pci` through its own override, releasing `claim`
    /// between the unbind and the bind. The unbind goes through `driver`'s
    /// own [unbind file](Host::unbind_file), which the kernel refuses with
    /// `ENODEV` when another driver holds the device as the write arrives,
    /// so a device moved before then gets no unbind.
    fn move_to_vfio(
        &self,
        bdf: &str,
        driver: &str,
        claim: Option<File>,
        function: &HeldDirectory,
    ) -> Result<(), BindError> {
        let attribute = function.anchored();
        self.write("override", bdf, attribute.join("driver_override"), VFIO)?;
        if !self.names(bdf, function) {
            return Err(BindError::Changed);
        }
        self.write("unbind", bdf, self.host.unbind_file(driver), bdf)?;
        drop(claim);
        if !self.names(bdf, function) {
            return Err(BindError::Changed);
        }
        self.write("bind", bdf, self.host.bind_file(VFIO), bdf)?;
        self.expect("bind", bdf, VFIO, Some(VFIO))?;
        if self.names(bdf, function) {
            Ok(())
        } else {
            Err(BindError::Changed)
        }
    }

    /// Restores the recorded devices whose address is in `moved`, under the
    /// device locks the bind holds, the ENI with its network state.
    fn restore_moved(
        &self,
        mappings: &Mappings,
        moved: &[(String, HeldDirectory)],
    ) -> Result<(), BindError> {
        let held = |bdf: &String| {
            let found = moved.iter().find(|(moved, _)| moved == bdf);
            found.map(|(_, held)| VfioUnbind::Moved(held))
        };
        let nvme = (mappings.nvme.as_ref())
            .and_then(|n| Some((n, held(&n.bdf)?)))
            .map_or(Ok(()), |(n, unbind)| {
                let (driver, original) = (&n.original_driver, n.original_override.as_deref());
                self.restore(&n.bdf, driver, original, unbind)
            });
        let eni = (mappings.eni.as_ref())
            .and_then(|e| Some((e, held(&e.eni.bdf)?)))
            .map_or(Ok(()), |(e, unbind)| self.restore_eni(e, unbind));
        nvme.and(eni)
    }

    /// Restores every recorded device under the device locks the caller
    /// holds, the ENI with its network state, unbinding from `vfio-pci` only
    /// the devices in `guarded`.
    fn restore_recorded(
        &self,
        mappings: &Mappings,
        guarded: &[&String],
        left: &[Left],
        pins: &[(&String, HeldDirectory)],
    ) -> Result<(), BindError> {
        let unbind = |bdf: &String| {
            let pin = pins.iter().find(|(pinned, _)| *pinned == bdf);
            pin.map(|(_, held)| VfioUnbind::Guarded(guarded, held))
                .ok_or(BindError::Changed)
        };
        let stands = |bdf: &String| !left.iter().any(|left| &left.bdf == bdf);
        let controller = mappings.nvme.as_ref().filter(|n| stands(&n.bdf));
        let nvme = controller.map_or(Ok(()), |n| {
            let (driver, original) = (&n.original_driver, n.original_override.as_deref());
            self.restore(&n.bdf, driver, original, unbind(&n.bdf)?)
        });
        let eni = (mappings.eni.as_ref())
            .filter(|e| stands(&e.eni.bdf))
            .map_or(Ok(()), |e| self.restore_eni(e, unbind(&e.eni.bdf)?));
        nvme.and(eni)
    }

    fn restore_eni(&self, binding: &EniBinding, unbind: VfioUnbind<'_>) -> Result<(), BindError> {
        self.restore(
            &binding.eni.bdf,
            &binding.original_driver,
            binding.original_override.as_deref(),
            unbind,
        )?;
        (self.host.leader_network("network")).map_err(BindError::Eni)?;
        self.restore_net(binding)
    }

    /// Finds the ENI's network device again by its MAC once `ena` holds it,
    /// then restores its MTU, link state, addresses and routes, in that
    /// order with host-scope routes first, then link-scope routes and every
    /// other route with no gateway, then the rest, through the `ip` runs of
    /// [`Self::restore_net_at`], whose writing commands name the device
    /// by its interface index. Each address is assigned with a forever
    /// lifetime and stays until removed; renewing a DHCP lease or handing
    /// the device back to a network manager is the deployment's step after
    /// release.
    ///
    /// The kernel names a returning device by enumeration, and udev may rename
    /// it at any time. A rename keeps the index, so it fails no command of a
    /// running batch; one that lands before the index is read fails the
    /// replay before its first command. A failed replay looks the device up
    /// again and runs again from its first command when the device's name
    /// changed: at once, or one
    /// interval later for a rename still pending when the replay failed. A
    /// rerun converges on the record: the MTU, link and address commands
    /// set or replace state, as each `route replace` does,
    /// and the route read of the rerun finds a route an earlier run appended
    /// on the device, where the device's listing prints it in its recorded
    /// words and a route that is not the device's still holds its key at
    /// that run, and gives it no command. [`HostRoutes`] names the states in
    /// which a rerun does not converge: an appended route the listing prints
    /// in other words than the record's is appended again, and one that
    /// stands behind another route of the device with no other device's
    /// route left under its key is replaced, and the kernel refuses both. A
    /// failure under an unchanged name, or after [`NETDEV_RETURN`] reruns,
    /// fails the step with that replay's error; a lookup that finds no
    /// device fails it as `Network`. A failed acquisition of the route-step
    /// lock ([`RouteStepRefusal`]) fails the step at once, under any name:
    /// the lock is the host's, and a rerun would replay the addresses and
    /// then try to acquire the same host lock again.
    fn restore_net(&self, binding: &EniBinding) -> Result<(), BindError> {
        let mut netdev = self.returned_netdev(binding)?;
        let mut renames = 0;
        loop {
            let error = match self.restore_net_as(binding, &netdev) {
                Ok(()) => return Ok(()),
                Err(error) => error,
            };
            if let BindError::Step {
                error: Some(cause), ..
            } = &error
                && RouteStepRefusal::of(cause)
            {
                return Err(error);
            }
            let mut now = self.returned_netdev(binding)?;
            if now == netdev {
                self.kernel.settle(NETDEV_INTERVAL);
                now = self.returned_netdev(binding)?;
            }
            if now == netdev || renames == NETDEV_RETURN {
                return Err(error);
            }
            renames += 1;
            netdev = now;
        }
    }

    /// The ENI's network device under `ena`, found by its MAC and recorded PCI function within [`NETDEV_RETURN`] lookups.
    fn returned_netdev(&self, binding: &EniBinding) -> Result<String, BindError> {
        (0..NETDEV_RETURN)
            .find_map(|attempt| {
                if attempt > 0 {
                    self.kernel.settle(NETDEV_INTERVAL);
                }
                let found: Vec<String> = self
                    .host
                    .netdevs_with_mac(binding.eni.mac)
                    .ok()?
                    .into_iter()
                    .filter(|netdev| {
                        (self.host).netdev_carries_on(netdev, binding.eni.mac, &binding.eni.bdf)
                    })
                    .collect();
                <[String; 1]>::try_from(found).ok().map(|[one]| one)
            })
            .ok_or_else(|| BindError::Network(self.state(&binding.eni.bdf)))
    }

    /// Restores the recorded MTU, link state, addresses and routes on the
    /// ENI, found as `netdev`, through the `ip` runs of
    /// [`Self::restore_net_at`].
    ///
    /// A name can pass to another device: udev renames the ENI, and the
    /// kernel gives the vacated enumerated name to the next device that
    /// reaches a driver. Every command that writes, and the route read's
    /// listing by device, therefore names the device by its
    /// interface index, which stays with a device through its renames. The
    /// kernel gives an index to another device only once the device that
    /// held it has left the namespace, so the index names the ENI while the
    /// ENI stays registered there, through the replay's last command. The
    /// index counts only when the device it was read from sits on the
    /// recorded function ([`Host::netdev_index_on`]);
    /// [`Self::restore_net_at`] then replays the record at that index.
    /// Otherwise the step fails as `NotFound` before any command runs, and
    /// the caller looks the device up again.
    pub(super) fn restore_net_as(
        &self,
        binding: &EniBinding,
        netdev: &str,
    ) -> Result<(), BindError> {
        let index = self
            .host
            .netdev_index_on(netdev, &binding.eni.bdf)
            .ok_or_else(|| self.network_failed(binding, io::ErrorKind::NotFound.into()))?;
        self.restore_net_at(binding, index)
    }

    /// The failure of `binding`'s `network` step with `error`.
    fn network_failed(&self, binding: &EniBinding, error: io::Error) -> BindError {
        BindError::Step {
            step: "network",
            error: Some(error),
            state: self.state(&binding.eni.bdf),
        }
    }

    /// Lists the host's links (`ip LINKS`) and holds the listing to what a
    /// replay needs of it: the closed form, one device at `index` whose
    /// word `if<index>` no other device holds ([`listing::device_at`]), and
    /// that device an Ethernet device with the recorded MAC
    /// ([`listing::Link::holds_mac`]). Returns the device's name where no
    /// other device of the listing carries it
    /// ([`listing::sole_name`]).
    ///
    /// # Errors
    ///
    /// The `network` step's failure: with the run's error for a failed
    /// listing run, `InvalidData` for a listing outside the form and for a
    /// device at the index that lacks its type or its address, and
    /// `NotFound` for no device or two at an index, for a word another
    /// device holds and for another type or MAC than the recorded one.
    fn listed_eni(&self, binding: &EniBinding, index: u32) -> Result<Option<String>, BindError> {
        let failed = |error| self.network_failed(binding, error);
        let listing = self.kernel.list("ip", &LINKS, "").map_err(failed)?;
        // The closed form refuses the listing whole ahead of any reading of it.
        let refused = |refusal: listing::Refusal| failed(refusal.into());
        let [devices] = listing::arrays(&listing).map_err(refused)?;
        let links = listing::links(&devices).map_err(refused)?;
        let own = listing::device_at(&links, index).map_err(refused)?;
        if !own.holds_mac(binding.eni.mac).map_err(refused)? {
            let text = "the link at the interface index holds another MAC than the recorded one";
            return Err(failed(io::Error::new(io::ErrorKind::NotFound, text)));
        }
        Ok(listing::sole_name(&links, own).map(str::to_owned))
    }

    /// Restores the recorded MTU, link state, addresses and routes on the
    /// device at interface index `index`. Every command that writes names
    /// the device as `if<index>`. One `ip -batch` sets the MTU, the link
    /// state and the addresses; a settled listing run of `ip IP_SHOW` then
    /// reads the host's IPv4
    /// routes ([`HostRoutes`]), the device's own by the same word, and one
    /// `ip LINKS` behind it lists the host's links again; and one
    /// more `ip -batch` writes the routes, where a route needs a command. Either
    /// batch runs as several, each continuing where the one before ended,
    /// when one `ip` process would misread a word as
    /// [`rereads_name_after_number`] tells.
    ///
    /// A recorded route is written by `route replace` where no route that is
    /// not the device's stands under its destination, type of service and
    /// metric. Where one stands, as the prefix route of another interface of
    /// the subnet does, a replace would be refused where the device's route
    /// already stands behind that route, and would otherwise write over the
    /// first route there: the recorded route then gets no command where the device's own
    /// listing already holds it, and `route append` where it does not, which
    /// adds it behind the other route. A failed read of the routes, a read
    /// beside which `ip` wrote to its standard error among them, a
    /// line of either route listing the reader cannot read, and a link
    /// listing behind them that the first listing's rule refuses fail the step
    /// behind the addresses and ahead of every route command. A failed
    /// bind's rollback restores through this function as a release does.
    ///
    /// `ip` reads a device word as a name or altname before it reads `if<N>`
    /// as an index, so the word counts only when a link listing, the
    /// JSON of `ip -json link show` read in the binder's closed
    /// form ([`listing`]), shows one device at the index and no other
    /// device holding the word as its name or among its alternative names
    /// ([`listing::device_at`]). The replay lists the links twice
    /// ([`Self::listed_eni`]): ahead of its first command, and behind the
    /// route listings of its route read. A
    /// device that takes the word behind the first
    /// listing takes the commands ahead of the route read, and one that
    /// takes it behind the second takes the route commands. A
    /// word another device holds at a listing, and a listing
    /// with no device at the index or with two at one index, fail the step as
    /// `NotFound`, and a listing outside the
    /// closed form fails it as `InvalidData`: before any command runs at
    /// the first listing, and ahead of every route command at the second.
    /// A listing beside which
    /// `ip` wrote to its standard error, as it does for a dump the kernel
    /// flagged as interrupted and for a reply that reached it cut short,
    /// may lack the device that holds the word, and fails the
    /// step as a failed read; so does such a read of the routes. Each link
    /// listing is a listing run ([`Kernel::list`]). The route read is a
    /// settled one ([`Kernel::start_settled_listing`]): `ip` runs again
    /// until two runs in a row agree and hold each line of the runs before
    /// them, six runs at the
    /// most, and a read of which none do fails the step as a failed read.
    /// The batches that write are neither, and no
    /// text on their standard error fails them.
    ///
    /// `ip` looks the word `all` up among the host's table names before it
    /// reads it as every table, and the route listings of a host that
    /// names a table `all` hold that one table. A read whose listings no
    /// route shows to be of every table ([`HostRoutes::of_every_table`])
    /// fails the step ahead of every route command, unless the record
    /// holds no route.
    ///
    /// The index names the ENI while the ENI stays registered in its
    /// network namespace, and the kernel gives a freed index to another
    /// device. Each of the two link listings shows
    /// the device at `index` with its hardware address: an object of
    /// `index` whose `link_type` and `address` do not read `ether` and the
    /// recorded MAC ([`listing::Link::holds_mac`]) fails the step as `NotFound`, before any
    /// command at the first listing and ahead of every route command at the
    /// second. An object of `index` that lacks one of the two members,
    /// or holds one that is no string, fails the step as `InvalidData`. A
    /// rename keeps the index and the address and fails
    /// neither. A device that takes the index behind the second listing, or
    /// an Ethernet device given the recorded MAC, takes the commands that follow.
    ///
    /// ROUTE-STEP: behind the addresses the replay takes the host's
    /// route-step lock ([`Self::route_step`], which states the lock's
    /// order, its wait and its refusal) and holds it from ahead of the
    /// route read to its return, behind its last route command, and starts
    /// each route batch holding the lock's open file, which that `ip`
    /// keeps to its exit. The route listings and the link listing behind
    /// them run while the replay holds the lock. So no replay of another
    /// owner on the host makes
    /// its route read or runs a route command, and no bind of another
    /// owner makes its last capture of an ENI or moves it
    /// ([`Self::move_recorded`]), until this replay has returned and each
    /// `ip` that writes its routes has exited. An acquisition that fails
    /// fails the step behind the addresses and ahead of the route read.
    pub(super) fn restore_net_at(&self, binding: &EniBinding, index: u32) -> Result<(), BindError> {
        let failed = |error| self.network_failed(binding, error);
        let device = format!("if{index}");
        let netdev = device.as_str();
        // The index names the ENI only while the ENI stays registered. The lookup found the ENI at this
        // index by its MAC and function; a device that took the index behind the ENI's leave shows another
        // MAC in the index's object, here or in the listing of the route read.
        self.listed_eni(binding, index)?;
        let NetState {
            mtu,
            up,
            addresses,
            routes,
        } = &binding.net;
        let mtu_text = mtu.to_string();
        let set_mtu = vec!["link", "set", "dev", netdev, "mtu", mtu_text.as_str()];
        let link = vec![
            "link",
            "set",
            "dev",
            netdev,
            if *up { "up" } else { "down" },
        ];
        let addresses = addresses.iter().map(|address| {
            let mut words = vec!["addr", "replace"];
            words.extend(address.split_whitespace());
            words.extend(["dev", netdev]);
            words
        });
        // The kernel refuses a route through a gateway that no route of a
        // nearer scope reaches ("Nexthop has invalid gateway"), and the
        // listing may show a gateway route before the route that reaches its
        // gateway. Host-scope routes therefore replay first, then link-scope
        // routes and every other route with no gateway, then the rest, each
        // group in recorded order.
        let mut ordered: Vec<&str> = routes.iter().map(String::as_str).collect();
        ordered.sort_by_cached_key(|route| replay_order(route));
        let unpassable = || failed(io::ErrorKind::InvalidInput.into());
        // Every word is judged before the first run, so a word `ip -batch` cannot pass fails the step with
        // nothing replayed. A route's verb is chosen behind the addresses, and no verb changes what passes.
        let ahead = inputs([set_mtu, link].into_iter().chain(addresses)).ok_or_else(unpassable)?;
        let shows = HostRoutes::shows(netdev).ok_or_else(unpassable)?;
        if batch(ordered.iter().map(|route| route.split_whitespace())).is_none() {
            return Err(unpassable());
        }
        // `ip -batch` stops at the first command that fails, and the first run that fails ends the replay.
        let run = |input: &String| {
            self.kernel
                .run("ip", &["-batch", "-"], input)
                .map(drop)
                .map_err(failed)
        };
        ahead.iter().try_for_each(run)?;
        // ROUTE-STEP: held to this function's return, for the span this function's doc states. A replay
        // that waited here then reads the routes this replay wrote. This replay's addresses stand by then:
        // the address batch above runs ahead of the lock.
        let route_step = self.route_step(&binding.eni.bdf)?;
        // The kernel flags no route listing whose table changed between two of its replies, so the
        // read is a settled one: `ip` runs again until two runs in a row agree and hold each line of
        // the runs before them.
        let shown = (self.kernel.start_settled_listing("ip", &IP_SHOW, None))
            .and_then(|read| read.feed(&shows).finish())
            .map_err(failed)?;
        // The link listing behind the route listings shows the device at the index again, behind the
        // addresses: it is held to the first listing's rule and to the recorded MAC ahead of every
        // route command, and gives the device's name as it then stands.
        let name = self.listed_eni(binding, index)?;
        let host = HostRoutes::read(&shown, index, name.as_deref()).map_err(failed)?;
        // A record with no route runs no route command, so the judgment of the tables is not asked of
        // its listings. Its release still runs the route read, and fails where the read fails.
        if ordered.is_empty() {
            return Ok(());
        }
        // Each verb is chosen behind that judgment: listings of one table may have left out the route
        // a replace would write over.
        let host = host.of_every_table().map_err(failed)?;
        let routes = ordered.iter().filter_map(|route| {
            // A recorded route that stands on the device beside another route of its key gets no command.
            let verb = host.verb(route)?;
            let mut words = vec!["route", verb];
            words.extend(route.split_whitespace());
            words.extend(["dev", netdev]);
            Some(words)
        });
        // ROUTE-STEP: each route batch is started holding the lock's open file, which its `ip` keeps to its
        // exit: the lock outlasts this replay's return, and its process, for as long as that `ip` lives.
        let held = route_step.as_fd();
        let hold = |input: &String| {
            self.kernel
                .run_holding("ip", &["-batch", "-"], input, held)
                .map(drop)
                .map_err(failed)
        };
        inputs(routes)
            .ok_or_else(unpassable)?
            .iter()
            .try_for_each(hold)
    }

    /// Returns `bdf` to its recorded driver and override.
    ///
    /// An unbound device binds with its override set to the original
    /// driver's name, since the PCI core matches a device that has an
    /// override against the named driver alone. The recorded override is
    /// written after the bind. A device found on a driver other than its
    /// original one is unbound only as `unbind` allows; otherwise, or when
    /// its driver cannot be read, the restore refuses with `Changed` and
    /// leaves the device where it is. The driver is read again after the
    /// unbind, since another actor can bind the device once it has none: a
    /// device that read finds on a driver other than its original one, or
    /// whose driver it cannot read, is refused the same way. A failed
    /// bind's restore first writes the recorded override back over the
    /// `vfio-pci` override the bind wrote, when the device still carries
    /// it; no other refusal writes.
    /// The unbind goes to that driver's own
    /// [unbind file](Host::unbind_file), which the kernel refuses when
    /// another actor has moved the device off it before the write arrives.
    fn restore(
        &self,
        bdf: &str,
        original_driver: &str,
        original_override: Option<&str>,
        unbind: VfioUnbind<'_>,
    ) -> Result<(), BindError> {
        let (held, override_file) = match unbind {
            VfioUnbind::Moved(held) => (held, held.anchored().join("driver_override")),
            VfioUnbind::Guarded(_, held) => (held, self.host.pci(bdf).join("driver_override")),
        };
        let written = |step, path, value: &str| {
            if !self.names(bdf, held) {
                return Err(BindError::Changed);
            }
            self.write(step, bdf, path, value)
        };
        let refuse = || {
            // A failed bind's own `vfio-pci` override goes back to the recorded one before the refusal.
            if matches!(unbind, VfioUnbind::Moved(_))
                && self.host.driver_override(bdf).flatten().as_deref() == Some(VFIO)
            {
                written(
                    "override",
                    override_file.clone(),
                    original_override.unwrap_or("\n"),
                )?;
            }
            Err(BindError::Changed)
        };
        let Some(found) = self.host.driver_link(bdf) else {
            return refuse();
        };
        if let Some(driver) = found.filter(|driver| driver != original_driver) {
            if !unbind.allows(bdf, &driver) {
                return refuse();
            }
            written("unbind", self.host.unbind_file(&driver), bdf)?;
        }
        match self.host.driver_link(bdf) {
            Some(None) => {
                written("override", override_file.clone(), original_driver)?;
                written("bind", self.host.bind_file(original_driver), bdf)?;
            }
            Some(Some(driver)) if driver == original_driver => {}
            // Another actor bound the device after the unbind, or its driver cannot be read.
            _ => return refuse(),
        }
        let recorded = original_override.unwrap_or("\n");
        written("override", override_file, recorded)?;
        self.expect("restore", bdf, original_driver, original_override)
    }

    /// Restores every recorded device once the application stopped, the
    /// ENI with its network state, then removes the mappings file. Its
    /// validation is the one [`RELEASE_SCOPE`] states.
    ///
    /// For a record of this instance and an earlier boot, release runs the
    /// clear. The clear checks that the recorded boot ID and the host's
    /// boot ID have the kernel's form. It acquires every recorded device's
    /// lock and checks `others` for those devices. It checks that each
    /// recorded device, at its recorded address, has a PCI pair the record
    /// admits and is bound to the kernel driver of its kind, and that the
    /// record names that driver as the original driver. The clear then
    /// removes the mappings file. Driver bindings, overrides and network
    /// settings stay unchanged. The restore runs the manifest check and
    /// holds the VFIO guards.
    ///
    /// Before its first write, the restore checks the running kernel and the
    /// loaded VFIO modules against the recorded manifest, then opens a VFIO
    /// group guard for every recorded device on `vfio-pci`. It holds the
    /// guards and the device locks through every unbind and restore, so no
    /// process opens one of those groups meanwhile. A device already on its
    /// recorded driver, or unbound, goes straight to restore. The restore
    /// skips a recorded address when `ids` contains at least one PCI pair and either the host shows another
    /// [`InstanceMark`] at the address than the record holds, or the address fails its device check and
    /// [`Host::function_left`] returns `true` for that address. Once release
    /// holds
    /// every recorded device's lock, release refuses with `OtherOwner` when
    /// the mappings file of one of `others`, the state directories of this
    /// host's other owners, records one of those devices, before any device
    /// check, restore or record change. Release protects the bindings of the
    /// owners `others` names; another owner's device on `vfio-pci` is
    /// protected only by its group guard, which refuses while that owner's
    /// application holds the group.
    ///
    /// # Errors
    ///
    /// `Lock` while the owner runs or another holder has a recorded device's
    /// lock, taken for every recorded device before any device's checks and
    /// held through the restores; `OtherOwner` when another owner's directory
    /// records a recorded device, checked once every lock is held and before
    /// any `NotRecorded` check; `RecordChanged` with the entry of `others`
    /// when, in that check, a lookup of another owner's record finds an
    /// entry and its read returns `NotFound`; `Mappings` for an unreadable
    /// or malformed file, a file of another format version, or a file
    /// from another instance, and for one of `others` that is not
    /// a readable directory or holds an unreadable, malformed or
    /// other-version file;
    /// `EarlierBoot` for a record of an earlier boot of this instance,
    /// where the recorded boot ID or the host's boot ID is not in the
    /// kernel's form or a recorded device fails the clear's device rule;
    /// `Wc` when the running kernel or VFIO modules differ from the recorded
    /// manifest; when restoring an ENI, `Eni(Names)` when the
    /// host's names files of `ip` are outside their closed form and
    /// `Mappings(Format("eni.routes"))` when a recorded route's word behind
    /// `tos` spells a number in another form than `ip` lists, each ahead of the
    /// device checks, the guards, every restore and every `ip` process;
    /// `NotRecorded` when an address no longer holds its
    /// recorded device on `vfio-pci`, its original driver or none, or its
    /// driver lookup fails, or when the controller's live PCI pair differs
    /// from the recorded pair or falls outside the PCI pairs the recorded
    /// kind's identity rows list, or when a record holds a mark and the host shows `None` at its address,
    /// unless `ids` contains at least one PCI pair and [`Host::function_left`] returns `true` there;
    /// `VfioInUse` while the kernel refuses a recorded device's VFIO group
    /// file because a process holds that file or one of the group's devices;
    /// `VfioGroup` when a guard cannot be verified; `Changed` when a device
    /// sits at its restore on a driver release may not unbind it from,
    /// `vfio-pci` without a guard or any third driver, which then writes
    /// nothing for it; `Network` when the device of an ENI selected for restoration fails to
    /// return; or the failed step with the device's actual state. The
    /// unlink runs only after the restore or the clear returns `Ok`. Every
    /// refusal and failure keeps the file, a failed unlink included, except
    /// a directory open or sync failing after the unlink, which returns its
    /// error as the `mappings` step with the file already removed.
    ///
    /// A record that the mappings read refuses for a well-formed value is a
    /// malformed file here: `Mappings(Format(..))` naming `eni.next_hops`,
    /// `eni.ipv4`, `eni.mac` or `eni.bdf`. Behind the owner lock and its sweep, the
    /// read of the release's own record returns it ahead of the checks of
    /// the record, the host and the devices and of every restore, and the
    /// check of the other owners' records returns it for a record of
    /// `others`. Release then writes no driver file and keeps its record.
    /// The field names the test that failed and not the line at fault: a
    /// wrong `eni.cidr` is refused as `eni.ipv4` or as `eni.next_hops`,
    /// an `eni.addresses` that lacks the address as `eni.ipv4`, and one PCI
    /// address for the controller and the ENI as `eni.bdf`.
    /// The refusal does not say whether the release's own record or a
    /// record of `others` was refused. The refusal changes nothing, and
    /// the record stays as it is. A record that an older build wrote is
    /// released by that build's own checked release, with the full list
    /// of the other owners. Every other case goes, with the record as it
    /// is, to the owner that the Escalation row of the bind runbook
    /// (`docs/runbooks/failover/RB-bind-volume.md`) names, and
    /// nothing is restored by hand on the record's word: a record that
    /// does not read can name a PCI address that another device holds
    /// now.
    ///
    /// Each replay of a release that restores an ENI waits up to 180
    /// seconds for the host's `RouteStepLock` when another owner's release,
    /// rollback or bind of an ENI holds the lock. If a replay fails to
    /// acquire the lock, the release keeps the mappings file and fails its
    /// `network` step, unless the controller's restore failed as well: the
    /// release then answers that restore's error, with the file kept.
    pub fn release(&self, others: &[PathBuf]) -> Result<(), BindError> {
        self.release_kept(others).0.map(drop)
    }

    /// `release_kept` returns the staging entries the owner lock's sweep retained, even if release later fails.
    pub fn release_kept(
        &self,
        others: &[PathBuf],
    ) -> (Result<Released, BindError>, Vec<super::KeptStaging>) {
        let (released, kept) = self.release_digested(others, None);
        (released.map(|(released, _)| released), kept)
    }

    /// [`release_kept`](Self::release_kept) for a caller that names the volume it expects the record to
    /// name. Behind the checks of the record's instance and boot and ahead of every device lock, the
    /// release compares `volume`, in its `vol-` form, with the volume the record names, and goes on as
    /// `release_kept` does only where the two are one: it restores a record of the running boot and
    /// clears a record of an earlier boot.
    ///
    /// # Errors
    ///
    /// The errors of [`release`](Self::release), and `OtherVolume` where the record names another volume
    /// than `volume`, or none, as the record of an ENI alone does, and where `volume` is no volume ID.
    /// `OtherVolume` follows a refusal of the owner lock, of the record's read, of the host's instance or
    /// boot ID and of the record's instance or boot, and precedes every device lock. It keeps the
    /// record, takes no device lock, reads no other owner's record, writes no driver file and runs no
    /// command.
    pub fn release_expecting(
        &self,
        others: &[PathBuf],
        volume: &str,
        detached: bool,
    ) -> (Result<Released, BindError>, Vec<super::KeptStaging>) {
        let (released, kept) =
            self.release_naming(others, None, Some(Named::Volume(volume, detached)));
        (released.map(|(released, _)| released), kept)
    }

    /// [`release_kept`](Self::release_kept) for a caller that names the identity of the record it was
    /// licensed for. The release compares `identity` with the record's own, letter for letter, behind the checks
    /// of the record's instance, boot, manifest and original drivers and ahead of every device lock. It refuses
    /// a record that differs in any part: one that holds a device which `identity` leaves out is another record.
    ///
    /// THE LIVE IDENTITY: over a record of the running boot, the release asks more of each recorded device
    /// that it is to restore, and nothing of one that left its address or whose address a function of
    /// another mark holds: it passes that address over and writes nothing there, as every release does. The
    /// driver that a device stands on tells what can be asked:
    ///
    /// - A controller on `nvme` shows a serial, and has to carry the recorded one at the recorded address. The
    ///   serial is read below the class entry that belongs to the PCI function which the release holds open.
    /// - An ENI on `ena` shows a MAC, and every release holds it to the recorded one.
    /// - On `vfio-pci` and on no driver a device shows neither. The record's mark, which every release
    ///   compares, then stands for its identity. Where the record states no mark for it, as a record of
    ///   format 4 does, the release refuses. A mark names the function and no driver, so it still names the
    ///   device that reaches its kernel driver between this look and the restore.
    ///
    /// On each of these drivers the record of a volume whose serial follows from its ID has to state that serial.
    ///
    /// The restore writes the driver files by address, and the kernel looks the address up at each write. The
    /// release compares the address with the function that it holds ahead of each write, so a function that took
    /// the address ahead of a comparison takes no write behind it, and one that takes it between the comparison
    /// and the write takes that write. Neither the held directory nor a VFIO guard reserves the address. The
    /// caller attaches and detaches nothing until the release has returned.
    ///
    /// The clear of a record of an earlier boot writes no driver and asks for no live identity: it compares
    /// the record alone.
    ///
    /// The comparison is of the three keys and of nothing else. A later bind of the same devices at the same
    /// addresses leaves a record of the same identity, in the boot of the first or in another, and `identity`
    /// names no boot. A disk whose serial its operator states is recorded under a name that the operator chose,
    /// so two such disks bound under one name at one address have one identity.
    ///
    /// # Errors
    ///
    /// The errors of `release_kept`, and two more, each with the record kept. `OtherIdentity` precedes every
    /// device lock, as `OtherVolume` does, and touches as little. `Unidentified` follows every other refusal of
    /// the release ahead of its restore and precedes its first driver write.
    pub fn release_identified(
        &self,
        others: &[PathBuf],
        identity: &RecordIdentity,
    ) -> (Result<Released, BindError>, Vec<super::KeptStaging>) {
        let (released, kept) = self.release_naming(others, None, Some(Named::Record(identity)));
        (released.map(|(released, _)| released), kept)
    }

    /// [`release_kept`](Self::release_kept) with the digest of the record the release consumed beside its
    /// outcome, for the record of the digest `expected` alone where the caller gives one. `release_kept`
    /// calls this with no expected digest and drops the returned digest.
    ///
    /// THE RELEASE'S RECORD: the digest of a successful release is the SHA-256, as 64 lowercase hexadecimal
    /// digits, of exactly the bytes that its one read of the record decoded under the owner lock, taken in
    /// the call that decoded them. The release reads the record for the digest at no other time, ahead of
    /// the lock or behind that read. A caller that read the record ahead of the release holds the digest of
    /// its own read, and the two are equal only where the release consumed the bytes that caller read.
    ///
    /// A caller that gives the digest of its own read as `expected` has the release hold the two equal:
    /// the release compares `expected` with the digest of its locked read directly behind that read, ahead
    /// of the host's instance and boot, of every device lock, driver write and network restore and of the
    /// record's unlink. Where they differ it returns `RecordChanged` with this binder's state directory and
    /// leaves each driver, the network state and the record as they were, so it restores or clears no
    /// record but the one its caller read. The owner lock's sweep of staging entries stands ahead of that
    /// read, even when a digest mismatch causes the release to return `RecordChanged`.
    pub(crate) fn release_digested(
        &self,
        others: &[PathBuf],
        expected: Option<&str>,
    ) -> (
        Result<(Released, String), BindError>,
        Vec<super::KeptStaging>,
    ) {
        self.release_naming(others, expected, None)
    }

    /// `release_found` returns `Ok(None)` when the read of the mappings record and `link_metadata` on
    /// `MAPPINGS_NAME` both return `NotFound` under the owner lock.
    pub fn release_found(
        &self,
        others: &[PathBuf],
    ) -> (Result<Option<Released>, BindError>, Vec<super::KeptStaging>) {
        if OwnerLock::vacant(&self.state_dir) {
            return (Ok(None), Vec::new());
        }
        let (ended, kept) = self.release_read(others, None, None);
        let found = ended.map(|found| found.ok().map(|(released, _)| released));
        (found, kept)
    }

    fn release_naming(
        &self,
        others: &[PathBuf],
        expected: Option<&str>,
        named: Option<Named<'_>>,
    ) -> (
        Result<(Released, String), BindError>,
        Vec<super::KeptStaging>,
    ) {
        let (ended, kept) = self.release_read(others, expected, named);
        let absent = |absent| BindError::Mappings(MappingsError::Io(absent));
        (ended.and_then(|found| found.map_err(absent)), kept)
    }

    /// Under the owner lock, the release compares `expected`, when supplied, with the SHA-256 digest of the record
    /// bytes it decoded. A mismatch returns `RecordChanged` before any driver write, network restore, or record
    /// unlink.
    fn release_read(
        &self,
        others: &[PathBuf],
        expected: Option<&str>,
        named: Option<Named<'_>>,
    ) -> (Result<ReleaseRead, BindError>, Vec<super::KeptStaging>) {
        match checkpoint::step("owner", "", || OwnerLock::acquire(&self.state_dir)) {
            Ok(mut lock) => {
                let kept = lock.take_kept();
                if let Err(marked) = self.unmarked(&lock) {
                    return (Err(marked), kept);
                }
                let read = checkpoint::step("readRecord", "", || self.own_record(&lock));
                let looked = || lock.directory().link_metadata(OsStr::new(MAPPINGS_NAME));
                let unrecorded = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
                let ended = match read {
                    Ok((mappings, digest)) => self
                        .released(others, expected, named, lock, mappings, digest)
                        .map(Ok),
                    Err(MappingsError::Io(absent))
                        if unrecorded(&absent) && looked().is_err_and(|look| unrecorded(&look)) =>
                    {
                        self.absent_synced(&lock).map(|()| Err(absent))
                    }
                    Err(error) => Err(BindError::Mappings(error)),
                };
                (ended, kept)
            }
            Err(error) => (Err(BindError::Lock(error)), Vec::new()),
        }
    }

    /// When the record is absent, a successful directory sync makes any earlier unlink in that directory
    /// durable. `absent_synced` then drops the device locks this thread kept for the directory.
    ///
    /// # Errors
    ///
    /// If the directory open or sync fails, `absent_synced` returns `Mappings(Io(..))` with kind `Other` and the
    /// underlying error text. The thread retains the locks.
    fn absent_synced(&self, lock: &OwnerLock) -> Result<(), BindError> {
        Mappings::sync_in(lock.directory()).map_err(|error| {
            let text = format!("the record is absent and its directory's sync failed: {error}");
            BindError::Mappings(MappingsError::Io(io::Error::other(text)))
        })?;
        UNSYNCED.with_borrow_mut(|kept| kept.retain(|(state_dir, _)| state_dir != &self.state_dir));
        Ok(())
    }

    fn released(
        &self,
        others: &[PathBuf],
        expected: Option<&str>,
        named: Option<Named<'_>>,
        lock: OwnerLock,
        mappings: Mappings,
        record_sha256: String,
    ) -> Result<(Released, String), BindError> {
        if expected.is_some_and(|expected| expected != record_sha256) {
            return Err(BindError::RecordChanged {
                state_dir: self.state_dir.clone(),
            });
        }
        let (instance, boot) = self.host.shown_instance_and_boot().ok_or(BindError::Host)?;
        let earlier = match mappings.check_current(&instance, &boot) {
            Ok(()) => false,
            Err(MappingsError::Boot) => true,
            Err(error) => return Err(BindError::Mappings(error)),
        };
        if earlier && !(formed_boot_id(&mappings.boot) && formed_boot_id(&boot)) {
            return Err(BindError::EarlierBoot(EarlierBoot::BootId));
        }
        let detached = matches!(named, Some(Named::Volume(_, true)));
        let identified = matches!(named, Some(Named::Record(_)));
        if let Some(Named::Volume(volume, _)) = named {
            let given = volume_id_of(volume);
            let recorded = mappings.nvme.as_ref().map(|n| &n.volume);
            if given.is_none() || given.as_ref() != recorded {
                return Err(BindError::OtherVolume {
                    expected: given.unwrap_or_else(|| volume.to_owned()),
                    recorded: recorded.cloned(),
                });
            }
        }
        if !earlier {
            self.host
                .check_wc_running(&mappings.wc)
                .map_err(BindError::Wc)?;
        }
        // Release requires a host identity row matching both the recorded
        // controller kind and PCI ID pair.
        let rows = self.host.identity_rows();
        let controller = (mappings.nvme.as_ref())
            .filter(|n| (rows.iter()).any(|row| row.kind == n.kind && row.identity.pci == n.pci))
            .map(|n| n.pci);
        let nvme = (mappings.nvme.iter()).map(|n| {
            let ids = controller.as_slice();
            (&n.bdf, &n.original_driver, KERNEL_DRIVER, ids)
        });
        let eni = (mappings.eni.iter()).map(|e| {
            let (bdf, original) = (&e.eni.bdf, &e.original_driver);
            (bdf, original, ENA_DRIVER, &ENA_PCI[..])
        });
        let devices: Vec<Recorded<'_>> = nvme.chain(eni).collect();
        let original = |&(_, recorded, kernel, _): &Recorded<'_>| recorded == kernel;
        if !earlier && !devices.iter().all(original) {
            return Err(BindError::Mappings(MappingsError::Format(
                "original_driver",
            )));
        }
        if let Some(Named::Record(identity)) = named {
            let recorded = RecordIdentity::of(&mappings);
            if recorded != *identity {
                return Err(BindError::OtherIdentity {
                    expected: Box::new(identity.clone()),
                    recorded: Box::new(recorded),
                });
            }
        }
        let marks = mappings.marks;
        let mut left = Vec::new();
        for &(bdf, _, _, ids) in devices.iter().filter(|_| !earlier) {
            let eni = !mappings.nvme.as_ref().is_some_and(|n| &n.bdf == bdf);
            let recorded = match eni {
                true => marks.eni,
                false => marks.nvme,
            };
            if recorded.is_none() || ids.is_empty() {
                continue;
            }
            let (function, shown) = self.shown(bdf);
            let taken = function.is_some() && shown.is_some() && shown != recorded;
            if taken || (function.is_none() && self.host.function_left(bdf)) {
                let bdf = bdf.clone();
                left.push(Left { bdf, eni, taken });
            }
        }
        let stands = |bdf: &str| !left.iter().any(|left| left.bdf == bdf);
        let bdfs = devices.iter().map(|(bdf, ..)| bdf.as_str());
        let bdfs: Vec<&str> = bdfs.filter(|bdf| stands(bdf)).collect();
        let locks = bdfs
            .iter()
            .map(|bdf| checkpoint::step("deviceLock", bdf, || self.lock_device(bdf)))
            .collect::<Result<Vec<_>, _>>()?;
        let on = |bdf: &str, driver: &str| self.host.driver(bdf).as_deref() == Some(driver);
        let moved = |bdf: &str| {
            on(bdf, VFIO) || self.host.driver_override(bdf).flatten().as_deref() == Some(VFIO)
        };
        let carried = |n: &NvmeBinding| {
            let found = self.carrier(n).and_then(Result::ok);
            found.is_some_and(|found| found.bdf == n.bdf && found.serial == n.serial)
        };
        let (on, moved, carried) = (&on, &moved, &carried);
        let nvme_held = (mappings.nvme.as_ref()).map(|n| {
            move || earlier || detached || marks.nvme.is_some() || moved(&n.bdf) || carried(n)
        });
        let eni_held = (mappings.eni.as_ref()).map(|e| {
            let bdf = &e.eni.bdf;
            move || earlier || marks.eni.is_some() || moved(bdf) || on(bdf, ENA_DRIVER)
        });
        let nvme = (mappings.nvme.iter().zip(&nvme_held)).map(|(n, held)| Consulted {
            bdf: &n.bdf,
            name: &n.serial,
            held,
        });
        let eni = (mappings.eni.iter().zip(&eni_held)).map(|(e, held)| Consulted {
            bdf: &e.eni.bdf,
            name: &e.eni.id,
            held,
        });
        let consulted = nvme.chain(eni).filter(|device| stands(device.bdf));
        let consulted: Vec<Consulted<'_>> = consulted.collect();
        let caller = match earlier {
            true => Consult::Clear,
            false => Consult::Release,
        };
        checkpoint::step("releaseConsult", "", || {
            self.check_unrecorded(&lock, &consulted, others, caller)
        })?;
        let released = match earlier {
            true => {
                self.check_clear(&devices, mappings.nvme.as_ref().filter(|_| detached))?;
                let boot = mappings.boot.clone();
                Released::Cleared { boot }
            }
            false => match self.restore_checked(&mappings, &devices, detached, identified, left)? {
                left if left.is_empty() => Released::Restored,
                left => Released::Skipped { left },
            },
        };
        // The record goes before the device locks, so a bind that takes a
        // released device's lock finds no stale record of it.
        let (directory, record) = (lock.directory(), OsStr::new(MAPPINGS_NAME));
        let discarded = checkpoint::step("unlink", "", || Mappings::discard_in(directory, record))
            .map_err(|error| BindError::Step {
                step: "mappings",
                error: Some(error),
                state: self.state(mappings.first_bdf()),
            });
        // If removal and the record's metadata lookup both fail, the thread retains the device locks because an
        // unlink may still await a directory sync.
        if discarded.is_err() && directory.link_metadata(record).is_err() {
            UNSYNCED.with_borrow_mut(|kept| kept.push((self.state_dir.clone(), locks)));
        }
        discarded.map(|()| (released, record_sha256))
    }

    /// The caller must hold each recorded device's lock throughout
    /// `check_clear`.
    fn check_clear(
        &self,
        devices: &[Recorded<'_>],
        detached: Option<&NvmeBinding>,
    ) -> Result<(), BindError> {
        for &(bdf, recorded, kernel, ids) in devices {
            let (pci, driver) = (self.host.pci_id(bdf), self.host.driver_link(bdf));
            let admitted = pci.is_some_and(|id| ids.contains(&id));
            let bound = matches!(&driver, Some(Some(driver)) if driver == kernel);
            if admitted && bound && recorded == kernel {
                continue;
            }
            let left = detached.filter(|nvme| {
                &nvme.bdf == bdf && recorded == kernel && self.host.function_left(bdf)
            });
            let unmet = match left.and_then(|nvme| self.carrier(nvme)) {
                Some(Err(IdentityError::NotFound)) => continue,
                Some(found) => EarlierBoot::Serial {
                    bdf: bdf.clone(),
                    found: found.map(|controller| controller.bdf),
                },
                None => EarlierBoot::Device {
                    bdf: bdf.clone(),
                    kernel,
                    recorded: recorded.clone(),
                    pci,
                    driver,
                },
            };
            return Err(BindError::EarlierBoot(unmet));
        }
        Ok(())
    }

    /// `serial_rule` returns where the serial of the recorded kind comes from. It returns `None` when the host's
    /// identity rows lack the recorded kind and PCI pair.
    fn serial_rule(&self, nvme: &NvmeBinding) -> Option<SerialRule> {
        let rows = self.host.identity_rows();
        let mut rows = rows.iter();
        let row = rows.find(|row| row.kind == nvme.kind && row.identity.pci == nvme.pci)?;
        Some(row.serial)
    }

    /// `carrier` requests the recorded kind and volume from
    /// [`Host::resolve`] and supplies the recorded serial for
    /// `SerialRule::Stated`. It returns `None` where [`Self::serial_rule`] does.
    fn carrier(&self, nvme: &NvmeBinding) -> Option<Result<Controller, IdentityError>> {
        let serial = match self.serial_rule(nvme)? {
            SerialRule::Stated => Some(nvme.serial.as_str()),
            SerialRule::VolumeId => None,
        };
        let device = DeviceRequest {
            kind: nvme.kind,
            volume: &nvme.volume,
            serial,
        };
        Some(self.host.resolve(&device))
    }

    /// `shows_serial` holds the recorded controller, on `nvme`, to its recorded serial. [`Self::carrier`]'s
    /// look over every controller shows that one of them alone answers for the volume, and where. The serial
    /// is then read once more on `function`, the PCI function that the release holds open, since a controller
    /// can leave and another take its class name between two reads by name.
    fn shows_serial(&self, nvme: &NvmeBinding, function: &HeldDirectory) -> Result<(), Unshown> {
        let look = self.carrier(nvme).unwrap_or(Err(IdentityError::NotFound));
        let found = look.map_err(Unshown::Look)?;
        if found.bdf != nvme.bdf {
            return Err(Unshown::At(found.bdf));
        }
        #[cfg(test)]
        super::replay_control::act_ahead_of("serialRead");
        let serial = self.host.serial_on(&found.namespace, function);
        match serial.as_ref() == Some(&nvme.serial) {
            true => Ok(()),
            false => Err(Unshown::Serial(serial)),
        }
    }

    /// `shows_identity` holds the recorded device at `bdf`, on `driver`, to THE LIVE IDENTITY of
    /// [`Self::release_identified`]. On every driver a controller whose serial follows from its volume has to
    /// have that serial in its record. An ENI on `ena` passes here, since [`Self::restore_checked`] held its MAC
    /// to the record's already.
    fn shows_identity(
        &self,
        mappings: &Mappings,
        (bdf, function): &(&String, HeldDirectory),
        driver: Option<&str>,
    ) -> Result<(), BindError> {
        let nvme = mappings.nvme.as_ref().filter(|nvme| &nvme.bdf == *bdf);
        let (kernel, mark) = match nvme {
            Some(_) => (KERNEL_DRIVER, mappings.marks.nvme),
            None => (ENA_DRIVER, mappings.marks.eni),
        };
        let of_its_volume = |nvme: &NvmeBinding| {
            self.serial_rule(nvme) == Some(SerialRule::Stated)
                || serial_of(&nvme.volume).as_ref() == Some(&nvme.serial)
        };
        match (nvme, driver == Some(kernel)) {
            (Some(nvme), _) if !of_its_volume(nvme) => Err(Unshown::Recorded(nvme.serial.clone())),
            (Some(nvme), true) => self.shows_serial(nvme, function),
            (None, true) => Ok(()),
            (_, false) if mark.is_some() => Ok(()),
            (_, false) => Err(Unshown::Nothing(driver.map(str::to_owned))),
        }
        .map_err(|shown| BindError::Unidentified {
            state: self.state(bdf),
            shown,
        })
    }

    /// `restore_checked` guards the VFIO group of each recorded device on
    /// `vfio-pci` and restores every recorded device while the caller holds
    /// the device locks. For a recorded ENI that is still to be restored,
    /// one that `left` does not name as departed or replaced at the call,
    /// after verifying the network namespace, it judges the
    /// host's names files ([`names::check`]) and the spelling of each
    /// recorded route's word behind `tos` ([`respells_tos`]), ahead of the device
    /// checks, the guards and the first driver write: `Eni(Names)` and
    /// `Mappings(Format("eni.routes"))` restore nothing and keep the record.
    /// If the recorded controller fails the device check,
    /// its `ids` contain at least one PCI pair, and [`Host::function_left`]
    /// returns `true` for its address, the restore skips that address. The
    /// return value indicates whether the restore skipped an address. When
    /// `detached` is set and a PCI function occupies the recorded
    /// controller's address, the restore returns `NotRecorded` before it
    /// opens a guard or writes a driver file. A
    /// recorded ENI bound to its recorded driver must show a network device
    /// with the recorded MAC ([`Self::returned_netdev`]); otherwise the
    /// restore returns `Network` before it opens a guard or writes a driver
    /// file. For a recorded ENI that is still to be restored behind those
    /// device checks, which add a device they find departed or replaced to
    /// `left`, it reads
    /// the version of the host's `ip` ([`Self::admit_ip`]) behind its checks
    /// of the recorded devices and its guards and ahead of the first
    /// restore: a host below the closed form's floor fails the `network`
    /// step ahead of every driver write, with the record kept. Behind all of
    /// these a device of a release that named the record's identity has to
    /// show its own ([`Self::shows_identity`]).
    fn restore_checked(
        &self,
        mappings: &Mappings,
        devices: &[Recorded<'_>],
        detached: bool,
        identified: bool,
        mut left: Vec<Left>,
    ) -> Result<Vec<Left>, BindError> {
        let restored = |left: &[Left]| {
            let stands = |eni: &&EniBinding| !left.iter().any(|left| left.bdf == eni.eni.bdf);
            mappings.eni.as_ref().filter(stands)
        };
        if let Some(eni) = restored(&left) {
            (self.host.leader_network("network")).map_err(BindError::Eni)?;
            let named = names::check(&self.host)
                .map_err(|refusal| BindError::Eni(EniError::Names(refusal)))?;
            if (eni.net.routes.iter()).any(|route| respells_tos(route, &named)) {
                return Err(BindError::Mappings(MappingsError::Format("eni.routes")));
            }
        }
        let mut on_vfio = Vec::new();
        let mut pins = Vec::new();
        let mut drivers = Vec::new();
        for &(bdf, original, _, ids) in devices {
            if left.iter().any(|left| &left.bdf == bdf) {
                continue;
            }
            let (function, shown) = self.shown(bdf);
            let controller = mappings.nvme.as_ref().is_some_and(|n| &n.bdf == bdf);
            let recorded = match controller {
                true => mappings.marks.nvme,
                false => mappings.marks.eni,
            };
            let eni = !controller;
            let marked = recorded.is_some() && shown.is_some() && !ids.is_empty();
            if function.is_some() && marked && shown != recorded {
                let (bdf, taken) = (bdf.clone(), true);
                left.push(Left { bdf, eni, taken });
                continue;
            }
            // Reusing `link` keeps `driver_ok`, `on_vfio`, and the ENI MAC check consistent if the driver
            // changes during release.
            let link = self.host.driver_link(bdf);
            let driver_ok = link.as_ref().is_some_and(|driver| {
                matches!(driver.as_deref(), None | Some(VFIO)) || driver.as_ref() == Some(original)
            });
            let admitted = || self.host.pci_id(bdf).is_some_and(|id| ids.contains(&id));
            let unmarked = recorded.is_some() && shown != recorded;
            if (detached && controller)
                || unmarked
                || !admitted()
                || !driver_ok
                || function.is_none()
            {
                if !ids.is_empty() && self.host.function_left(bdf) {
                    let (bdf, taken) = (bdf.clone(), false);
                    left.push(Left { bdf, eni, taken });
                    continue;
                }
                return Err(BindError::NotRecorded(self.state(bdf)));
            }
            let driver = link.flatten();
            if driver.as_deref() == Some(VFIO) {
                on_vfio.push(bdf);
            }
            let eni = (mappings.eni.as_ref()).filter(|binding| &binding.eni.bdf == bdf);
            if let Some(binding) = eni
                && driver.as_ref() == Some(original)
            {
                self.returned_netdev(binding)?;
            }
            let function = function
                .filter(|function| self.names(bdf, function))
                .ok_or(BindError::Changed)?;
            pins.push((bdf, function));
            drivers.push(driver);
        }
        let guards = on_vfio
            .iter()
            .map(|bdf| checkpoint::guard(bdf, || self.host.guard_group(&self.kernel, bdf)))
            .collect::<Result<Vec<File>, _>>()?;
        if let Some(binding) = restored(&left) {
            self.admit_ip()
                .map_err(|error| self.network_failed(binding, error))?;
        }
        if identified {
            for (pin, driver) in pins.iter().zip(&drivers) {
                self.shows_identity(mappings, pin, driver.as_deref())?;
            }
        }
        self.restore_recorded(mappings, &on_vfio, &left, &pins)?;
        drop(guards);
        Ok(left)
    }
}

/// Checks that `bdf` sits alone in the IOMMU group whose members `listing`
/// yields. A listing whose open fails with `NotFound` names an absent group,
/// which only a host without a guest IOMMU accepts; every other open or
/// iteration error refuses with `Group`.
pub(super) fn sole_member(
    listing: io::Result<impl Iterator<Item = io::Result<OsString>>>,
    bdf: &str,
    guest_iommu: bool,
) -> Result<(), BindError> {
    match listing {
        Ok(members) => match members.collect::<io::Result<Vec<_>>>() {
            Ok(members) if members.len() == 1 && members[0] == *bdf => Ok(()),
            _ => Err(BindError::Group),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound && !guest_iommu => Ok(()),
        Err(_) => Err(BindError::Group),
    }
}

/// The `ip -batch` inputs that run `commands` in order: one input for all of
/// them, or more, a new `ip` process starting at each command whose words
/// the process before it would misread as [`rereads_name_after_number`]
/// tells, and none for no command. `None` for a word [`batch`] cannot pass.
fn inputs<'w>(commands: impl IntoIterator<Item = Vec<&'w str>>) -> Option<Vec<String>> {
    let mut processes: Vec<Vec<Vec<&str>>> = Vec::new();
    let mut current: Vec<Vec<&str>> = Vec::new();
    for command in commands {
        if !current.is_empty() && rereads_name_after_number(&current, &command) {
            processes.push(std::mem::take(&mut current));
        }
        current.push(command);
    }
    if !current.is_empty() {
        processes.push(current);
    }
    processes.into_iter().map(batch).collect()
}

fn names(record: &Mappings, request: &BindRequest<'_>, rows: &[IdentityRow]) -> bool {
    let volume = match (&record.nvme, request.device) {
        (None, None) => true,
        (Some(nvme), Some(device)) => {
            let looked_up = (device.serial.map(str::to_owned)).or_else(|| serial_of(device.volume));
            let source = match device.serial {
                Some(_) => SerialRule::Stated,
                None => SerialRule::VolumeId,
            };
            let recorded = (rows.iter())
                .find(|row| row.kind == nvme.kind && row.identity.pci == nvme.pci)
                .map(|row| row.serial);
            volume_id_of(device.volume).as_deref() == Some(nvme.volume.as_str())
                && device.kind == nvme.kind
                && looked_up.as_deref() == Some(nvme.serial.as_str())
                && recorded == Some(source)
        }
        _ => false,
    };
    let eni = match (&record.eni, request.eni) {
        (None, None) => true,
        (Some(bound), Some(eni)) => bound.eni.id == eni.id,
        _ => false,
    };
    volume && eni
}
