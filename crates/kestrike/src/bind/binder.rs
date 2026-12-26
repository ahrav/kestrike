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
//! THE JUDGED PARENTS: the state-directory rule is one walk from `/` down
//! (`Trusted::walk`) that opens each entry on the way to a state directory
//! as one name in the directory it stands in, judges the entry on that
//! descriptor before it steps through it, and ends at a directory it
//! holds. `walked_state_dir` and `walked_state_dir_outside_proc` hand that
//! directory to their caller: the object the caller opens in it is one
//! whose parents the rule judged, whatever the path names by then.
//! [`private_state_dir`] and [`prepare_state_dir`] hand out no descriptor,
//! and a caller that opens the path by name behind them relies on the
//! rule's outcome instead: only root and the expected owner can change a
//! name on the way. A caller's read of its user as the owner of
//! `/proc/thread-self`, and the walk's making of a level through
//! `/proc/thread-self/fd`, hold where `/proc` is the kernel's process file
//! system.
//!
//! THE RELEASE'S RECORD: a successful release reports, to its caller inside
//! the crate (`Binder::release_digested`), the SHA-256 of exactly the bytes
//! it decoded under the owner lock, taken in the call that decoded them, and
//! of no earlier and no later read of the record. `release`, `release_kept`
//! and `kestrike-bind` report no digest.

use std::cell::{Cell, RefCell};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File};
use std::io;
use std::net::Ipv4Addr;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::thread;
use std::time::Duration;

use super::checkpoint;
use super::count::recount;
use super::eni::{
    ENA_DRIVER, ENA_PCI, Eni, EniClasses, EniError, HostRoutes, IP_SHOW, IpShows, Listings,
    NetState, Sighting, held_as, link_index, parse_mac, replay_order,
};
use super::group::GroupError;
use super::held_directory::{HeldDirectory, link_text, opened_path};
use super::host::{Host, Kernel, batch, rereads_name_after_number, volume_id_of};
use super::identity::{Controller, IdentityError, LINKS_FOLLOWED, Mounts};
use super::kind::DeviceRequest;
use super::local_fs;
use super::lock::{DEVICE_LOCKS, DeviceLock, OwnerLock, RouteStepLock, RouteStepRefusal};
use super::mappings::{EniBinding, MAPPINGS_NAME, Mappings, MappingsError, NvmeBinding};
use super::metadata::Metadata;
use super::wc::{WcError, WcManifest};
use crate::net::MAX_PEERS;

pub(crate) const VFIO: &str = "vfio-pci";
const KERNEL_DRIVER: &str = "nvme";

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
/// Lookups release makes, `NETDEV_INTERVAL` apart, for the ENI's network
/// device to return under its MAC, and the reruns of its network replay
/// after the device's name changes. One replay is the link listing, the
/// batch of the MTU, the link state and the addresses, the route read and
/// the batch of the routes.
const NETDEV_RETURN: u32 = 50;
const NETDEV_INTERVAL: Duration = Duration::from_millis(100);

/// The dataplane ENI a bind moves, the peers whose next hops it records,
/// and the metadata service that resolves it.
#[derive(Clone, Copy)]
pub struct EniRequest<'r> {
    pub id: &'r str,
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

/// The ENI's first check hands its second the record the bind writes and
/// what the resolution saw.
struct EniChecked {
    binding: EniBinding,
    seen: Sighting,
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
/// them, and of no earlier and no later read of the record. `release_kept`
/// returns the outcome without the digest, and `release` returns neither.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Released {
    /// Every recorded device is bound to its recorded driver with its
    /// recorded override, and the ENI holds its recorded network state.
    Restored,
    Cleared {
        /// The boot ID the record held.
        boot: String,
    },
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
}

/// Why a bind or release refused or failed.
#[derive(Debug)]
pub enum BindError {
    /// An [`OwnerLock::acquire`] error, which is `WouldBlock` while a bind, release, or state-directory owner holds the owner lock, and carries [`LockOwnerRefusal`](super::LockOwnerRefusal) where the owner lock's file has another owner than the state directory; another bind, release, or driver holds a requested device's lock; or the device lock directory is a link, grants group or other users access, or has an owner other than the caller's effective user, read as the owner of `/proc/thread-self`; or another [`DeviceLock::acquire`] error, such as a failed read of `/proc/thread-self` or `AlreadyExists` for an existing non-directory entry at the lock directory path.
    /// The host's route-step lock (`RouteStepLock` in `lock.rs`) never answers as `Lock`: it waits for its holder,
    /// and an acquisition of it that fails is a [`Step`](Self::Step) of `network`.
    Lock(io::Error),
    /// Another owner's state directory records the device at this address.
    OtherOwner {
        bdf: String,
        state_dir: PathBuf,
    },
    /// The first or the confirming lookup of another owner's mappings record
    /// finds an entry, and the read returns `NotFound`. `state_dir` is the
    /// path supplied in `others`.
    RecordChanged {
        state_dir: PathBuf,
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
    /// The request names no device, or an ENI with no peers or more than [`MAX_PEERS`].
    Request,
    /// The write-combining kernel or modules failed their check; nothing moved after it.
    Wc(WcError),
    Identity(IdentityError),
    Eni(EniError),
    /// A bind returns `Changed` when the request resolves to another
    /// controller after either in-use check grants its claim; when the
    /// device is off its kernel driver; when the controller, its driver or
    /// its override differs between the two checks; or when the ENI, its
    /// driver state or its network configuration differs from its first
    /// check. A release's restore returns `Changed` when the device sits
    /// on a driver outside the set that release may unbind, or when the
    /// driver read fails.
    Changed,
    /// `vfio-pci` is not loaded, or the VFIO mode contradicts the guest IOMMU or the allowlist.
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
    /// yields `NotRecorded`.
    NotRecorded(DeviceState),
    EarlierBoot(EarlierBoot),
    /// The ENI's device did not return under its MAC after release, so its network state was not restored.
    Network(DeviceState),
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
    /// its error names the lock and its directory.
    Step {
        step: &'static str,
        error: Option<io::Error>,
        state: DeviceState,
    },
}

impl fmt::Display for BindError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Step {
                step,
                error: Some(error),
                state,
            } => write!(f, "{step} failed: {error}; device now {state:?}"),
            Self::Step {
                step,
                error: None,
                state,
            } => write!(f, "{step} did not take effect; device now {state:?}"),
            Self::Identity(IdentityError::OpenFile(namespace)) => write!(
                f,
                "{self:?}: the kernel counts an open file of {namespace} or of one of its \
                 partitions that the check's readings did not show"
            ),
            Self::Identity(error) => write!(f, "identity: {error}"),
            Self::Lock(error) => write!(f, "Lock({error:?})"),
            Self::OtherOwner { bdf, state_dir } => {
                write!(f, "OtherOwner {{ bdf: {bdf:?}, state_dir: {state_dir:?} }}")
            }
            Self::RecordChanged { state_dir } => {
                write!(f, "RecordChanged {{ state_dir: {state_dir:?} }}")
            }
            Self::AlreadyBound {
                state_dir,
                requested_volume,
            } => {
                write!(
                    f,
                    "AlreadyBound: a mappings record exists in {state_dir:?}; the requested bind"
                )?;
                if let Some(volume) = requested_volume {
                    write!(f, " of volume {volume:?}")?;
                }
                f.write_str(" was not performed")
            }
            Self::Request => f.write_str("Request"),
            Self::Wc(error) => write!(f, "Wc({error})"),
            Self::Eni(error) => write!(f, "Eni({error:?})"),
            Self::Changed => f.write_str("Changed"),
            Self::Posture => f.write_str("Posture"),
            Self::Group => f.write_str("Group"),
            Self::Host => f.write_str("Host"),
            Self::Mappings(error) => write!(f, "Mappings({error:?})"),
            Self::NotRecorded(state) => write!(f, "NotRecorded({state:?})"),
            Self::EarlierBoot(_) => f.write_str("Mappings(Boot)"),
            Self::Network(state) => write!(f, "Network({state:?})"),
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
    /// device locks it still holds.
    Moved,
    /// The devices whose VFIO group guard release holds.
    Guarded(&'g [&'g String]),
}

impl VfioUnbind<'_> {
    fn allows(self, bdf: &str, driver: &str) -> bool {
        driver == VFIO
            && match self {
                Self::Moved => true,
                Self::Guarded(guarded) => guarded.iter().any(|held| *held == bdf),
            }
    }
}

/// The validation [`Binder::release`] applies before it restores a device;
/// `kestrike-inspect` prints it with every report.
pub const RELEASE_SCOPE: &str = "kestrike-bind release revalidates the recorded BDF, the host's \
instance and boot identity, the module manifest, the controller's PCI vendor and device ID against the \
record and the identity table of the recorded kind, the ENI's PCI vendor and device ID against the \
supported ENA IDs, the driver state and the guards, and refuses a device another given owner's state directory records; a controller on \
vfio-pci reports no NVMe serial, so release identifies the volume by those facts alone";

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

pub fn shell_word(path: &Path) -> Option<String> {
    let plain = |text: &str| {
        !text.is_empty()
            && (text.bytes())
                .all(|byte| byte.is_ascii_alphanumeric() || b"/._-+:@%=,".contains(&byte))
    };
    let text = path.to_str()?;
    if text.chars().any(char::is_control) {
        return None;
    }
    Some(match plain(text) {
        true => text.to_owned(),
        false => format!("'{}'", text.replace('\'', r"'\''")),
    })
}

/// Checks that only root or `owner` can write `state_dir` or any directory
/// on the way to it, or retarget a link on that way, so no other user can
/// swap in a planted lock or mappings file between this check and the opens
/// beneath the directory. The check is one walk (`Trusted::walk`): it
/// judges every entry the resolution of `state_dir` passes through, a link
/// inside another link's text and the directories above it included, on a
/// descriptor it holds, and judges none by its name. Each entry must stand
/// on a file system type `local_fs::local` accepts and belong to root or
/// `owner`, and each directory among them must be writable by neither group
/// nor others. The kernel reports every owner that the caller's user
/// namespace leaves unmapped as the overflow user ID of
/// `/proc/sys/kernel/overflowuid`, so the check rejects an owner that
/// reads as that ID even when the ID equals root or `owner`, and rejects
/// every path for an `owner` that is that ID.
///
/// The check returns no descriptor. A caller that opens `state_dir` by name
/// behind it resolves the path a second time and relies on the rule's
/// outcome: only root and `owner` can change what the name leads to.
///
/// # Errors
///
/// The path of the first entry the walk refuses, from `/` down, spelled
/// without the links the walk followed to it; and `state_dir` itself where
/// `owner` is the overflow user ID or that ID cannot be read.
pub fn private_state_dir(state_dir: &Path, owner: u32) -> Result<(), PathBuf> {
    walked_state_dir(state_dir, owner).map(drop)
}

/// The rule's walk of `state_dir` for `owner`, [`Trusted::walk`]: the directory the walk ends at, held,
/// with its link-free path, and for a refusal the path [`private_state_dir`] returns.
pub(crate) fn walked_state_dir(state_dir: &Path, owner: u32) -> Result<Walked, PathBuf> {
    let trusted = Trusted::read(owner).map_err(|_| state_dir.to_owned())?;
    let walked = trusted.walk(state_dir);
    walked.map_err(|refused| refused.path)
}

/// [`walked_state_dir`] through [`Trusted::walk_outside_proc`], which also refuses, by its path, the path
/// as given and each entry the walk reads at or below `/proc` or a mount point in `proc_mounts`.
pub(crate) fn walked_state_dir_outside_proc(
    state_dir: &Path,
    owner: u32,
    proc_mounts: &[PathBuf],
) -> Result<Walked, PathBuf> {
    let trusted = Trusted::read(owner).map_err(|_| state_dir.to_owned())?;
    let walked = trusted.walk_outside_proc(state_dir, proc_mounts);
    walked.map_err(|refused| refused.path)
}

/// The owners the state-directory rule trusts: root and `owner`, each only
/// where it differs from the kernel's overflow user ID.
#[derive(Clone, Copy)]
pub(crate) struct Trusted {
    owner: u32,
    overflow: u32,
}

/// The directory a walk ends at: held, with the path the walk took to it
/// from `/`, which names no link.
#[derive(Debug)]
pub(crate) struct Walked {
    pub(crate) directory: HeldDirectory,
    pub(crate) path: PathBuf,
}

impl Trusted {
    pub(crate) fn read(owner: u32) -> io::Result<Self> {
        let overflow = super::lock::overflow_uid()?;
        Ok(Self { owner, overflow })
    }

    /// Walks `path` to the directory it leads to and returns that directory
    /// held. The walk starts at `/`, which it opens and judges, and takes a
    /// relative path from the working directory, whose own path it walks
    /// from `/` first and holds to the working directory by device and
    /// inode. It opens each component as one name in the directory it
    /// stands in, with no link followed, and judges the entry on that
    /// descriptor ([`judged`](Self::judged)) before it takes a step through
    /// it. It reads an admitted link's text through the descriptor that
    /// holds the link and walks that text itself, steps at `..` to the
    /// parent of the directory it stands in, which it opens there and
    /// judges again, and follows at most as many links as the kernel does.
    /// Each walk reuses the overflow user ID that [`read`](Self::read)
    /// captured.
    ///
    /// The walk judges what its descriptors hold when it reads them. A
    /// mount made over a judged directory afterwards, and a change of an
    /// entry's owner or mode behind its judgment, are outside it.
    ///
    /// # Errors
    ///
    /// `Overflow` naming `path` for an expected owner that is the overflow
    /// user ID, with no entry read. Otherwise the first entry the walk
    /// refuses, by its path from `/` without the links followed to it, with
    /// the check it failed: `Unread` for an entry that cannot be opened or
    /// read, an absent one among them, and for one that is neither a
    /// directory nor a link; `FileSystem`, a `proc` file system among its
    /// types, ahead of the entry's owner; `Overflow`, `Owner` and
    /// `Writable`; and `Unresolved` for an empty path, a link whose text
    /// cannot be read, a link past the kernel's count, and a working
    /// directory whose path cannot be read or leads to another directory.
    pub(crate) fn walk(self, path: &Path) -> Result<Walked, Untrusted> {
        let walked = self.walked(path, None, false);
        walked.map_err(Untrusted::without_making)
    }

    /// [`walk`](Self::walk), refusing as `Proc` the path as given, and each
    /// entry the walk reads by its path from `/`, at or below `/proc` or a
    /// mount point in `proc_mounts`, ahead of the entry's own judgment. An
    /// entry of a `proc` file system, as `/proc/self/cwd`, names another
    /// directory to each process that reads it.
    pub(crate) fn walk_outside_proc(
        self,
        path: &Path,
        proc_mounts: &[PathBuf],
    ) -> Result<Walked, Untrusted> {
        let walked = self.walked(path, Some(proc_mounts), false);
        walked.map_err(Untrusted::without_making)
    }

    /// The walk of `path` that [`walk`](Self::walk), [`walk_outside_proc`](Self::walk_outside_proc) and
    /// [`prepare_state_dir`] take: with `proc_mounts`, it refuses the `proc` file systems by path, and
    /// under `makes` it makes each level of `path` it finds absent.
    fn walked(
        self,
        path: &Path,
        proc_mounts: Option<&[PathBuf]>,
        makes: bool,
    ) -> Result<Walked, StateDirRefusal> {
        let refused = |fault| StateDirRefusal::from(Untrusted::at(path, fault));
        // Every user the caller's user namespace leaves unmapped reads as the overflow ID, so an expected
        // owner of that ID cannot be told from any of them.
        if self.owner == self.overflow {
            return Err(refused(PathFault::Overflow(self.owner)));
        }
        if in_proc(proc_mounts, path) {
            return Err(refused(PathFault::Proc));
        }
        if path.as_os_str().is_empty() {
            return Err(refused(PathFault::Unresolved));
        }
        Walk::from_root(self, proc_mounts)?.ended(path, makes)
    }

    /// Judges an entry a walk reached at `level` by `kind` and `meta`, the readings of one descriptor that
    /// holds it, in this order: the type of the file system it stands on, which must be one
    /// `local_fs::local` accepts; its owner, which must be root or the expected owner and differ from the
    /// overflow user ID; and, for an entry that is no link, its group and other write bits, which must be
    /// clear. The descriptor pins the entry, a link included, so both readings are of one object whatever
    /// its name leads to by then. `fstatfs` on a link's `O_PATH` descriptor reports the file system of the
    /// directory that holds the link.
    fn judged(
        self,
        kind: io::Result<local_fs::Magic>,
        meta: io::Result<fs::Metadata>,
        level: &Path,
    ) -> Result<fs::Metadata, Untrusted> {
        let refused = |fault| Untrusted::at(level, fault);
        match kind {
            Ok(kind) if local_fs::local(kind) => {}
            Ok(kind) => return Err(refused(PathFault::FileSystem(kind))),
            Err(_) => return Err(refused(PathFault::Unread)),
        }
        let meta = meta.map_err(|_| refused(PathFault::Unread))?;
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
        Ok(meta)
    }

    pub(crate) fn admits(self, uid: u32) -> bool {
        uid != self.overflow && (uid == 0 || uid == self.owner)
    }
}

/// `PathFault` names the check an entry on the way to a state directory
/// failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathFault {
    /// The walk failed to open the entry, determine its file system type, or
    /// read its metadata, or the entry is neither a directory nor a link, so
    /// the walk opens no directory at it.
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
    /// and for an owner whose mapped UID equals the overflow UID. A walk for
    /// an expected owner that is the overflow UID refuses its path with that
    /// owner's UID and reads no entry.
    Overflow(u32),
    /// The permission bits of an entry that grants its group or others write
    /// permission.
    Writable(u32),
    /// The walk had no directory to go on from: the path is empty, a link's
    /// text cannot be read, the path passes more links than the kernel
    /// follows, or the working directory's path cannot be read or leads to
    /// another directory.
    Unresolved,
    /// `Proc` names the path, or an entry on the way, at or below `/proc` or
    /// a `proc` mount, which `Trusted::walk_outside_proc` refuses by its
    /// path. `Trusted::walk` and [`prepare_state_dir`] refuse an entry that
    /// stands on a `proc` file system by its type, as `FileSystem`.
    Proc,
}

/// The entry a state-directory walk refused, with the check it failed.
pub(crate) struct Untrusted {
    pub(crate) path: PathBuf,
    pub(crate) fault: PathFault,
}

impl Untrusted {
    fn at(path: &Path, fault: PathFault) -> Self {
        Self {
            path: path.to_owned(),
            fault,
        }
    }

    /// The refusal of a walk that makes no level. Such a walk stops at an entry it refuses alone, and none
    /// of its stops is a level it could not make; that one reads here as an entry it could not open.
    fn without_making(refusal: StateDirRefusal) -> Self {
        let fault = match refusal.fault {
            StateDirFault::Untrusted(fault) => fault,
            StateDirFault::Create(_) => PathFault::Unread,
        };
        Self {
            path: refusal.path,
            fault,
        }
    }
}

impl From<Untrusted> for StateDirRefusal {
    fn from(refused: Untrusted) -> Self {
        Self::new(refused.path, StateDirFault::Untrusted(refused.fault))
    }
}

/// `StateDirFault` says why [`prepare_state_dir`] refused a path.
#[derive(Debug)]
pub enum StateDirFault {
    Untrusted(PathFault),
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
}

impl StateDirRefusal {
    pub fn new(path: PathBuf, fault: StateDirFault) -> Self {
        Self { path, fault }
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
                self.path.display()
            ),
            StateDirFault::Create(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for StateDirRefusal {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.fault {
            StateDirFault::Untrusted(_) => None,
            StateDirFault::Create(error) => Some(error),
        }
    }
}

impl From<StateDirRefusal> for io::Error {
    fn from(refusal: StateDirRefusal) -> Self {
        let kind = match &refusal.fault {
            StateDirFault::Untrusted(_) => io::ErrorKind::PermissionDenied,
            StateDirFault::Create(error) => error.kind(),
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

/// `file_system_type` reads the type of the file system that holds `held`'s object with `fstatfs`; on a test
/// thread with [`STAND_IN_TYPE`] set, the stand-in answers in its place.
pub(super) fn file_system_type(held: BorrowedFd<'_>) -> io::Result<local_fs::Magic> {
    #[cfg(test)]
    if let Some(stand_in) = STAND_IN_TYPE.get() {
        return stand_in(held);
    }
    local_fs::type_of(held)
}

/// One step a walk has still to take.
enum Step {
    Root,
    Up,
    /// One name. `makes` where the walk makes the level it finds absent there: a level of the path
    /// [`prepare_state_dir`] was given, and no level that a link's text or the working directory's path
    /// names.
    Name {
        name: OsString,
        makes: bool,
    },
}

/// Pushes the steps of `path` onto `pending`, its first step last, each name with `makes`.
fn push_steps(pending: &mut Vec<Step>, path: &Path, makes: bool) {
    let steps = path.components().rev().filter_map(|part| match part {
        Component::RootDir => Some(Step::Root),
        Component::ParentDir => Some(Step::Up),
        Component::Normal(name) => Some(Step::Name {
            name: name.to_owned(),
            makes,
        }),
        Component::CurDir | Component::Prefix(_) => None,
    });
    pending.extend(steps);
}

/// The flags of a walk's open of one entry: the descriptor holds the entry
/// itself, a link included, and opens nothing of it.
const PIN: libc::c_int = libc::O_PATH | libc::O_NOFOLLOW;

/// Whether a walk that refuses the `proc` file systems by path refuses `path`: one at or below `/proc` or
/// a mount point of `proc_mounts`. A walk with no such list refuses none by its path.
fn in_proc(proc_mounts: Option<&[PathBuf]>, path: &Path) -> bool {
    proc_mounts.is_some_and(|mounts| {
        path.starts_with("/proc") || mounts.iter().any(|mount| path.starts_with(mount))
    })
}

/// One walk of the state-directory rule: the judged directory it stands in and the steps it has still to
/// take. The walk holds one directory at a time, beside the entry it is judging, so its descriptors do not
/// grow with the path's depth.
struct Walk<'a> {
    trusted: Trusted,
    /// The mount points of the `proc` file systems a walk of
    /// [`Trusted::walk_outside_proc`] refuses by path.
    proc_mounts: Option<&'a [PathBuf]>,
    /// The judged directory the walk stands in.
    standing: HeldDirectory,
    /// The path the walk took from `/` to `standing`, which names no link.
    place: PathBuf,
    pending: Vec<Step>,
    links: u32,
}

impl<'a> Walk<'a> {
    /// A walk that stands in `/`, which it opens and judges.
    fn from_root(
        trusted: Trusted,
        proc_mounts: Option<&'a [PathBuf]>,
    ) -> Result<Self, StateDirRefusal> {
        Ok(Self {
            trusted,
            proc_mounts,
            standing: Self::root(trusted, proc_mounts)?,
            place: PathBuf::from("/"),
            pending: Vec::new(),
            links: 0,
        })
    }

    /// Opens and judges `/`.
    fn root(trusted: Trusted, proc_mounts: Option<&[PathBuf]>) -> Result<HeldDirectory, Untrusted> {
        let top = Path::new("/");
        let refused = |fault| Untrusted::at(top, fault);
        if in_proc(proc_mounts, top) {
            return Err(refused(PathFault::Proc));
        }
        let pinned = opened_path(top, libc::O_PATH | libc::O_DIRECTORY, 0);
        let pinned = pinned.map_err(|_| refused(PathFault::Unread))?;
        trusted.judged(file_system_type(pinned.as_fd()), pinned.metadata(), top)?;
        HeldDirectory::of(pinned).map_err(|_| refused(PathFault::Unread))
    }

    /// Walks `path` and returns the directory the walk ends in. Under `makes` the walk makes each level of
    /// `path` it finds absent.
    fn ended(mut self, path: &Path, makes: bool) -> Result<Walked, StateDirRefusal> {
        if path.is_relative() {
            // The working directory is held first, and the walk of its path must end at it: a path that
            // leads to another directory by then names another chain than the one `path` goes on from.
            let unresolved = || Untrusted::at(path, PathFault::Unresolved);
            let here = opened_path(Path::new("."), libc::O_PATH | libc::O_DIRECTORY, 0);
            let here = here.and_then(HeldDirectory::of).map_err(|_| unresolved())?;
            let named = std::env::current_dir().map_err(|_| unresolved())?;
            if !named.is_absolute() {
                return Err(unresolved().into());
            }
            self.take(&named, false)?;
            let stands = self.standing.metadata();
            if !stands.and_then(|stands| here.is(&stands)).unwrap_or(false) {
                return Err(unresolved().into());
            }
        }
        self.take(path, makes)?;
        #[cfg(test)]
        super::replay_control::act_ahead_of("walkEnd");
        Ok(Walked {
            directory: self.standing,
            path: self.place,
        })
    }

    /// Takes the steps of `path` from where the walk stands, each of its names with `makes`.
    fn take(&mut self, path: &Path, makes: bool) -> Result<(), StateDirRefusal> {
        push_steps(&mut self.pending, path, makes);
        while let Some(step) = self.pending.pop() {
            match step {
                // A walk that stands in `/` has judged it.
                Step::Root if self.place.parent().is_none() => {}
                Step::Root => {
                    self.standing = Self::root(self.trusted, self.proc_mounts)?;
                    self.place = PathBuf::from("/");
                }
                Step::Up => self.up()?,
                Step::Name { name, makes } => self.enter(name, makes)?,
            }
        }
        Ok(())
    }

    /// Steps to the parent of the directory the walk stands in, which it opens as `..` there and judges as
    /// it judged the entry on the way down. The parent of `/` is `/`.
    fn up(&mut self) -> Result<(), StateDirRefusal> {
        let Some(level) = self.place.parent().map(Path::to_owned) else {
            return Ok(());
        };
        let refused = |fault| Untrusted::at(&level, fault);
        let above = self.standing.parent();
        let above = above.map_err(|_| refused(PathFault::Unread))?;
        (self.trusted).judged(above.file_system_type(), above.metadata(), &level)?;
        self.standing = above;
        self.place = level;
        Ok(())
    }

    /// Takes one name from where the walk stands: pins the entry, judges it, and then steps into a
    /// directory or queues a link's text. Under `makes` it makes the entry where none stands.
    fn enter(&mut self, name: OsString, makes: bool) -> Result<(), StateDirRefusal> {
        let level = self.place.join(&name);
        let refused = |fault| Untrusted::at(&level, fault);
        if in_proc(self.proc_mounts, &level) {
            return Err(refused(PathFault::Proc).into());
        }
        let pinned = match self.standing.entry(&name, PIN, 0) {
            Err(absent) if makes && absent.kind() == io::ErrorKind::NotFound => {
                made_below(&self.standing, &name).map_err(|error| {
                    StateDirRefusal::new(level.clone(), StateDirFault::Create(error))
                })?;
                self.standing.entry(&name, PIN, 0)
            }
            pinned => pinned,
        };
        let pinned = pinned.map_err(|_| refused(PathFault::Unread))?;
        let kind = file_system_type(pinned.as_fd());
        let meta = self.trusted.judged(kind, pinned.metadata(), &level)?;
        if meta.file_type().is_symlink() {
            // The kernel follows at most this many links in one resolution.
            self.links += 1;
            if self.links > LINKS_FOLLOWED {
                return Err(refused(PathFault::Unresolved).into());
            }
            let text = link_text(&pinned).map_err(|_| refused(PathFault::Unresolved))?;
            push_steps(&mut self.pending, &text, false);
            return Ok(());
        }
        if !meta.is_dir() {
            return Err(self.no_directory(level, makes));
        }
        let entered = HeldDirectory::of(pinned);
        self.standing = entered.map_err(|_| refused(PathFault::Unread))?;
        self.place = level;
        Ok(())
    }

    /// The refusal of `level`, an admitted entry that is neither a directory nor a link. Where the walk
    /// would have made `level`, it refuses as the making of a directory there does: `EEXIST` at the path's
    /// last level, `ENOTDIR` at the level it would make next. Every other walk opens no directory at it.
    fn no_directory(&self, level: PathBuf, makes: bool) -> StateDirRefusal {
        let unmade = |level, errno| {
            let error = io::Error::from_raw_os_error(errno);
            StateDirRefusal::new(level, StateDirFault::Create(error))
        };
        match self.pending.last() {
            None if makes => unmade(level, libc::EEXIST),
            Some(Step::Name { name, makes: true }) if makes => {
                unmade(level.join(name), libc::ENOTDIR)
            }
            _ => Untrusted::at(&level, PathFault::Unread).into(),
        }
    }
}

/// Makes the directory `name` in `above` with mode `0o700`, through the held directory's
/// `/proc/thread-self/fd` path, so the level is made in the directory the walk judged whatever that
/// directory's own path names by then. An entry that stands at the name by then counts as made: the walk
/// pins and judges what stands there.
fn made_below(above: &HeldDirectory, name: &OsStr) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let level = above.anchored().join(name);
    match fs::DirBuilder::new().mode(0o700).create(level) {
        Err(stands) if stands.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        made => made,
    }
}

/// Creates `state_dir` where it is missing and checks that only root or
/// `owner` can reach or write it, in one walk of the rule of
/// [`private_state_dir`]: the walk judges each entry on the way on a
/// descriptor it holds, makes each missing level of the path with mode
/// `0o700` in the judged directory it holds for that level's parent, and
/// judges the level it made before it takes a step through it. So nothing
/// is made below a directory the rule refuses, and a `name/../` detour
/// makes its levels where the walk stands, not where the path's text does.
/// A level that a link's text names is not made.
///
/// # Errors
///
/// `prepare_state_dir` propagates errors from `Trusted::read(owner)` before
/// creating any directory. Every other error carries a [`StateDirRefusal`],
/// which identifies the refused path. A failed path check returns a
/// `PermissionDenied` error with the [`PathFault`] of that check; a failed
/// directory creation returns an error of the creation error's kind that
/// holds the creation error, and so does an entry that is no directory
/// where the walk would make or enter one: `AlreadyExists` at the path's
/// last level, `NotADirectory` at the level below it.
/// For a failed path check, the message states the rule's owner, write-bit
/// and file system type requirements for the failing component.
pub fn prepare_state_dir(state_dir: &Path, owner: u32) -> io::Result<()> {
    let makes = true;
    let walked = Trusted::read(owner)?.walked(state_dir, None, makes);
    walked.map(drop).map_err(io::Error::from)
}

impl<K: Kernel> Binder<K> {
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
        let no_iommu = match shown(&parameter).and_then(fs::read_to_string) {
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
        let listing = shown(&members)
            .and_then(fs::read_dir)
            .map(|members| members.map(|entry| entry.map(|entry| entry.file_name())));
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
    ) -> Result<(Controller, DeviceState, File, Box<Path>), BindError> {
        let controller = self.host.resolve(device).map_err(BindError::Identity)?;
        let pause = |span| self.kernel.settle(span);
        let (claim, node) = self
            .host
            .check_unused_through(&controller.namespace, closing, asked, &pause)
            .map_err(BindError::Identity)?;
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
        Ok((controller, original, claim, node))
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
            .resolve_eni_while(&self.kernel, request.metadata, request.id, seen, |netdev| {
                let (state, kept) = (self.host).net_state_listed(&self.kernel, ip.take(), netdev);
                read.set(kept);
                state
            })
            .map_err(BindError::Eni)?;
        self.vfio_ready(&found.bdf, posture)?;
        Ok((found, net.map_err(BindError::Eni)?, seen))
    }

    /// `start_ip` overlaps the startup of the `ip` programs a network read
    /// finishes with the work before that read. A failed start leaves the
    /// read to start its own pair and report any failure from that attempt.
    fn start_ip(&self) -> Option<IpShows<'_>> {
        IpShows::start(&self.kernel).ok()
    }

    /// Builds the ENI record the bind writes: the resolution, the network
    /// state read beside its metadata requests, and the driver state release
    /// restores, with the peers' next hops left for `bind` to resolve under
    /// the device lock.
    ///
    /// # Errors
    ///
    /// The resolution's, VFIO and network-state refusals,
    /// `Attribute("local-ipv4s")` for a device whose addresses lack the
    /// metadata's address, and `Attribute("driver_override")` for an
    /// unreadable override.
    fn eni_first_check(
        &self,
        eni: &EniRequest<'_>,
        posture: VfioPosture,
        read: &Cell<Listings>,
    ) -> Result<EniChecked, BindError> {
        let ip = self.start_ip();
        let (found, net, seen) = self.eni_preflight(eni, posture, None, ip, read)?;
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
        Ok(EniChecked { binding, seen })
    }

    /// Repeats the first check's resolution, network-state and VFIO checks
    /// with what that check saw, and refuses with `Changed` when the ENI,
    /// its driver state or its network configuration differs from the
    /// record. The caller holds the ENI's device lock from before this call
    /// through the move it guards.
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
        let EniChecked { binding, seen } = checked;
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
    /// `eni.next_hops`, `eni.ipv4` or `eni.mac` holds a well-formed value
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
    /// Each replay of a rollback that restores the ENI waits up to 180
    /// seconds for the host's `RouteStepLock` when another owner's release
    /// or rollback holds the lock. If a replay fails to acquire
    /// `RouteStepLock`, including on timeout, `Unrestored` records the
    /// `network` step's error regardless of the ENI's device name.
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
                let bound = self.bound(request, lock, &read, &asked);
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

    fn bound(
        &self,
        request: &BindRequest<'_>,
        lock: OwnerLock,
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
                || request
                    .eni
                    .is_some_and(|eni| eni.peers.is_empty() || eni.peers.len() > MAX_PEERS)
            {
                return Err(BindError::Request);
            }
            let checks = || -> Result<_, BindError> {
                let controller = request
                    .device
                    .map(|device| {
                        self.preflight(&device, request.posture, false, asked).map(
                            |(controller, original, claim, _)| {
                                (device, controller, original, claim)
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
            .map(|(_, found, _, _)| found.bdf.as_str())
            .chain(
                eni.iter()
                    .map(|(_, checked)| checked.binding.eni.bdf.as_str()),
            )
            .collect();
        // Each device's lock, taken once, spans its ownership check, the
        // record's publication and its driver move, so no other owner that
        // takes the device lock records or moves the device meanwhile.
        let _devices = bdfs
            .iter()
            .map(|bdf| checkpoint::step("deviceLock", bdf, || self.lock_device(bdf)))
            .collect::<Result<Vec<_>, _>>()?;
        checkpoint::step("consultRecords", "", || {
            self.check_unrecorded(&lock, &bdfs, request.others)
        })?;
        // Resolving the next hops can remove and refresh neighbor entries,
        // a change to the ENI's network state, so it runs once the ownership
        // check passed, under the ENI's device lock, while the ENI is still
        // on `ena` and its network device still names its function.
        if let Some((wanted, checked)) = eni.as_mut() {
            let binding = &mut checked.binding;
            let bdf = binding.eni.bdf.as_str();
            if self.host.driver(bdf).as_deref() != Some(ENA_DRIVER)
                || self.host.netdev_function(&binding.eni.netdev).as_deref() != Some(bdf)
            {
                return Err(BindError::Changed);
            }
            binding.next_hops = checkpoint::step("resolveHops", bdf, || {
                self.host
                    .next_hops(&self.kernel, &binding.eni, wanted.peers)
            })
            .map_err(BindError::Eni)?;
        }
        let (instance, boot) = self.host.shown_instance_and_boot().ok_or(BindError::Host)?;
        let nvme = controller
            .as_ref()
            .map(|(device, controller, original, _)| {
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
        let mappings = Mappings {
            instance,
            boot,
            wc: request.wc.clone(),
            nvme,
            eni: eni.as_ref().map(|(_, checked)| checked.binding.clone()),
        };
        checkpoint::step("publish", "", || {
            mappings.write_in(lock.directory(), record)
        })
        .map_err(|error| BindError::Step {
            step: "mappings",
            error: Some(error),
            state: self.state(mappings.first_bdf()),
        })?;
        let mut moved = Vec::new();
        if let Err(error) = self.move_recorded(request, controller, eni, &mut moved, read, asked) {
            let error = match self.restore_moved(&mappings, &moved) {
                Ok(()) => match checkpoint::step("unlink", "", || {
                    Mappings::discard_in(lock.directory(), record)
                }) {
                    Err(discard) if moved.is_empty() => BindError::Step {
                        step: "mappings",
                        error: Some(discard),
                        state: self.state(mappings.first_bdf()),
                    },
                    _ => error,
                },
                Err(restore) => return Err(BindError::Unrestored(Box::new((error, restore)))),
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
    fn move_recorded(
        &self,
        request: &BindRequest<'_>,
        controller: Option<(DeviceRequest<'_>, Controller, DeviceState, File)>,
        eni: Option<(EniRequest<'_>, EniChecked)>,
        moved: &mut Vec<String>,
        read: &Cell<Listings>,
        asked: &RefCell<Vec<&'static str>>,
    ) -> Result<(), BindError> {
        if let Some((device, controller, original, first_claim)) = controller {
            drop(first_claim);
            let (again, state, claim, node) =
                checkpoint::step("secondCapture", &controller.bdf, || {
                    self.preflight(&device, request.posture, true, asked)
                })?;
            if again != controller || state != original {
                return Err(BindError::Changed);
            }
            self.host
                .check_wc_loaded(request.wc)
                .map_err(BindError::Wc)?;
            // The walk's readings can miss an open file that no table
            // shows as they read it. The kernel's own count misses none
            // that exists from the count's set of the size to the claim's
            // last open, unless another process set the device's block size
            // between the count's two claims, and its refusal comes
            // before the device is noted as moved and before its first
            // driver write. The count opens the node the check claimed, by
            // the path the check opened.
            let claim = recount(&self.kernel, &node, &controller.namespace, claim)
                .map_err(BindError::Identity)?;
            moved.push(controller.bdf.clone());
            self.move_to_vfio(&controller.bdf, KERNEL_DRIVER, Some(claim))?;
        }
        if let Some((eni, checked)) = eni {
            let bdf = checked.binding.eni.bdf.clone();
            checkpoint::step("secondCapture", &bdf, || {
                self.eni_second_check(&eni, request.posture, checked, read)
            })?;
            self.host
                .check_wc_loaded(request.wc)
                .map_err(BindError::Wc)?;
            moved.push(bdf.clone());
            self.move_to_vfio(&bdf, ENA_DRIVER, None)?;
        }
        Ok(())
    }

    fn lock_device(&self, bdf: &str) -> Result<DeviceLock, BindError> {
        DeviceLock::acquire(&self.host.under_root(Path::new(DEVICE_LOCKS)), bdf)
            .map_err(BindError::Lock)
    }

    /// Refuses with `OtherOwner` when a mappings file in one of `others`
    /// records one of `bdfs`, and with `Mappings` when one of `others` is
    /// not a readable directory or holds a mappings file that is
    /// unreadable, malformed or of another format version, a file with a
    /// well-formed value the read refuses among the malformed. It visits
    /// `others` in order, reads each present mappings file once, matches
    /// every address in `bdfs` against it, and returns the first refusal. The
    /// caller holds every device lock of `bdfs`, so each other owner that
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
    fn check_unrecorded(
        &self,
        lock: &OwnerLock,
        bdfs: &[&str],
        others: &[PathBuf],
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
            if held.is(&own).map_err(io)? {
                continue;
            }
            let ahead = held.link_metadata(name);
            #[cfg(test)]
            super::replay_control::act_ahead_of("consultRead");
            let mappings = match Mappings::read_in(&held, name) {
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
                        lookup if absent(&lookup) => None,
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
            let mut recorded = mappings
                .nvme
                .iter()
                .map(|n| &n.bdf)
                .chain(mappings.eni.iter().map(|e| &e.eni.bdf));
            if let Some(bdf) = recorded.find(|other| bdfs.contains(&other.as_str())) {
                return Err(BindError::OtherOwner {
                    bdf: bdf.clone(),
                    state_dir: state_dir.clone(),
                });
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
    fn move_to_vfio(&self, bdf: &str, driver: &str, claim: Option<File>) -> Result<(), BindError> {
        self.write(
            "override",
            bdf,
            self.host.pci(bdf).join("driver_override"),
            VFIO,
        )?;
        self.write("unbind", bdf, self.host.unbind_file(driver), bdf)?;
        drop(claim);
        self.write("bind", bdf, self.host.bind_file(VFIO), bdf)?;
        self.expect("bind", bdf, VFIO, Some(VFIO))
    }

    /// Restores the recorded devices whose address is in `moved`, under the
    /// device locks the bind holds, the ENI with its network state.
    fn restore_moved(&self, mappings: &Mappings, moved: &[String]) -> Result<(), BindError> {
        let nvme = mappings
            .nvme
            .as_ref()
            .filter(|n| moved.contains(&n.bdf))
            .map_or(Ok(()), |n| {
                let (driver, original) = (&n.original_driver, n.original_override.as_deref());
                self.restore(&n.bdf, driver, original, VfioUnbind::Moved)
            });
        let eni = mappings
            .eni
            .as_ref()
            .filter(|e| moved.contains(&e.eni.bdf))
            .map_or(Ok(()), |e| self.restore_eni(e, VfioUnbind::Moved));
        nvme.and(eni)
    }

    /// Restores every recorded device under the device locks the caller
    /// holds, the ENI with its network state, unbinding from `vfio-pci` only
    /// the devices in `guarded`.
    fn restore_recorded(&self, mappings: &Mappings, guarded: &[&String]) -> Result<(), BindError> {
        let unbind = VfioUnbind::Guarded(guarded);
        let nvme = mappings.nvme.as_ref().map_or(Ok(()), |n| {
            let (driver, original) = (&n.original_driver, n.original_override.as_deref());
            self.restore(&n.bdf, driver, original, unbind)
        });
        let eni = mappings
            .eni
            .as_ref()
            .map_or(Ok(()), |e| self.restore_eni(e, unbind));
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
                        self.host.netdev_function(netdev).as_deref()
                            == Some(binding.eni.bdf.as_str())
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
            .ok_or_else(|| BindError::Step {
                step: "network",
                error: Some(io::ErrorKind::NotFound.into()),
                state: self.state(&binding.eni.bdf),
            })?;
        self.restore_net_at(binding, index)
    }

    /// Restores the recorded MTU, link state, addresses and routes on the
    /// device at interface index `index`. Every command that writes names
    /// the device as `if<index>`. One `ip -batch` sets the MTU, the link
    /// state and the addresses; one `ip IP_SHOW` then reads the host's IPv4
    /// routes ([`HostRoutes`]), the device's own by the same word; and one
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
    /// `ip` flags as interrupted among them, a
    /// line of either route listing the reader cannot read, a read with a
    /// line behind its first link line that no index leads or with two lines led by `index`,
    /// a read that lists no device at `index` and one that lists another
    /// device holding `if<index>` fail the step
    /// behind the addresses and ahead of every route command. The read's
    /// run captures up to [`HostRoutes::STDOUT`] bytes of output, twice the
    /// bound of every other run, since it prints the host's link lines
    /// beside its routes. A failed
    /// bind's rollback restores through this function as a release does.
    ///
    /// `ip` reads a device word as a name or altname before it reads `if<N>`
    /// as an index, so the word counts only when `ip -o link show` lists no
    /// other device holding it, and the route read judges its own link
    /// lines the same way. A device that takes the word behind the first
    /// listing takes the commands ahead of the route read, and one that
    /// takes it behind the read's link lines takes the route commands. A
    /// word another device holds at the first listing, and a first listing
    /// that does not lead exactly one line with the index, fail the step as
    /// `NotFound` before any command runs. A first listing `ip` flags as
    /// interrupted may lack the device that holds the word, and fails the
    /// step as a failed read before any command runs; so does the route
    /// read `ip` flags, ahead of every route command. Both are listing
    /// runs ([`Kernel::list`]); the batches that write are not, and no
    /// sentence on their standard error fails them.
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
    /// device. The first listing and the route read's link lines each show
    /// the device at `index` with its hardware address: a line of `index`
    /// that names another address than the recorded MAC
    /// ([`index_holds_mac`]) fails the step as `NotFound`, before any
    /// command at the first listing and ahead of every route command at the
    /// route read. A rename keeps the index and the address and fails
    /// neither. A device that takes the index behind the route read, or
    /// an Ethernet device given the recorded MAC, takes the commands that follow.
    ///
    /// The check compares the recorded MAC with the hardware address
    /// following `link/ether` in the link-type field. A `link/ipip` or
    /// `link/none` line fails the MAC check, whatever its alias reads.
    ///
    /// ROUTE-STEP: behind the addresses the replay takes the host's
    /// route-step lock ([`RouteStepLock`]) in the device lock directory and
    /// holds it from ahead of the route read to its return, behind its last
    /// route command, and starts each route batch holding the lock's open
    /// file, which that `ip` keeps to its exit. So no replay of another
    /// owner on the host makes its route read or runs a route command until
    /// this replay has returned and each `ip` that writes its routes has
    /// exited. The
    /// caller holds its owner lock and the ENI's device lock by then, and
    /// the replay acquires no lock under this one. The lock waits for its
    /// holder, for 180 seconds at the most. An acquisition that fails, as
    /// on a lock directory that no longer passes its checks or behind a
    /// wait that reached its bound, fails the step behind the addresses and
    /// ahead of the route read, with an error that names the lock and its
    /// directory and carries a [`RouteStepRefusal`].
    pub(super) fn restore_net_at(&self, binding: &EniBinding, index: u32) -> Result<(), BindError> {
        let failed = |error| BindError::Step {
            step: "network",
            error: Some(error),
            state: self.state(&binding.eni.bdf),
        };
        let device = format!("if{index}");
        let netdev = device.as_str();
        let listing = self
            .kernel
            .list("ip", &["-o", "link", "show"], "")
            .map_err(failed)?;
        if held_elsewhere(&listing, netdev, index) {
            return Err(failed(io::ErrorKind::NotFound.into()));
        }
        // The index names the ENI only while the ENI stays registered. The lookup found the ENI at this
        // index by its MAC and function; a device that took the index behind the ENI's leave shows another
        // MAC on the index's link line.
        let another = || {
            let text =
                "the link line of the interface index holds another MAC than the recorded one";
            failed(io::Error::new(io::ErrorKind::NotFound, text))
        };
        if !index_holds_mac(&listing, index, binding.eni.mac) {
            return Err(another());
        }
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
        // ROUTE-STEP: held to this function's return. A release or a rollback of another owner waits here
        // until this replay has returned and each `ip` that writes its routes has exited, and then reads
        // the routes this replay wrote. Its addresses stand by then: the address batch above runs ahead of
        // the lock.
        let locks = self.host.under_root(Path::new(DEVICE_LOCKS));
        let route_step = RouteStepLock::acquire(&locks)
            .map_err(|error| failed(RouteStepRefusal::error(&locks, error)))?;
        // The read prints every link line beside the routes, so its run captures up to twice one run's bound.
        let shown = self
            .kernel
            .list_within("ip", &IP_SHOW, &shows, HostRoutes::STDOUT)
            .map_err(failed)?;
        let host = HostRoutes::read(&shown, index).map_err(failed)?;
        // The read's link lines show the device at the index again, behind the addresses: it is held to
        // the recorded MAC as the first listing's was, ahead of every route command.
        if !index_holds_mac(&shown, index, binding.eni.mac) {
            return Err(another());
        }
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
        let override_file = self.host.pci(bdf).join("driver_override");
        let refuse = || {
            // A failed bind's own `vfio-pci` override goes back to the recorded one before the refusal.
            if matches!(unbind, VfioUnbind::Moved)
                && self.host.driver_override(bdf).flatten().as_deref() == Some(VFIO)
            {
                self.write(
                    "override",
                    bdf,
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
            self.write("unbind", bdf, self.host.unbind_file(&driver), bdf)?;
        }
        match self.host.driver_link(bdf) {
            Some(None) => {
                self.write("override", bdf, override_file.clone(), original_driver)?;
                self.write("bind", bdf, self.host.bind_file(original_driver), bdf)?;
            }
            Some(Some(driver)) if driver == original_driver => {}
            // Another actor bound the device after the unbind, or its driver cannot be read.
            _ => return refuse(),
        }
        let recorded = original_override.unwrap_or("\n");
        self.write("override", bdf, override_file, recorded)?;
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
    /// recorded driver, or unbound, goes straight to restore. Once it holds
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
    /// `Wc` when the running kernel or VFIO modules differ from the recorded
    /// manifest; `NotRecorded` when an address no longer holds its
    /// recorded device on `vfio-pci`, its original driver or none, or its
    /// driver lookup fails, or when the controller's live PCI pair differs
    /// from the recorded pair or falls outside the PCI pairs the recorded
    /// kind's identity rows list;
    /// `VfioInUse` while the kernel refuses a recorded device's VFIO group
    /// file because a process holds that file or one of the group's devices;
    /// `VfioGroup` when a guard cannot be verified; `Changed` when a device
    /// sits at its restore on a driver release may not unbind it from,
    /// `vfio-pci` without a guard or any third driver, which then writes
    /// nothing for it; `Network` when the ENI's device does not
    /// return; or the failed step with the device's actual state. The
    /// unlink runs only once every recorded device is restored. Every
    /// refusal and failure keeps the file, a failed unlink included, except
    /// a directory open or sync failing after the unlink, which returns its
    /// error as the `mappings` step with the file already removed.
    ///
    /// A record that the mappings read refuses for a well-formed value is a
    /// malformed file here: `Mappings(Format(..))` naming `eni.next_hops`,
    /// `eni.ipv4` or `eni.mac`. Behind the owner lock and its sweep, the
    /// read of the release's own record returns it ahead of the checks of
    /// the record, the host and the devices and of every restore, and the
    /// check of the other owners' records returns it for a record of
    /// `others`. Release then writes no driver file and keeps its record.
    /// The field names the test that failed and not the line at fault: a
    /// wrong `eni.cidr` is refused as `eni.ipv4` or as `eni.next_hops`,
    /// and an `eni.addresses` that lacks the address as `eni.ipv4`.
    /// The refusal does not say whether the release's own record or a
    /// record of `others` was refused. The refusal changes nothing, and
    /// the record stays as it is. A record that an older build wrote is
    /// released by that build's own checked release, with the full list
    /// of the other owners. The bind runbook
    /// (`docs/runbooks/failover/RB-bind-volume.md`) holds no procedure
    /// for a release. Every other case goes, with the record as it is,
    /// to the owner that runbook's Escalation row names, and
    /// nothing is restored by hand on the record's word: a record that
    /// does not read can name a PCI address that another device holds
    /// now.
    ///
    /// Each replay of a release that restores an ENI waits up to 180
    /// seconds for the host's `RouteStepLock` when another owner's release
    /// or rollback holds the lock. If a replay fails to acquire the lock,
    /// the release keeps the mappings file and fails its `network` step.
    pub fn release(&self, others: &[PathBuf]) -> Result<(), BindError> {
        self.release_kept(others).0.map(drop)
    }

    /// `release_kept` returns the staging entries the owner lock's sweep retained, even if release later fails.
    pub fn release_kept(
        &self,
        others: &[PathBuf],
    ) -> (Result<Released, BindError>, Vec<super::KeptStaging>) {
        let (released, kept) = self.release_digested(others);
        (released.map(|(released, _)| released), kept)
    }

    /// [`release_kept`](Self::release_kept) with the digest of the record the release consumed beside its
    /// outcome. Every release runs through this call, and a caller that wants no digest drops it.
    ///
    /// THE RELEASE'S RECORD: the digest of a successful release is the SHA-256, as 64 lowercase hexadecimal
    /// digits, of exactly the bytes that its one read of the record decoded under the owner lock, taken in
    /// the call that decoded them. The release reads the record for the digest at no other time, ahead of
    /// the lock or behind that read. A caller that read the record ahead of the release holds the digest of
    /// its own read, and the two are equal only where the release consumed the bytes that caller read.
    pub(crate) fn release_digested(
        &self,
        others: &[PathBuf],
    ) -> (
        Result<(Released, String), BindError>,
        Vec<super::KeptStaging>,
    ) {
        match checkpoint::step("owner", "", || OwnerLock::acquire(&self.state_dir)) {
            Ok(mut lock) => {
                let kept = lock.take_kept();
                (self.released(others, lock), kept)
            }
            Err(error) => (Err(BindError::Lock(error)), Vec::new()),
        }
    }

    fn released(
        &self,
        others: &[PathBuf],
        lock: OwnerLock,
    ) -> Result<(Released, String), BindError> {
        let (mappings, record_sha256) =
            checkpoint::step("readRecord", "", || lock.mappings_digested())
                .map_err(BindError::Mappings)?;
        let (instance, boot) = self.host.shown_instance_and_boot().ok_or(BindError::Host)?;
        let earlier = match mappings.check_current(&instance, &boot) {
            Ok(()) => false,
            Err(MappingsError::Boot) => true,
            Err(error) => return Err(BindError::Mappings(error)),
        };
        if earlier && !(formed_boot_id(&mappings.boot) && formed_boot_id(&boot)) {
            return Err(BindError::EarlierBoot(EarlierBoot::BootId));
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
        let eni = (mappings.eni.iter())
            .map(|e| (&e.eni.bdf, &e.original_driver, ENA_DRIVER, &ENA_PCI[..]));
        let devices: Vec<Recorded<'_>> = nvme.chain(eni).collect();
        let named = |&(_, recorded, kernel, _): &Recorded<'_>| recorded == kernel;
        if !earlier && !devices.iter().all(named) {
            return Err(BindError::Mappings(MappingsError::Format(
                "original_driver",
            )));
        }
        let bdfs: Vec<&str> = devices.iter().map(|(bdf, ..)| bdf.as_str()).collect();
        let locks = bdfs
            .iter()
            .map(|bdf| checkpoint::step("deviceLock", bdf, || self.lock_device(bdf)))
            .collect::<Result<Vec<_>, _>>()?;
        checkpoint::step("releaseConsult", "", || {
            self.check_unrecorded(&lock, &bdfs, others)
        })?;
        let released = match earlier {
            true => {
                self.check_clear(&devices)?;
                let boot = mappings.boot.clone();
                Released::Cleared { boot }
            }
            false => {
                self.restore_checked(&mappings, &devices)?;
                Released::Restored
            }
        };
        // The record goes before the device locks, so a bind that takes a
        // released device's lock finds no stale record of it.
        let discarded = checkpoint::step("unlink", "", || {
            Mappings::discard_in(lock.directory(), OsStr::new(MAPPINGS_NAME))
        })
        .map_err(|error| BindError::Step {
            step: "mappings",
            error: Some(error),
            state: self.state(mappings.first_bdf()),
        });
        drop(locks);
        discarded.map(|()| (released, record_sha256))
    }

    /// The caller must hold each recorded device's lock throughout
    /// `check_clear`.
    fn check_clear(&self, devices: &[Recorded<'_>]) -> Result<(), BindError> {
        for &(bdf, recorded, kernel, ids) in devices {
            let (pci, driver) = (self.host.pci_id(bdf), self.host.driver_link(bdf));
            let admitted = pci.is_some_and(|id| ids.contains(&id));
            let bound = matches!(&driver, Some(Some(driver)) if driver == kernel);
            if !(admitted && bound && recorded == kernel) {
                return Err(BindError::EarlierBoot(EarlierBoot::Device {
                    bdf: bdf.clone(),
                    kernel,
                    recorded: recorded.clone(),
                    pci,
                    driver,
                }));
            }
        }
        Ok(())
    }

    /// `restore_checked` guards the VFIO group of each recorded device on
    /// `vfio-pci` and restores every recorded device while the caller holds
    /// the device locks.
    fn restore_checked(
        &self,
        mappings: &Mappings,
        devices: &[Recorded<'_>],
    ) -> Result<(), BindError> {
        if mappings.eni.is_some() {
            (self.host.leader_network("network")).map_err(BindError::Eni)?;
        }
        let mut on_vfio = Vec::new();
        for &(bdf, original, _, ids) in devices {
            let state = self.state(bdf);
            let driver_ok = self.host.driver_link(bdf).is_some_and(|driver| {
                matches!(driver.as_deref(), None | Some(VFIO)) || driver.as_ref() == Some(original)
            });
            if !self.host.pci_id(bdf).is_some_and(|id| ids.contains(&id)) || !driver_ok {
                return Err(BindError::NotRecorded(state));
            }
            if state.driver.as_deref() == Some(VFIO) {
                on_vfio.push(bdf);
            }
        }
        let guards = on_vfio
            .iter()
            .map(|bdf| checkpoint::guard(bdf, || self.host.guard_group(&self.kernel, bdf)))
            .collect::<Result<Vec<File>, _>>()?;
        self.restore_recorded(mappings, &on_vfio)?;
        drop(guards);
        Ok(())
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

/// Whether `listing`, the output of `ip -o link show`, shows a device other
/// than the one at interface index `index` holding `word` as its name or an
/// altname. Each device prints on one line, led by its index and its name
/// closed by a colon, with a backslash where each line of its listing ends:
/// `3: d1: <BROADCAST> ...\    altname x9\    altname if2`. A VLAN prints its
/// lower device after its name, as `4: d0.5@d0:`. A line that does not open
/// with an index counts as holding the word, so the check refuses what it
/// cannot read. A listing that does not lead exactly one line with `index`
/// is refused the same way: none shows no device at the index, and a second
/// is a line of the words behind a newline in a link's alias, on which the
/// altnames of the alias's device print. The route read judges each link
/// line of its own listing by the same two functions ([`link_index`],
/// [`held_as`]) and the same count.
pub(super) fn held_elsewhere(listing: &str, word: &str, index: u32) -> bool {
    let mut own = 0;
    // `ip` ends a word at ASCII whitespace, so a device name holding other whitespace stays one word.
    let held = listing
        .lines()
        .filter(|line| !line.trim_ascii().is_empty())
        .any(|line| {
            let mut words = line.split_ascii_whitespace();
            match words.next().and_then(link_index) {
                Some(leading) if leading == index => {
                    own += 1;
                    false
                }
                Some(_) => held_as(words, word),
                None => true,
            }
        });
    held || own != 1
}

/// Whether a line of `listing`, the output of `ip -o link show` or of a
/// run that printed it beside route lines, that the interface index
/// `index` leads names `mac` as its device's hardware address, behind the
/// word `link/ether`: `3: d1: <BROADCAST> ...\    link/ether
/// 0a:11:22:33:44:55 brd ff:ff:ff:ff:ff:ff`. The kernel gives an index to
/// another device only once the device that held it has left the network
/// namespace, so the line of a device that took the ENI's index names
/// another address, unless that device was given the ENI's.
///
/// The parser recognizes `link/ether` only in the line's link-type field,
/// which `ip -o` prints after the backslash that separates the link
/// header from the address fields, with the MAC as the next word.
/// `ip` prints a link's alias after the link-layer address information.
pub(super) fn index_holds_mac(listing: &str, index: u32, mac: [u8; 6]) -> bool {
    listing.lines().any(|line| {
        let mut words = line.split_ascii_whitespace();
        let mut separated = false;
        words.next().and_then(link_index) == Some(index)
            && words.find(|word| {
                let field = separated && word.starts_with("link/");
                separated = word.ends_with('\\');
                field
            }) == Some("link/ether")
            && words.next().and_then(parse_mac) == Some(mac)
    })
}
