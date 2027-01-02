//! Resolution identifies the NVMe controller of the stated device kind in
//! the kernel's device tree while the controller's kernel driver is bound.
//!
//! On an [`IDENTITIES`] row whose serial is the volume ID, EBS reports the
//! volume's ID, without its hyphen, as the controller's serial: `vol-0123`
//! identifies the controller whose serial reads `vol0123`, padded with
//! spaces. On a row whose serial is stated, the operator names the
//! controller by its serial and the volume ID is the cache's name for it.
//! Resolution reads only directory listings, attribute files and
//! symbolic links. The in-use check also reads the mount, swap and process
//! tables and the device nodes, failing closed when one is unreadable. The
//! check then opens the namespace's node with `O_EXCL`; this exclusive claim
//! conflicts with a mount, swap area, or holder of the namespace or a
//! partition. The claim counts only once the opened descriptor itself, read
//! with `fstat`, is a block device whose device number is the one the
//! namespace's sysfs block class entry names, so the claim and the later
//! driver writes refer to the kernel object the sysfs resolution named.

use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeSet;
use std::ffi::{CStr, CString, OsStr, OsString};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, RawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::panic;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use super::behind_open::Opened;
use super::binder::Walked;
use super::canonical_number;
use super::changes::{Changes, Pass};
use super::held_directory::{
    HeldDirectory, Place, entry_of, link_target, opened_path, past_pin, reopened_evidence,
};
use super::host::{
    ATTRIBUTE_BYTES, Host, MOUNT_TABLE_BYTES, device_number, is_cache_volume, serial_of,
    volume_id_of,
};
use super::kind::{DeviceKind, DeviceRequest, is_serial};
use super::mappings::canonical_bdf;
use super::rings::Release;
use super::tool::{Word, raw};
use super::walk::{Directory, Node, RECORDS, Unanswered, slept, traces_every_process};
use crate::failover::identity::Split;
use crate::failover::records::Reach;

/// The EBS controller's PCI vendor and device.
const EBS_PCI: (u16, u16) = (0x1d0f, 0x8061);
const EBS_MODEL: &str = "Amazon Elastic Block Store";
const INSTANCE_STORAGE_MODEL: &str = "Amazon EC2 NVMe Instance Storage";
#[cfg(test)]
pub(super) const PLANTED_ROOT: &str = "thread-self/root-fdinfo";
/// The file a case plants in a base of a fixture to state the ID of the
/// mount that base stands on, which [`Host::stands_on`] reads there, and
/// [`Host::base_mount`] as the ID of the mount whose root the base is.
#[cfg(test)]
pub(super) const PLANTED_BASE: &str = ".base-mount-id";

/// The model and PCI vendor and device of the controllers that resolution
/// accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ControllerIdentity {
    pub(crate) model: &'static str,
    pub(crate) pci: (u16, u16),
}

impl ControllerIdentity {
    pub(crate) const EBS: Self = Self {
        model: EBS_MODEL,
        pci: EBS_PCI,
    };
}

/// `SerialRule` identifies the source of the device serial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SerialRule {
    /// The controller reports the volume ID's `vol` form as its serial.
    VolumeId,
    /// The operator states the serial.
    Stated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IdentityRow {
    pub(crate) kind: DeviceKind,
    pub(crate) identity: ControllerIdentity,
    pub(crate) serial: SerialRule,
    pub(crate) reach: Reach,
}

/// Resolution admits exactly the controller identities listed for each
/// device kind. The EBS identity stands in an `ebs` row and an `hdd` row
/// with the same serial rule, so on that controller only the stated kind,
/// and after the bind the recorded kind, tells an `hdd` volume from an
/// `ebs` one. The `nvme` and `hdd` instance storage rows share a model and
/// match distinct PCI devices.
///
/// For [`Reach::Instance`] and [`Reach::Attached`] rows, the acceptance table selects `Mechanism::SingleReach`
/// for the ownership supply. `Mechanism::SingleReach` reads NMIC bit 0 of the mapped namespace's Identify
/// data. A set bit refuses the supply with `SupplyRefusal::SharedNamespace`.
pub(crate) const IDENTITIES: [IdentityRow; 4] = [
    IdentityRow {
        kind: DeviceKind::Ebs,
        identity: ControllerIdentity::EBS,
        serial: SerialRule::VolumeId,
        reach: Reach::Shared,
    },
    IdentityRow {
        kind: DeviceKind::Nvme,
        identity: ControllerIdentity {
            model: INSTANCE_STORAGE_MODEL,
            pci: (0x1d0f, 0xcd01),
        },
        serial: SerialRule::Stated,
        reach: Reach::Instance,
    },
    IdentityRow {
        kind: DeviceKind::Hdd,
        identity: ControllerIdentity::EBS,
        serial: SerialRule::VolumeId,
        reach: Reach::Attached,
    },
    IdentityRow {
        kind: DeviceKind::Hdd,
        identity: ControllerIdentity {
            model: INSTANCE_STORAGE_MODEL,
            pci: (0x1d0f, 0xcd02),
        },
        serial: SerialRule::Stated,
        reach: Reach::Instance,
    },
];

const _: () = {
    let mut i = 0;
    while i < IDENTITIES.len() {
        let mut j = i + 1;
        while j < IDENTITIES.len() {
            let (a, b) = (&IDENTITIES[i], &IDENTITIES[j]);
            assert!(
                a.kind as u8 != b.kind as u8
                    || a.identity.pci.0 != b.identity.pci.0
                    || a.identity.pci.1 != b.identity.pci.1,
                "two IDENTITIES rows hold one kind and PCI pair"
            );
            assert!(
                a.identity.pci.0 != b.identity.pci.0
                    || a.identity.pci.1 != b.identity.pci.1
                    || a.reach as u8 != b.reach as u8,
                "two IDENTITIES rows of one PCI pair hold one reach"
            );
            j += 1;
        }
        i += 1;
    }
};

/// `identities` yields the rows of the identity table, each as the device
/// kind, the model text the controller reports and its PCI (vendor ID,
/// device ID) pair.
pub fn identities() -> impl Iterator<Item = (DeviceKind, &'static str, (u16, u16))> {
    IDENTITIES
        .iter()
        .map(|row| (row.kind, row.identity.model, row.identity.pci))
}

/// For a (`kind`, `pci`) pair outside [`IDENTITIES`], [`Reach::Shared`] treats the device as reachable from several
/// hosts.
pub(crate) fn identity_reach(kind: DeviceKind, pci: (u16, u16)) -> Reach {
    identity_row(kind, pci).map_or(Reach::Shared, |row| row.reach)
}

/// The row of [`IDENTITIES`] for `kind` and the PCI vendor and device pair `pci`, or `None` when the table holds no
/// such row. The table holds at most one row for a kind and pair, which the constant check above asserts.
pub(crate) fn identity_row(kind: DeviceKind, pci: (u16, u16)) -> Option<&'static IdentityRow> {
    IDENTITIES
        .iter()
        .find(|row| row.kind == kind && row.identity.pci == pci)
}

/// Bytes per sector of a block device's `size` attribute.
const SECTOR: u64 = 512;

/// Passes over the SCSI target's file backstores one reading makes before it
/// refuses: one, and one more for each pass an adapter or a backstore was
/// added under. A host whose backstores are created faster than the passes
/// complete is refused.
const BACKSTORE_PASSES: u32 = 8;

/// Passes over the loop devices, or over the Xen block backends, one reading
/// makes before it refuses: one, and one more for each pass the host's
/// uevent counter moved across. A host that sends uevents faster than the
/// passes complete is refused.
const UEVENT_PASSES: u32 = 8;

/// `UNUSED_TRIES` limits the total attempts per unused-device check.
pub(super) const UNUSED_TRIES: u32 = 4;

/// The check pauses for `LISTING_PAUSE` before a retry that follows
/// [`Try::Listing`].
pub(super) const LISTING_PAUSE: Duration = Duration::from_secs(10);

pub(super) enum Try {
    /// The exclusive claim and the path of the node it was opened at.
    Granted(File, Box<Path>),
    /// No reading found a use, and the two loop readings read different
    /// uevent counts.
    Moved,
    /// A process reading returned [`Unanswered::Listing`] and no reading
    /// found a use. [`Try::Listing`] carries the first such reading's label.
    Listing(&'static str),
}

/// Passes over the USB gadget LUNs one reading makes before it refuses: one,
/// and one more for each pass a gadget changed under. A host whose gadgets
/// are rewritten faster than the passes complete is refused.
const LUN_PASSES: u32 = 8;

/// Passes over the NVMe target namespaces one reading makes before it
/// refuses: one, and one more for each pass a subsystem changed under. A
/// host whose target namespaces are rewritten faster than the passes
/// complete is refused.
const TARGET_PASSES: u32 = 8;

/// Passes over the OCFS2 heartbeat regions one reading makes before it
/// refuses: one, and one more for each pass a cluster changed under. A host
/// whose regions are rewritten faster than the passes complete is refused.
const HEARTBEAT_PASSES: u32 = 8;

/// Readings of the RNBD export listing one check makes before it refuses:
/// it returns once two readings in a row list the same exports.
const RNBD_PASSES: u32 = 8;

/// `LOOP_GET_STATUS64`.
const LOOP_GET_STATUS64: libc::Ioctl = 0x4c05;

/// `struct loop_info64`. The kernel fills `device`, `inode` and `rdevice`
/// from the backing file's attributes: the device number of its filesystem,
/// its inode, and the device it is the node of, zero for a regular file.
#[repr(C)]
struct LoopInfo {
    device: u64,
    inode: u64,
    rdevice: u64,
    offset: u64,
    sizelimit: u64,
    number: u32,
    encrypt_type: u32,
    encrypt_key_size: u32,
    flags: u32,
    file_name: [u8; 64],
    crypt_name: [u8; 64],
    encrypt_key: [u8; 32],
    init: [u64; 2],
}

// The request number does not encode a size, so the kernel writes its whole
// 232-byte record.
const _: () = assert!(size_of::<LoopInfo>() == 232);

/// The resolved controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Controller {
    pub bdf: String,
    /// The namespace's block device name, `nvme<c>n<n>`.
    pub namespace: String,
    pub nsid: u32,
    pub sector_size: u32,
    pub capacity: u64,
    /// The kind of the identity row that admitted the controller.
    pub kind: DeviceKind,
    /// The serial resolution found the controller by.
    pub serial: String,
    /// The PCI vendor and device read at `bdf`.
    pub pci: (u16, u16),
}

/// Why resolution refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityError {
    /// Resolution requires `vol-` or `vol` followed by hexadecimal digits.
    /// With a stated serial, the cache requires 1 to 17 lowercase
    /// hexadecimal digits after the normalized `vol-` prefix.
    VolumeId,
    /// The stated serial fails [`is_serial`].
    SerialGrammar,
    /// The lookup matches zero controllers. It uses the stated serial when
    /// present and the volume ID's `vol` form otherwise.
    NotFound,
    /// The lookup matches more than one controller.
    Duplicate,
    /// `KindModel` signals a model mismatch for `kind`. `read` is `None`
    /// when the resolver cannot read the model.
    KindModel {
        kind: DeviceKind,
        read: Option<String>,
    },
    /// `KindPci` signals a PCI pair mismatch for `kind`. `read` is `None`
    /// when the resolver cannot read the pair.
    KindPci {
        kind: DeviceKind,
        read: Option<(u16, u16)>,
    },
    /// The operator stated a serial and the matched row's serial is the
    /// volume ID: the EBS identity, under `ebs` or `hdd`.
    SerialStated {
        kind: DeviceKind,
    },
    /// The matched row takes a stated serial and the operator stated none:
    /// the instance storage model, under `nvme` or `hdd`.
    SerialMissing {
        kind: DeviceKind,
    },
    /// The controller holds no namespace, or more than one.
    Namespaces(usize),
    /// An identity or geometry attribute is missing or malformed.
    Attribute(&'static str),
    /// The namespace or a partition is mounted, swapped on, held, open or under an OCFS2 heartbeat region; the string names it.
    InUse(String),
    /// A partition or holder listing, the mount, swap or process table, a
    /// loop device or SCSI target backstore listing, an OCFS2 cluster or
    /// heartbeat region listing or a heartbeat region's device entry, a
    /// device node, the claimed descriptor's metadata, or the namespace's
    /// sysfs device number is unreadable, or that device number is not
    /// `major:minor`, or the pNFS block layout client is in use, built into
    /// the kernel, or its use count or the kernel's symbol table is
    /// unreadable, so the device's use or identity is unknown; or the
    /// count of the namespace's open files has no answer, at the step
    /// [`recount`](super::count::recount) names. Resolution answers
    /// `Unverifiable("controllers")` when a mount covers the controller
    /// listing, its open fails with an error other than not found, or its
    /// read fails to yield an entry. A reading of the processes that has no
    /// answer carries the label of its cause, as
    /// [`Host::check_unused`] lists them.
    Unverifiable(&'static str),
    InotifyInstance(Option<i32>),
    /// The descriptor the exclusive open returned is not the block device
    /// the namespace's sysfs entry names, or an open the count made is not
    /// the device the check claimed; the string names the namespace.
    Substituted(String),
    /// The kernel counted an open file of the namespace's block device or
    /// of one of its partitions at the binder's last open before the move,
    /// where the check's readings showed no use; the string names the
    /// namespace.
    OpenFile(String),
}

pub(crate) fn format_pci((vendor, device): (u16, u16)) -> String {
    format!("{vendor:04x}:{device:04x}")
}

/// The pair [`format_pci`] writes as `text`; `None` for any other spelling.
pub(crate) fn parse_pci(text: &str) -> Option<(u16, u16)> {
    let (vendor, device) = text.split_once(':')?;
    let hex = |part: &str| {
        (part.len() == 4 && part.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
            .then(|| u16::from_str_radix(part, 16).ok())
            .flatten()
    };
    Some((hex(vendor)?, hex(device)?))
}

/// `Display` writes the refusal code as the variant name in lowercase words
/// joined by `-`, followed by `field=value` pairs, `unreadable` for a value
/// resolution could not read. `Display` quotes model strings.
impl fmt::Display for IdentityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::VolumeId => f.write_str("volume-id"),
            Self::SerialGrammar => f.write_str("serial-grammar"),
            Self::NotFound => f.write_str("not-found"),
            Self::Duplicate => f.write_str("duplicate"),
            Self::KindModel { kind, read } => {
                write!(f, "kind-model kind={kind} model=")?;
                match read {
                    Some(model) => write!(f, "{model:?}"),
                    None => f.write_str("unreadable"),
                }
            }
            Self::KindPci { kind, read } => {
                write!(f, "kind-pci kind={kind} pci=")?;
                match read {
                    Some(pci) => f.write_str(&format_pci(*pci)),
                    None => f.write_str("unreadable"),
                }
            }
            Self::SerialStated { kind } => write!(f, "serial-stated kind={kind}"),
            Self::SerialMissing { kind } => write!(f, "serial-missing kind={kind}"),
            Self::Namespaces(count) => write!(f, "namespaces count={count}"),
            Self::Attribute(name) => write!(f, "attribute name={name}"),
            Self::InUse(device) => write!(f, "in-use device={device}"),
            Self::Unverifiable(what) => write!(f, "unverifiable what={what}"),
            Self::InotifyInstance(errno) => {
                f.write_str("inotify-instance bound=fs.inotify.max_user_instances error=")?;
                match errno {
                    Some(errno) => write!(f, "{}", io::Error::from_raw_os_error(*errno)),
                    None => f.write_str("unknown"),
                }
            }
            Self::Substituted(namespace) => write!(f, "substituted namespace={namespace}"),
            Self::OpenFile(namespace) => write!(f, "open-file namespace={namespace}"),
        }
    }
}

impl std::error::Error for IdentityError {}

/// The label [`IdentityError::Unverifiable`] carries when a mount covers an
/// entry of `proc` that the process readings judge, or when the check
/// cannot resolve such an entry or place `proc` in the mount table and so
/// cannot tell: the cover test fails closed under this one label.
pub(super) const COVERED: &str = "processes-covered";

/// The label [`IdentityError::Unverifiable`] carries for a descriptor walk
/// that has no answer for `cause`. A walk reads no ring, so a cause of a
/// ring's rereading bounds is none of its own and takes the label of its
/// other failed reads.
pub(super) const fn walk_label(cause: Unanswered) -> &'static str {
    match cause {
        Unanswered::Moving => "processes-moving",
        Unanswered::Listing => "processes-listing",
        Unanswered::Threads => "processes-threads",
        Unanswered::Descriptors => "processes-descriptors",
        Unanswered::Capability => "processes-capability",
        Unanswered::Walker => "processes-walker",
        Unanswered::Reads | Unanswered::Passes | Unanswered::Unread => "processes-unread",
    }
}

/// The label [`IdentityError::Unverifiable`] carries for a ring pass that
/// has no answer for `cause`. A ring pass makes no capability check, starts
/// no walker and has no bound on a table's descriptors, so such a cause is
/// none of its own and takes the label of its other failed reads.
pub(super) const fn ring_label(cause: Unanswered) -> &'static str {
    match cause {
        Unanswered::Moving => "rings-moving",
        Unanswered::Listing => "rings-listing",
        Unanswered::Threads => "rings-threads",
        Unanswered::Reads => "rings-reads",
        Unanswered::Passes => "rings-passes",
        Unanswered::Descriptors
        | Unanswered::Capability
        | Unanswered::Walker
        | Unanswered::Unread => "rings-unread",
    }
}

/// For [`Unanswered::Listing`], `listed` returns an empty list and stores
/// the label in `unsettled` unless `unsettled` holds one.
///
/// # Errors
///
/// `listed` maps each other cause to `IdentityError::Unverifiable` with
/// that cause's label.
pub(super) fn listed<T>(
    read: Result<Vec<T>, Unanswered>,
    label: fn(Unanswered) -> &'static str,
    unsettled: &Cell<Option<&'static str>>,
) -> Result<Vec<T>, IdentityError> {
    match read {
        Err(Unanswered::Listing) => {
            unsettled.set(unsettled.get().or(Some(label(Unanswered::Listing))));
            Ok(Vec::new())
        }
        read => read.map_err(|cause| IdentityError::Unverifiable(label(cause))),
    }
}

impl Host {
    /// The resolver selects the unique controller matching the stated serial
    /// or, if omitted, the volume ID's `vol` form, checks the controller's
    /// model, PCI pair and serial rule against a row of the stated kind in
    /// [`identity_rows`](Self::identity_rows), and reads its namespace's
    /// identity and geometry.
    ///
    /// `NotFound` requires a whole sysfs at `sys`:
    /// [`whole`](Self::whole) determines whether `sys` names one. A listing
    /// removed after its open reads as an empty one, so at the end of a
    /// scan with no match the listing's path must still name the opened
    /// directory, by device and inode. Matching device and inode
    /// establishes directory identity; the completeness of the kernel scan
    /// remains uncertain.
    ///
    /// A controller match has a requirement of its own: the controller
    /// listing and each attribute the match reads pass
    /// [`shown`](Self::shown). Where the table holds no record at or below
    /// the canonical name of `sys`, that requires `sys` as spelled to be
    /// the root of a mount that one record of the table names by its ID as
    /// a whole `sysfs`, under whatever spelling the table prints for its
    /// place.
    ///
    /// # Errors
    ///
    /// In this order: `VolumeId`, `SerialGrammar`, `Unverifiable("mounts")`
    /// for a mount table that is unreadable or that [`Mounts::of`] refuses,
    /// `NotFound` for a
    /// controller listing whose open finds it missing under a whole sysfs,
    /// `Unverifiable("controllers")` for a listing a mount covers, a
    /// subtree of sysfs mounted at `sys` included, or whose open fails
    /// otherwise or finds it missing with no whole sysfs. The scan reports
    /// the first error in entry order: `Unverifiable("controllers")` for an
    /// item the listing's read fails to yield, `Attribute("serial")` for a
    /// controller whose serial is unreadable and `Duplicate` at the second
    /// controller that holds the serial. A scan that ends with no match
    /// answers `NotFound` under a whole sysfs whose listing path names the
    /// opened directory, and `Unverifiable("controllers")` otherwise. Then
    /// `Attribute("device")`, `KindModel`, `KindPci`, `SerialStated`,
    /// `SerialMissing`, `Attribute("namespace")`, `Namespaces`, then
    /// `Attribute` for the namespace's geometry. An entry a mount
    /// covers (`Host::shown`) is unreadable.
    ///
    /// The resolver counts the controller's entries whose names are
    /// `nvme<c>n` followed by ASCII digits. For zero or multiple entries it
    /// returns `Namespaces` with the count. For a single entry whose name
    /// `character_names` rejects, such as `nvme1n01` or `nvme01n1`, it
    /// returns `Attribute("namespace")`.
    pub fn resolve(&self, device: &DeviceRequest<'_>) -> Result<Controller, IdentityError> {
        let volume_serial = serial_of(device.volume).ok_or(IdentityError::VolumeId)?;
        // A stated serial identifies the controller, so resolution validates
        // the volume ID as a cache name.
        if device.serial.is_some() && !is_cache_volume(device.volume) {
            return Err(IdentityError::VolumeId);
        }
        let ranged = |name: String| Split::of(&name).is_some();
        if device.kind == DeviceKind::Nvme && volume_id_of(device.volume).is_some_and(ranged) {
            return Err(IdentityError::VolumeId);
        }
        let serial = match device.serial {
            Some(stated) if is_serial(stated) => stated.to_owned(),
            Some(_) => return Err(IdentityError::SerialGrammar),
            None => volume_serial,
        };
        let class = self.sys.join("class/nvme");
        let unreadable = |_| IdentityError::Unverifiable("mounts");
        let text = self.mount_table().map_err(unreadable)?;
        let mounts = Mounts::of(&text, self).map_err(unreadable)?;
        let absent = |scanned: Option<&libc::stat>| {
            let held = match self.held_sysfs(&mounts, &class) {
                Some(Err(_)) => return IdentityError::Unverifiable("mounts"),
                held => held.and_then(Result::ok),
            };
            let listed = held.map(|base| base.stat_of(c"class/nvme"));
            let certified = match (listed, scanned) {
                (Some(Err(error)), None) => error.kind() == io::ErrorKind::NotFound,
                (Some(Ok(now)), Some(at_open)) => {
                    (now.st_dev, now.st_ino) == (at_open.st_dev, at_open.st_ino)
                }
                _ => false,
            };
            match certified {
                true => IdentityError::NotFound,
                false => IdentityError::Unverifiable("controllers"),
            }
        };
        let shown = |entry: &Path| {
            let shown = self.shown(&mounts, entry).ok()?;
            Self::read_within(shown, ATTRIBUTE_BYTES)
        };
        let identity =
            |entry: &Path| (self.shown(&mounts, entry).ok()).and_then(Self::identity_field);
        let controllers = match self.listing(&mounts, &class) {
            Ok(controllers) => controllers,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(absent(None)),
            Err(_) => return Err(IdentityError::Unverifiable("controllers")),
        };
        let at_open = controllers.status();
        let mut listed = Vec::new();
        let mut records = vec![0; RECORDS];
        let read = controllers.rest(&mut records, |name| {
            listed.push(Ok(class.join(OsStr::from_bytes(name.to_bytes()))));
        });
        listed.extend(read.err().map(Err));
        let controller = match Self::serial_match(listed, &serial, identity) {
            // A listing removed after its open reads as an empty listing.
            Err(IdentityError::NotFound) => {
                return Err(match at_open {
                    Ok(at_open) if Self::names_opened(&class, &at_open) => absent(Some(&at_open)),
                    _ => IdentityError::Unverifiable("controllers"),
                });
            }
            found => found?,
        };
        let function = controller.join("device");
        let bdf = (self.shown(&mounts, &function))
            .and_then(fs::canonicalize)
            .ok()
            .and_then(|path| path.file_name()?.to_str().map(str::to_owned))
            .ok_or(IdentityError::Attribute("device"))?;
        let kind = device.kind;
        let rows = self.identity_rows();
        let model = identity(&controller.join("model"));
        let mut modelled = (rows.iter())
            .filter(|row| row.kind == kind && Some(row.identity.model) == model.as_deref())
            .peekable();
        if modelled.peek().is_none() {
            return Err(IdentityError::KindModel { kind, read: model });
        }
        let pci = self.pci_id(&bdf);
        let row = modelled
            .find(|row| Some(row.identity.pci) == pci)
            .ok_or(IdentityError::KindPci { kind, read: pci })?;
        match (row.serial, device.serial) {
            (SerialRule::VolumeId, Some(_)) => return Err(IdentityError::SerialStated { kind }),
            (SerialRule::Stated, None) => return Err(IdentityError::SerialMissing { kind }),
            (SerialRule::VolumeId, None) | (SerialRule::Stated, Some(_)) => {}
        }
        let name = controller
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        let prefix = format!("{name}n");
        let entries: Vec<_> = (self.shown(&mounts, &controller))
            .and_then(fs::read_dir)
            .and_then(|entries| entries.map(|entry| Ok(entry?.file_name())).collect())
            .map_err(|_| IdentityError::Attribute("namespace"))?;
        let namespaces: Vec<String> = entries
            .into_iter()
            .filter_map(|entry| entry.into_string().ok())
            .filter(|entry| {
                entry
                    .strip_prefix(&prefix)
                    .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
            })
            .collect();
        let [namespace] = <[String; 1]>::try_from(namespaces)
            .map_err(|found| IdentityError::Namespaces(found.len()))?;
        if character_names(&namespace).is_none() {
            return Err(IdentityError::Attribute("namespace"));
        }
        let attr = |relative: &'static str| -> Result<u64, IdentityError> {
            shown(&controller.join(&namespace).join(relative))
                .and_then(|text| text.parse().ok())
                .ok_or(IdentityError::Attribute(relative))
        };
        let nsid = u32::try_from(attr("nsid")?).map_err(|_| IdentityError::Attribute("nsid"))?;
        let sector_size = u32::try_from(attr("queue/logical_block_size")?)
            .map_err(|_| IdentityError::Attribute("queue/logical_block_size"))?;
        let capacity = attr("size")?
            .checked_mul(SECTOR)
            .ok_or(IdentityError::Attribute("size"))?;
        Ok(Controller {
            bdf,
            namespace,
            nsid,
            sector_size,
            capacity,
            kind,
            serial,
            pci: row.identity.pci,
        })
    }

    fn listing(&self, mounts: &Mounts<'_>, listing: &Path) -> io::Result<Directory> {
        let shown = self.shown(mounts, listing)?;
        let path = CString::new(shown.as_os_str().as_bytes())?;
        Directory::open(libc::AT_FDCWD, &path)
    }

    pub(super) fn names_opened(path: &Path, opened: &libc::stat) -> bool {
        fs::metadata(path).is_ok_and(|now| (now.dev(), now.ino()) == (opened.st_dev, opened.st_ino))
    }

    /// `true` certifies that the kernel's listing of PCI functions,
    /// `bus/pci/devices` under `sys`, holds no entry named `bdf`: the
    /// function has left the host. `false` covers both a listed `bdf` and
    /// an inconclusive scan: a failed, covered or partial read of the
    /// listing leaves `bdf`'s status uncertain.
    ///
    /// A directory read can omit an entry that exists, so the answer is
    /// `true` only where a lookup of `bdf` in the opened listing, with
    /// `AT_SYMLINK_NOFOLLOW`, also fails with `NotFound`.
    ///
    /// A listing removed after its open reads as an empty one, so the
    /// answer is `true` only where, at the scan's end, the listing's path
    /// and `bus/pci/devices` relative to the held sysfs root both still
    /// name the opened directory by device and inode.
    pub(super) fn function_left(&self, bdf: &str) -> bool {
        if !canonical_bdf(bdf) {
            return false;
        }
        let devices = self.sys.join("bus/pci/devices");
        let Ok(text) = self.mount_table() else {
            return false;
        };
        let Ok(mounts) = Mounts::of(&text, self) else {
            return false;
        };
        let Ok(listing) = self.listing(&mounts, &devices) else {
            return false;
        };
        let Ok(at_open) = listing.status() else {
            return false;
        };
        let mut listed = false;
        let mut records = vec![0; RECORDS];
        let read = listing.rest(&mut records, |name| {
            listed |= name.to_bytes() == bdf.as_bytes();
        });
        if read.is_err() || listed {
            return false;
        }
        let Ok(name) = CString::new(bdf) else {
            return false;
        };
        let absent = (listing.entry_stat_of(&name))
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
        if !absent || !Self::names_opened(&devices, &at_open) {
            return false;
        }
        let Some(Ok(held)) = self.held_sysfs(&mounts, &devices) else {
            return false;
        };
        held.stat_of(c"bus/pci/devices")
            .is_ok_and(|now| (now.st_dev, now.st_ino) == (at_open.st_dev, at_open.st_ino))
    }

    /// The one controller of `listed`, the controller listing's entries in
    /// the order it yields them, whose `serial` attribute `identity` reads as
    /// `serial`, answered only after every entry was read. A caller passes
    /// every item the listing yields, a failed read included.
    ///
    /// # Errors
    ///
    /// Entry by entry, `Unverifiable("controllers")` for an item the
    /// listing's read fails to yield, `Attribute("serial")` for a controller
    /// whose serial is unreadable, and `Duplicate` at the second controller
    /// that holds the serial; `NotFound` when every entry was read and none
    /// holds it.
    pub(super) fn serial_match(
        listed: impl IntoIterator<Item = io::Result<PathBuf>>,
        serial: &str,
        identity: impl Fn(&Path) -> Option<String>,
    ) -> Result<PathBuf, IdentityError> {
        let mut matched = None;
        for entry in listed {
            let entry = entry.map_err(|_| IdentityError::Unverifiable("controllers"))?;
            // Every controller's serial must be readable to show the match unique.
            let found =
                identity(&entry.join("serial")).ok_or(IdentityError::Attribute("serial"))?;
            if found == serial && matched.replace(entry).is_some() {
                return Err(IdentityError::Duplicate);
            }
        }
        matched.ok_or(IdentityError::NotFound)
    }

    /// The serial that the controller of `namespace` states, where `function` is its PCI function, and
    /// `None` otherwise or where one of the two cannot be read. Both are read below one open directory of the
    /// controller, so a controller that takes the name behind the open supplies neither. The serial is the text of
    /// a regular file on the mount of that directory: a pipe at its name blocks no read, and a file mounted there
    /// supplies none.
    pub(super) fn serial_on(&self, namespace: &str, function: &HeldDirectory) -> Option<String> {
        let (name, _) = character_names(namespace)?;
        let entry = self.sys.join("class/nvme").join(name);
        let controller = HeldDirectory::duplicate(self.held(&entry).ok()?.as_fd()).ok()?;
        let device = controller.target_metadata(OsStr::new("device")).ok()?;
        let serial = controller
            .regular_placed(OsStr::new("serial"), false)
            .ok()?;
        let serial = Self::unpadded(Self::attribute_in(serial)?);
        function.is(&device).ok()?.then_some(serial)
    }

    /// The value the `serial` or `model` attribute file at `path` states:
    /// the file's text less the one newline the kernel prints after the
    /// fixed-width field and the trailing spaces that pad a shorter value to
    /// the field's width. Every other character is part of the value that
    /// resolution compares with the lookup serial or a row's model,
    /// leading whitespace and a tab or no-break space before the padding
    /// included. `None` for an unreadable file, one that is no
    /// [`regular`](Self::regular) file or bytes outside UTF-8. A caller reads
    /// every controller under its locks, so the open waits for no writer of a
    /// pipe.
    fn identity_field(path: &Path) -> Option<String> {
        let file = Self::regular(path).ok()?;
        #[cfg(test)]
        super::replay_control::act_ahead_of("identityField");
        Self::attribute_in(file).map(Self::unpadded)
    }

    fn unpadded(mut field: String) -> String {
        field.truncate(field.trim_end_matches(' ').len());
        field
    }

    /// Refuses a namespace that is the root or boot device or in any use:
    /// it or one of its partitions is mounted, swapped on, held by another
    /// block device, the backing file of a loop device, of a SCSI target
    /// file backstore or of a USB gadget mass-storage LUN, the device of an
    /// OCFS2 disk heartbeat region, exported by an
    /// enabled NVMe target namespace, by the RNBD server or to a guest by a
    /// Xen block backend, or open in any
    /// process, through a descriptor or as a file registered under
    /// the device's name with an io_uring instance some task holds as a
    /// descriptor, or a process holds open, or a ring holds registered, a
    /// character node that carries commands to it, or its controller is the one an enabled NVMe target
    /// passthrough forwards to; and refuses every namespace while the pNFS
    /// block layout client, whose devices the kernel does not list, is in
    /// use. A file backstore's path and an enabled NVMe target namespace's
    /// device path count by the node each resolves to under
    /// [`root`](Self::root), links followed, and a backstore's path by its
    /// text too. Either path may have been opened in another mount
    /// namespace, where the path can name the NVMe namespace, so a path that
    /// resolves here to no node, or to a node other than the namespace's or
    /// a partition's, answers `Unverifiable("targets")`. A mass-storage
    /// LUN's backing file path counts the same way and answers
    /// `Unverifiable("gadgets")`. On success
    /// it returns an
    /// exclusive claim on the whole namespace, which the kernel grants only
    /// while no partition is claimed and which blocks later mounts, swap and
    /// claims of it or any partition while it is held. The caller holds it
    /// up to the count ([`recount`](super::count::recount)), which closes it
    /// and takes the claim again, and holds that second claim across the
    /// unbind; between the two no claim stands.
    /// The returned descriptor is a block device whose device number is the
    /// one `sys/class/block/<namespace>/dev` names, whatever file the node
    /// path names after the check resolved it.
    ///
    /// The check makes at most [`UNUSED_TRIES`] tries and retries only
    /// after [`unused_try`](Self::unused_try) returns [`Try::Moved`] or
    /// [`Try::Listing`]. Each try starts at the mount table, takes fresh
    /// readings, and creates fresh watches. A grant requires, in one try,
    /// matching uevent counts from both loop readings and an answer from
    /// each process reading. When the last try returns [`Try::Moved`] or
    /// [`Try::Listing`], the check returns `Unverifiable` with that try's
    /// label. Before a retry that follows [`Try::Listing`], `check_unused`
    /// sleeps [`LISTING_PAUSE`] through `walk::slept`. If `walk::slept`
    /// returns an error, `check_unused` returns `Unverifiable` with the
    /// label of that try.
    ///
    /// # Errors
    ///
    /// `Unverifiable("mounts")` when the mount table, read first, is
    /// unreadable. Every entry under `proc` or `sys` named below is
    /// unreadable where a mount of that table covers (`Host::shown`) it,
    /// and so are the host's last task ID and its uptime, which the walk
    /// reads, and its count of the tasks it has entered in the process
    /// table, which the walk and each ring reading read
    /// (`"processes-covered"`).
    ///
    /// A reading of the processes that has no answer refuses under the
    /// label of its cause, and the list of labels is closed. Ahead of the
    /// first reading the check tests what the walk tests of its caller,
    /// `CAP_SYS_PTRACE` and the initial user namespace, and refuses a
    /// caller without them under the walk's label for that cause: the
    /// kernel refuses such a caller the descriptors of another user's
    /// process, which the first ring reading would meet as a failed read
    /// of its own. The check then
    /// reads the rings, then the descriptors, then the rings again, and
    /// refuses with the first reading that has no answer, so a failure
    /// that every reading meets prints a ring's label. With closing
    /// passes, each reading waits for a window in which the host starts no
    /// task through up to 300 windows, each one closing pass and the
    /// 100 ms behind it. The
    /// descriptor walk (`Host::opened_through`): `"processes-moving"`
    /// when the count of entered tasks moved across every window of its
    /// closing passes' budget; `"processes-listing"` when every listing its
    /// rounds allow found a process no earlier one listed, or followed a
    /// fall of the last task ID; `"processes-threads"` and
    /// `"processes-descriptors"` at its bounds on listing a process's
    /// threads and a table's descriptors again; `"processes-capability"`
    /// when the caller lacks `CAP_SYS_PTRACE` or runs outside the initial
    /// user namespace, or `proc` does not show either, its user namespace
    /// file or its `CapEff` line being unreadable or malformed, which the
    /// check tests ahead of its first ring reading and the walk again;
    /// `"processes-walker"` when a walker thread failed to
    /// start or panicked; `"processes-unread"` for any other failed or
    /// malformed read, among them an unreadable count of entered tasks and
    /// a process that a listing finds without a start tick under an ID an
    /// earlier one found without one, and for a wait behind a closing pass
    /// that the host refused or interrupted to the wait's bound. Each ring
    /// reading
    /// (`Host::registered_through`): `"rings-moving"` as the walk's;
    /// `"rings-listing"` when every listing a run's rounds allow found a
    /// process no earlier one listed; `"rings-threads"` when its
    /// bound on listing a process's threads holds no exact pair of
    /// listings; `"rings-reads"` when every read it allows of one ring's
    /// `fdinfo` showed no whole listing of the ring's registered files;
    /// `"rings-passes"` when every pass it allows over one task's table
    /// showed a sign of a moved ring; `"rings-unread"` for
    /// any other failed or malformed read, an unreadable descriptor table
    /// among them, for a slot of a ring's table that the kernel prints as
    /// a root, `/` or `/\040(deleted)` and no more, which shows no name to
    /// tell the namespace's node by, and for a failed wait as the walk's.
    /// `"processes-covered"` when the mount table names a mount at a
    /// process's directory or inside it, or one that covers the kernel's
    /// release, the host's last task ID, its uptime or its count of
    /// entered tasks, or when one of those entries cannot be resolved or
    /// `proc` cannot be placed in the mount table, so the check cannot
    /// tell.
    ///
    /// `Unverifiable` when the namespace's sysfs device number (`"dev"`)
    /// is missing or not `major:minor`, when the partition
    /// listing after the process walk holds a partition the listing before
    /// it lacks, or one whose node is not the node resolved before the walk
    /// (`"partitions"`), or when the namespace's
    /// partition or holder listing, the mount or swap table, the
    /// block device listing or a loop device's backing file (`"loops"`),
    /// the RNBD server's
    /// export listing, or one that changed across every pass (`"rnbd"`), an
    /// OCFS2 cluster or heartbeat region listing or a region's device entry,
    /// or a watch for changes to them, or a cluster changed under every pass
    /// over the regions (`"heartbeats"`), the Xen backend listing
    /// or a block backend's device number, or one not `major:minor`, or the
    /// host's uevent counter moves across every pass over the backends
    /// (`"xen-backends"`), the USB gadget
    /// listing or a mass-storage LUN's backing file, or a watch for changes
    /// to them, or a gadget changed under every pass over the LUNs
    /// (`"gadgets"`), the
    /// SCSI target's backstore listing or a file backstore's entry, or a
    /// watch for entries added to that listing, or an adapter or a backstore
    /// was added under every pass over it, the NVMe
    /// target's namespace listing or an enabled namespace's device path, or
    /// a watch for changes to them, or a subsystem changed under every pass
    /// over its namespaces, an NVMe target passthrough's entries or the
    /// controller an enabled one names (`"targets"`), the use count of a loaded pNFS block layout
    /// driver, or one above zero, or a built-in one, or the kernel's symbol
    /// table on a host without the module (`"layouts"`), the node of the namespace or
    /// a partition, or the claimed descriptor's metadata, is unreadable, or
    /// when the mount table lists configfs only at directories a later mount
    /// covers, so no directory shows its listings, or lists a mount strictly
    /// inside a configfs directory the check reads, or lists no configfs
    /// mount on a kernel whose `proc/filesystems` names configfs or cannot
    /// be read (`"configfs"`), or
    /// when a mount of another type, or any mount strictly below `sys`,
    /// covers (`Host::shown`) the Xen backend listing, the RNBD
    /// server's export listing or the block layout driver's use count under
    /// `sys` (`"xen-backends"`, `"rnbd"`, `"layouts"`), or a mount
    /// covers (`Host::shown`) the kernel's symbol table on a host
    /// without the module (`"layouts"`), or
    /// when a mass-storage LUN's backing file path ends with ` (deleted)` or
    /// resolves to no node or to a node other than the namespace's or a
    /// partition's, or a mount covers (`Host::shown`) the legacy
    /// gadget listing or a legacy LUN's `file` (`"gadgets"`), when a mount
    /// covers the block device listing or a loop device's backing file
    /// path ends with ` (deleted)` or
    /// resolves to no node or to one that cannot back a loop device, or the
    /// host's uevent counter is unreadable, moves across every pass over
    /// the loop devices or differs between the two readings of them in each
    /// of [`UNUSED_TRIES`] tries that found no device in use, or a mount
    /// covers (`Host::shown`) the
    /// backing file entry of a loop device that reports an absent backing
    /// file (`"loops"`), or when a file
    /// backstore's path or an enabled NVMe target namespace's device path
    /// resolves to no node or to a node other than the namespace's or a
    /// partition's (`"targets"`), or when, with no device found in use, a
    /// gadget LUN, a heartbeat region (`"heartbeats"`), an NVMe target
    /// namespace or passthrough or a file backstore changed, or its watch
    /// cannot be read, between the first reading of that use and the end of
    /// the second, where a use taken from a descriptor and handed back to
    /// one is in neither reading;
    /// `Unverifiable("dev")` when a block backend exports a device and a
    /// partition's sysfs device number is unreadable;
    /// `Unverifiable("devices")` when the namespace's character nodes
    /// cannot be identified;
    /// `InUse` naming the first device found in use, or the namespace when
    /// a character node is open or its claim is refused; `Substituted`
    /// naming the namespace when the claimed descriptor is not the block
    /// device sysfs names.
    ///
    /// # Panics
    ///
    /// With the panic of a thread that read the ring tables, the listed
    /// processes' start ticks or the kernel's symbol table for the check.
    pub fn check_unused(&self, namespace: &str) -> Result<File, IdentityError> {
        let pause = |span| slept(span).is_ok();
        self.check_unused_through(namespace, true, &RefCell::default(), &pause)
            .map(|(claim, _)| claim)
    }

    fn changes(&self) -> Result<Changes, IdentityError> {
        #[cfg(test)]
        if self.unwatched {
            return Ok(Changes::unwatched());
        }
        Changes::new().map_err(|error| IdentityError::InotifyInstance(error.raw_os_error()))
    }

    /// [`check_unused`](Self::check_unused) when `closing`. Otherwise the
    /// walk and both ring readings end with their rounds and make no
    /// closing pass, so the check can admit a namespace that only the copy
    /// of a table held whose task the host had yet to enter. A bind makes
    /// such a check early, to refuse before it changes anything, and the
    /// full check again before the controller leaves its kernel driver.
    ///
    /// Returns the claim with the path of the node it was opened at, so a
    /// caller that opens the node again names it without building the path
    /// a second time.
    ///
    /// Before a retry that follows [`Try::Listing`], the check calls
    /// `pause` with [`LISTING_PAUSE`]. `pause` returns `true` when that
    /// span passed. The check pushes the cause of each retry to `asked`
    /// before the retry starts.
    ///
    /// # Errors
    ///
    /// As [`check_unused`](Self::check_unused). When `pause` returns
    /// `false`, the check returns `Unverifiable` with the listing label
    /// and leaves `asked` unchanged.
    ///
    /// # Panics
    ///
    /// As [`check_unused`](Self::check_unused).
    pub(crate) fn check_unused_through(
        &self,
        namespace: &str,
        closing: bool,
        asked: &RefCell<Vec<&'static str>>,
        pause: &dyn Fn(Duration) -> bool,
    ) -> Result<(File, Box<Path>), IdentityError> {
        let mut tries = 1;
        loop {
            let (cause, listing) = match self.unused_try(namespace, closing)? {
                Try::Granted(claim, node) => return Ok((claim, node)),
                Try::Moved => ("loops", false),
                Try::Listing(label) => (label, true),
            };
            if tries == UNUSED_TRIES || (listing && !pause(LISTING_PAUSE)) {
                return Err(IdentityError::Unverifiable(cause));
            }
            tries += 1;
            asked.borrow_mut().push(cause);
            #[cfg(test)]
            super::replay_control::act_ahead_of("unusedAgain");
        }
    }

    /// `unused_try` checks for namespace use in one pass, from the mount
    /// table to the claim.
    ///
    /// It returns [`Try::Moved`] when no reading found a use and the two
    /// loop readings read different uevent counts. If a reading detects
    /// use, `unused_try` returns `InUse` regardless of the counter values.
    ///
    /// A process reading that returns [`Unanswered::Listing`] contributes
    /// an empty list. The try completes the remaining readings and returns
    /// [`Try::Listing`] if its use judgment finds no use and that reading
    /// matched no name and no node of the namespace. A match returns
    /// `InUse`. [`Try::Listing`] takes precedence over [`Try::Moved`].
    ///
    /// # Errors
    ///
    /// As [`check_unused`](Self::check_unused).
    ///
    /// # Panics
    ///
    /// As [`check_unused`](Self::check_unused).
    pub(super) fn unused_try(&self, namespace: &str, closing: bool) -> Result<Try, IdentityError> {
        let block = self.sys.join("block").join(namespace);
        let unreadable = |_| IdentityError::Unverifiable("mounts");
        let text = self.mount_table().map_err(unreadable)?;
        let mounts = Mounts::of(&text, self).map_err(unreadable)?;
        let shown = |entry: &Path| self.judged(&mounts, "dev", entry).ok().and_then(Self::read);
        let number = shown(&self.sys.join("class/block").join(namespace).join("dev"))
            .as_deref()
            .and_then(device_number)
            .ok_or(IdentityError::Unverifiable("dev"))?;
        let mut devices = vec![namespace.to_owned()];
        devices.extend(self.partitions(&mounts, &block, namespace)?);
        let nodes: Vec<Node> = devices
            .iter()
            .map(|device| Self::node(&self.dev.join(device)))
            .collect::<Option<_>>()
            .ok_or(IdentityError::Unverifiable("devices"))?;
        let configfs = self.configfs_reached(&mounts)?;
        let swaps = (self.judged(&mounts, "swaps", &self.proc.join("swaps")).ok())
            .and_then(Self::read)
            .ok_or(IdentityError::Unverifiable("swaps"))?;
        // A use handed between a descriptor and a loop device while the walk
        // runs is in one of the two loop readings: a loop device configured
        // before the walk read the descriptor's table is in the second, one
        // detached after a descriptor reopened the device is in the first.
        // One configured after the first reading and detached before the
        // second read it is in neither, and moves the uevent counter between
        // them.
        let (mut backing, settled) = self.loop_backing_files(&mounts)?;
        // The layout client's use count is read on both sides of the walk
        // too: a mount that takes the driver before the walk read a
        // descriptor's table is in the second reading, one that ended after
        // a descriptor reopened the device is in the first. The symbols of
        // the kernel's own image stay as they are while it runs, so the two
        // readings share one read of its symbol table, which the first
        // reading that finds no module starts and which runs beside the
        // readings that follow it.
        let symbols = self.proc.join("kallsyms");
        // A mount over the symbol table shows its own text, which can lack
        // the symbols of a driver the kernel's image holds.
        let uncovered = || match self.judged(&mounts, "layouts", &symbols) {
            Ok(_) => Ok(()),
            Err(_) => Err(IdentityError::Unverifiable("layouts")),
        };
        let image = ImageSymbols::of(symbols.clone());
        if !self.layout_module_idle(&mounts)? {
            uncovered()?;
            image.begin();
        }
        let checked = (|| -> Result<Try, IdentityError> {
            // A gadget LUN, an RNBD export, a heartbeat region, a Xen backend
            // and an NVMe target namespace or passthrough each hold the device
            // inside the kernel with no descriptor and no exclusive claim. A use
            // handed between a descriptor and one of them while the walk runs is
            // in one of the two readings of that use's listing: a use started
            // before the walk read the descriptor's table is in the second, one
            // stopped after a descriptor reopened the device is in the first.
            //
            // A use handed from a descriptor to one of them and back within
            // the check is in neither reading. Where the kernel reports the
            // change, the check refuses: one inotify instance serves every
            // configfs reading, each first reading keeps the watches of the
            // pass it settled on until its second reading has returned, a
            // listing that pass found absent must still be absent then, and
            // a device added to or removed from sysfs moves the uevent
            // counter between the two loop readings. A ring's registered
            // files, an RNBD session and a holder change with no such
            // report, so their two readings are the whole guard.
            let changes = self.changes()?;
            let (mut luns, lun_watch) = self.gadget_lun_files(&mounts, &configfs, &changes)?;
            let mut rnbd = self.rnbd_exports(&mounts)?;
            let (mut heartbeats, heartbeat_watch) = self.heartbeat_devices(&configfs, &changes)?;
            let mut xen = self.xen_block_backends(&mounts)?;
            let (mut exported, export_watch) = self.target_device_paths(&configfs, &changes)?;
            // The file backstore opens its path following links, so a backstore
            // over a link or another node of a device serves that device. A path
            // that resolves to no node, such as an unlinked node the backstore
            // still holds open, does not tell which device it serves; nor does
            // one that resolves to another file, since the backstore opened it
            // in its enabler's mount namespace.
            let backstores = || -> Result<(Vec<String>, Vec<Node>, Pass<'_>), IdentityError> {
                let (targets, watch) = self.target_backing_files(&configfs, &changes)?;
                let served = targets
                    .iter()
                    .map(|path| Self::node(&self.under_root(Path::new(path))))
                    .collect::<Option<_>>()
                    .ok_or(IdentityError::Unverifiable("targets"))?;
                Ok((targets, served, watch))
            };
            // A use handed between a descriptor and a file backstore while the
            // walk runs is in one of the two backstore readings: a backstore
            // enabled before the walk read the descriptor's table is in the
            // second, one removed after a descriptor reopened the device is in
            // the first.
            let (mut targets, mut served, backstore_watch) = backstores()?;
            // A use handed between a descriptor and a holding block device
            // while the walk runs is in one of the two holder readings: a
            // holder that claimed the device before the walk read the
            // descriptor's table is in the second, one that released it after a
            // descriptor opened the device is in the first.
            let holders = || -> Result<Vec<bool>, IdentityError> {
                devices
                    .iter()
                    .map(|device| {
                        let holders = if device == namespace {
                            block.join("holders")
                        } else {
                            block.join(device).join("holders")
                        };
                        let listed = self
                            .judged(&mounts, "holders", &holders)
                            .and_then(fs::read_dir);
                        match listed.map(|mut entries| entries.next()) {
                            Ok(None) => Ok(false),
                            Ok(Some(Ok(_))) => Ok(true),
                            Ok(Some(Err(_))) | Err(_) => {
                                Err(IdentityError::Unverifiable("holders"))
                            }
                        }
                    })
                    .collect()
            };
            let held_before = holders()?;
            let characters = self.character_nodes(namespace, &mounts)?;
            let (passed_through, passthrough_watch) =
                self.passed_through(namespace, &configfs, &changes)?;
            // The ring pass judges a count without slot lines by the
            // kernel's release, the walk judges the tasks it may have missed
            // by the host's last task ID and its uptime, and both judge them
            // by the host's count of the tasks it has entered in the process
            // table, so one of them that a mount covers is no evidence.
            let walked = ["sys/kernel/osrelease", "loadavg", "uptime", "stat"];
            if self.process_covered(&mounts)
                || (walked.iter()).any(|read| {
                    self.judged(&mounts, COVERED, &self.proc.join(read))
                        .is_err()
                })
            {
                return Err(IdentityError::Unverifiable(COVERED));
            }
            // The kernel refuses a caller without `CAP_SYS_PTRACE` the
            // descriptors of another user's process, and a ring reading
            // meets that refusal as a failed read of its own. The walk's
            // test of its caller therefore stands ahead of the first ring
            // reading too, so such a caller reads the capability's label.
            if !traces_every_process(&self.proc) {
                return Err(IdentityError::Unverifiable(walk_label(
                    Unanswered::Capability,
                )));
            }
            // A use handed between a descriptor and a ring's registered-file
            // table while the walk runs is in one of the two ring readings: a
            // file registered before the walk read the descriptor's table is in
            // the second, one a ring held until a descriptor was installed on it
            // is in the first.
            let characters_named = character_names(namespace);
            let unsettled = Cell::new(None);
            // A reading that ends on a listing returns none of its matches,
            // so each match is kept here as well.
            let matched = AtomicBool::new(false);
            let kept = |found: bool| {
                if found {
                    matched.store(true, Ordering::Relaxed);
                }
                found
            };
            // The release stands for the kernel's life: one read of it
            // serves both ring readings.
            let release = Release::read(self);
            let rings = || {
                let read = self.registered_through(
                    release,
                    |name| {
                        kept(
                            devices.iter().any(|device| device == name)
                                || (characters_named.as_ref()).is_some_and(
                                    |(controller, generic)| controller == name || generic == name,
                                ),
                        )
                    },
                    closing,
                );
                listed(read, ring_label, &unsettled)
            };
            let mut registered = rings()?;
            let open = self.opened_through(
                |node| kept(nodes.contains(&node) || characters.contains(&node)),
                closing,
            );
            let open = listed(open, walk_label, &unsettled)?;
            registered.extend(rings()?);
            image.settle()?;
            if !self.layout_module_idle(&mounts)? {
                uncovered()?;
                image.lists_no_driver()?;
            }
            let (later, later_served, _) = backstores()?;
            targets.extend(later);
            served.extend(later_served);
            luns.extend(self.gadget_lun_files(&mounts, &configfs, &changes)?.0);
            rnbd.extend(self.rnbd_exports(&mounts)?);
            heartbeats.extend(self.heartbeat_devices(&configfs, &changes)?.0);
            xen.extend(self.xen_block_backends(&mounts)?);
            exported.extend(self.target_device_paths(&configfs, &changes)?.0);
            let passed_through =
                passed_through || self.passed_through(namespace, &configfs, &changes)?.0;
            // The second loop reading follows every second configfs
            // reading, so the uevent counter spans them all: a module that
            // registered a configfs listing and was unloaded again between
            // a use's two readings sent its uevents inside the span.
            #[cfg(test)]
            super::replay_control::act_ahead_of("secondLoops");
            let (later, resettled) = self.loop_backing_files(&mounts)?;
            backing.extend(later);
            let held_after = holders()?;
            let held = held_before.iter().zip(&held_after);
            for ((device, node), (&before, &after)) in devices.iter().zip(&nodes).zip(held) {
                // The kernel names mount and swap sources by their `/dev` path.
                let source = format!("/dev/{device}");
                let named = |line: &str| line.split_whitespace().next() == Some(source.as_str());
                let held = before || after;
                // A backend names its device by number alone, so each device's
                // sysfs number is read only when some backend exports one.
                let xen_exported = !xen.is_empty() && {
                    let own = if device == namespace {
                        Some(number)
                    } else {
                        shown(&self.sys.join("class/block").join(device).join("dev"))
                            .as_deref()
                            .and_then(device_number)
                    };
                    xen.contains(&own.ok_or(IdentityError::Unverifiable("dev"))?)
                };
                if held
                    || xen_exported
                    || open.contains(node)
                    || luns.contains(node)
                    || rnbd.iter().any(|name| *name == **device)
                    || mounts.table.iter().any(|mount| mount.source == source)
                    || swaps.lines().any(named)
                    || heartbeats.contains(device)
                    || backing
                        .iter()
                        .any(|(path, backed)| *path == source || backed == node)
                    || targets.contains(&source)
                    || exported.contains(node)
                    || served.contains(node)
                    || registered.contains(device)
                {
                    return Err(IdentityError::InUse(device.clone()));
                }
            }
            if served
                .iter()
                .chain(&exported)
                .any(|node| !nodes.contains(node))
            {
                return Err(IdentityError::Unverifiable("targets"));
            }
            // A LUN opened its backing file in the mount namespace of the
            // process that wrote `file`, where the path it prints can name
            // the namespace, so a LUN over any other node here does not tell
            // which device it serves.
            if luns.iter().any(|node| !nodes.contains(node)) {
                return Err(IdentityError::Unverifiable("gadgets"));
            }
            if passed_through {
                return Err(IdentityError::InUse(namespace.to_owned()));
            }
            // An open character node takes no claim on the block device, so the
            // exclusive open below is granted beside it, and no count of open
            // files stands behind the two character nodes. A ring that holds
            // one registered is matched by the last component of the text the
            // kernel prints for its slot, as the ring pass states. A node
            // bound over a file of another name and opened there prints the
            // node's name through Linux 6.13, where it fits the kernel's
            // buffer, and matches; from Linux 6.14 it prints that file's
            // path while the mount stays attached, and does not match.
            let ringed = characters_named.is_some_and(|(controller, generic)| {
                registered.contains(&controller) || registered.contains(&generic)
            });
            if ringed || characters.iter().any(|node| open.contains(node)) {
                return Err(IdentityError::InUse(namespace.to_owned()));
            }
            if let Some(label) = unsettled.get() {
                // The next try can miss this use: a ring that its process
                // closes and keeps registered or mapped has no entry under
                // `proc`.
                if matched.load(Ordering::Relaxed) {
                    return Err(IdentityError::InUse(namespace.to_owned()));
                }
                return Ok(Try::Listing(label));
            }
            // A uevent between the two loop readings can report a loop
            // device configured after the first and detached before the
            // second.
            if resettled != settled {
                return Ok(Try::Moved);
            }
            // A change a first reading's watch reports was made after that
            // reading and before the second one of the same use returned,
            // where a use taken and given back is in neither.
            let handed = [
                ("targets", &backstore_watch),
                ("gadgets", &lun_watch),
                ("heartbeats", &heartbeat_watch),
                ("targets", &export_watch),
                ("targets", &passthrough_watch),
            ];
            for (use_, watch) in handed {
                if !watch.still().unwrap_or(false) {
                    return Err(IdentityError::Unverifiable(use_));
                }
            }
            self.configfs_kept(&mounts, &configfs)?;
            // The walk matched only the nodes resolved before it. A process that
            // moved its use to a partition added since then, under a new name or
            // under a listed name after that partition was deleted, held a
            // descriptor the walk could not match. So a partition the first
            // listing lacks, or one whose node is no longer the node resolved
            // then, leaves the check without an answer.
            for partition in self.partitions(&mounts, &block, namespace)? {
                let listed = devices
                    .iter()
                    .position(|device| *device == partition)
                    .map(|at| nodes[at]);
                if listed.is_none() || Self::node(&self.dev.join(&partition)) != listed {
                    return Err(IdentityError::Unverifiable("partitions"));
                }
            }
            // On a block device the kernel refuses an exclusive open of the whole
            // disk while any mount namespace mounts, swaps on or claims it or any
            // of its partitions.
            // `O_NONBLOCK` keeps a FIFO substituted at the node path from
            // blocking the open; the descriptor check below refuses it.
            // The capacity is the path's own length where `dev` ends in no
            // separator, so the path takes one request of the heap and its
            // boxing none, where `Path::join` made two.
            let mut node = PathBuf::with_capacity(self.dev.as_os_str().len() + 1 + namespace.len());
            node.push(&self.dev);
            node.push(namespace);
            let claim = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_EXCL | libc::O_NONBLOCK)
                .open(&node)
                .map_err(|_| IdentityError::InUse(namespace.to_owned()))?;
            let opened = claim
                .metadata()
                .map_err(|_| IdentityError::Unverifiable("devices"))?;
            // The descriptor alone decides, because the node path can name
            // another file between resolution and the open.
            let claimed = block_device(&opened, number);
            // `devices` starts with the namespace, so `nodes[0]` is its node.
            #[cfg(test)]
            let claimed = claimed || self.fixture_claim(&opened, nodes[0], number);
            if !claimed {
                return Err(IdentityError::Substituted(namespace.to_owned()));
            }
            Ok(Try::Granted(claim, node.into_boxed_path()))
        })();
        // A step between the two layout readings that refused did so after
        // the first reading, so the first reading's refusal comes first.
        image.settle()?;
        checked
    }

    /// The partitions sysfs lists under `block`, the directory of
    /// `namespace`.
    ///
    /// # Errors
    ///
    /// `Unverifiable("partitions")` when the directory is unreadable or a
    /// mount of `mounts` [covers](Self::shown) it.
    fn partitions(
        &self,
        mounts: &Mounts<'_>,
        block: &Path,
        namespace: &str,
    ) -> Result<Vec<String>, IdentityError> {
        let entries: Vec<_> = (self.judged(mounts, "partitions", block))
            .and_then(fs::read_dir)
            .and_then(|entries| entries.map(|entry| Ok(entry?.file_name())).collect())
            .map_err(|_| IdentityError::Unverifiable("partitions"))?;
        Ok(entries
            .into_iter()
            .filter_map(|entry| entry.into_string().ok())
            .filter(|entry| entry.starts_with(namespace) && entry != namespace)
            .collect())
    }

    /// The device number of every Xen block backend that exports one to a
    /// guest. The backend opens its device by number inside the kernel
    /// without an exclusive claim, so the device gains no holder, no mount
    /// or swap line and no descriptor in any process. Sysfs lists each
    /// backend in `bus/xen-backend/devices`, a block backend as
    /// `vbd-<domain>-<handle>`, whose `physical_device` prints the number in
    /// hexadecimal as `major:minor`, `0:0` until the backend is given a
    /// device. A host that is no Xen backend domain has no such listing and
    /// exports nothing.
    ///
    /// The backends are read one after another, so an export moved from a
    /// backend not yet read to one already read is in no single pass. A
    /// backend keeps the device it was given until the kernel removes the
    /// backend, and the kernel sends a uevent when it removes one, so a pass
    /// is returned only when the host's uevent counter reads the same before
    /// and after it ([`still_pass`](Self::still_pass)): every backend that
    /// exported a device when such a pass began was listed and read in it.
    ///
    /// # Errors
    ///
    /// `Unverifiable("xen-backends")` when the uevent counter is unreadable
    /// or not a number or moved across every pass, or as
    /// [`xen_backend_pass`](Self::xen_backend_pass) refuses.
    fn xen_block_backends(&self, mounts: &Mounts<'_>) -> Result<Vec<(u32, u32)>, IdentityError> {
        self.still_pass(mounts, "xen-backends", || self.xen_backend_pass(mounts))
            .map(|(exports, _)| exports)
    }

    /// One pass over the Xen block backends: the backend listing read once
    /// and each listed block backend's device number read in listing order.
    ///
    /// # Errors
    ///
    /// `Unverifiable("xen-backends")` when another mount of `mounts`
    /// [covers](Self::shown) the listing or a block backend's
    /// `physical_device`, when the listing exists and is unreadable, or a
    /// block backend's `physical_device` is unreadable or not hexadecimal
    /// `major:minor`.
    fn xen_backend_pass(&self, mounts: &Mounts<'_>) -> Result<Vec<(u32, u32)>, IdentityError> {
        let unverifiable = || IdentityError::Unverifiable("xen-backends");
        let listing = self.sys.join("bus/xen-backend/devices");
        let entries = match self
            .judged(mounts, "xen-backends", &listing)
            .and_then(fs::read_dir)
        {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err(unverifiable()),
        };
        let mut exported = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|_| unverifiable())?;
            if !entry.file_name().to_string_lossy().starts_with("vbd-") {
                continue;
            }
            let device = entry.path().join("physical_device");
            let text = (self.judged(mounts, "xen-backends", &device).ok())
                .and_then(Self::read)
                .ok_or_else(unverifiable)?;
            let (major, minor) = text.trim().split_once(':').ok_or_else(unverifiable)?;
            let parse = |field: &str| u32::from_str_radix(field, 16).map_err(|_| unverifiable());
            let number = (parse(major)?, parse(minor)?);
            if number != (0, 0) {
                exported.push(number);
            }
        }
        Ok(exported)
    }

    /// The backing file of every configured loop device, by the path the
    /// kernel names and by the node that path resolves to under
    /// [`root`](Self::root). The loop driver keeps its backing file open
    /// inside the kernel, so a backing device gains no holder, no exclusive
    /// claim and no descriptor in any process, and a mount or swap area on
    /// the loop device names the loop device. The kernel names the backing
    /// file in `sys/block/loop<n>/loop/backing_file`, present only while the
    /// loop device is configured, by the path it was configured with, which
    /// can be a bind mount of a device node or a second node of the device.
    /// The entry is that path and one newline, so a newline before the last
    /// belongs to the path.
    /// A path that resolves to no node, such as one in another mount
    /// namespace, does not tell which device the loop device serves, so it
    /// refuses. The kernel names an unlinked backing file by its path with a
    /// ` (deleted)` suffix, the same text it prints for a linked file of that
    /// literal name, so a path with that suffix refuses too: the file found
    /// there may not be the one the loop device serves. So does a path that
    /// resolves to anything but a regular file or a block device, such as the
    /// `/` the kernel names a backing file by when the file is the root of a
    /// mount this process cannot reach: the loop driver takes no other file,
    /// so the path is not the backing file.
    /// A path on a mount in another mount namespace is that namespace's path,
    /// which can name a different file here, so the node it resolves to must
    /// also be the node the kernel records for the loop device, read by
    /// [`loop_record`](Self::loop_record); otherwise it refuses.
    ///
    /// The devices are read one after another, so a backing file moved from
    /// a device not yet read to one already read is in no single pass. The
    /// kernel sends a uevent when it configures or detaches a loop device,
    /// and `sys/kernel/uevent_seqnum` counts every uevent sent on the host,
    /// so a pass is returned only when the counter reads the same before and
    /// after it ([`still_pass`](Self::still_pass)), with the value it read.
    /// Two readings that return the same value span no uevent, so no loop
    /// device was configured or detached between them.
    ///
    /// # Errors
    ///
    /// `Unverifiable("loops")` when the uevent counter is unreadable or not a
    /// number, when it moved across every pass, or as
    /// [`loop_pass`](Self::loop_pass) refuses.
    fn loop_backing_files(
        &self,
        mounts: &Mounts<'_>,
    ) -> Result<(Vec<(String, Node)>, u64), IdentityError> {
        self.still_pass(mounts, "loops", || self.loop_pass(mounts))
    }

    /// What `pass` reads while no uevent is sent on the host:
    /// `sys/kernel/uevent_seqnum` counts every uevent sent, and a pass is
    /// returned only when the counter reads the same before and after it,
    /// with the value the counter read. A pass the counter moved across is
    /// read again, at most [`UEVENT_PASSES`] in all.
    ///
    /// # Errors
    ///
    /// `Unverifiable(what)` when the uevent counter is unreadable, under a
    /// mount of `mounts` that [covers](Self::shown) it, not a number or
    /// moved across every pass, or as `pass` refuses.
    fn still_pass<T>(
        &self,
        mounts: &Mounts<'_>,
        what: &'static str,
        pass: impl Fn() -> Result<T, IdentityError>,
    ) -> Result<(T, u64), IdentityError> {
        let counter = self.sys.join("kernel/uevent_seqnum");
        let sequence = || {
            (self.judged(mounts, what, &counter).ok())
                .and_then(Self::read)
                .and_then(|text| text.parse::<u64>().ok())
                .ok_or(IdentityError::Unverifiable(what))
        };
        let mut before = sequence()?;
        for _pass in 0..UEVENT_PASSES {
            let read = pass()?;
            let after = sequence()?;
            if after == before {
                return Ok((read, after));
            }
            before = after;
        }
        Err(IdentityError::Unverifiable(what))
    }

    /// One pass over the loop devices: the block device listing read once
    /// and each listed loop device's backing file read in listing order.
    ///
    /// # Errors
    ///
    /// `Unverifiable("loops")` when another mount of `mounts`
    /// [covers](Self::shown) the block device listing, which then
    /// shows the covering mount's entries in place of the kernel's loop
    /// devices, when the listing is unreadable,
    /// a loop device's backing file entry exists and is unreadable, its path
    /// ends with ` (deleted)` or resolves to no node or to one that cannot
    /// back a loop device, the loop device's record is unreadable or names
    /// another node, or a loop device has no backing file entry and another
    /// mount of `mounts` [covers](Self::shown) where the entry would
    /// be: under a covering mount the entry is absent while the kernel keeps
    /// the loop device configured. The block device listing names a loop
    /// device by a link into `sys/devices`, which
    /// [`sysfs_covered`](Self::sysfs_covered) follows to the directory the
    /// mount table names.
    fn loop_pass(&self, mounts: &Mounts<'_>) -> Result<Vec<(String, Node)>, IdentityError> {
        let unverifiable = |_| IdentityError::Unverifiable("loops");
        let listing = self.sys.join("block");
        let mut backing = Vec::new();
        let devices = (self.judged(mounts, "loops", &listing))
            .and_then(fs::read_dir)
            .map_err(unverifiable)?;
        for entry in devices {
            let entry = entry.map_err(unverifiable)?;
            if !entry.file_name().to_string_lossy().starts_with("loop") {
                continue;
            }
            let file = entry.path().join("loop/backing_file");
            // A cover is no absence: under one the entry can be missing
            // while the kernel keeps the loop device configured.
            match self
                .judged(mounts, "loops", &file)
                .and_then(fs::read_to_string)
            {
                Ok(path) => {
                    // Only the last newline is the kernel's; one before it is the path's.
                    let path = path.strip_suffix('\n').unwrap_or(&path).to_owned();
                    if path.ends_with(" (deleted)") {
                        return Err(IdentityError::Unverifiable("loops"));
                    }
                    let resolved = self.under_root(Path::new(&path));
                    // The loop driver takes a regular file or a block device and nothing else.
                    let backs = fs::metadata(&resolved).is_ok_and(|found| {
                        found.file_type().is_file() || found.file_type().is_block_device()
                    });
                    let node = Self::node(&resolved)
                        .filter(|_| backs)
                        .ok_or(IdentityError::Unverifiable("loops"))?;
                    if self.loop_record(mounts, &entry.file_name()) != Some(node) {
                        return Err(IdentityError::Unverifiable("loops"));
                    }
                    backing.push((path, node));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(unverifiable(error)),
            }
        }
        Ok(backing)
    }

    /// The backing path of every SCSI target file backstore. The file
    /// backstore opens its backing path as a file inside the kernel, so a
    /// backing device gains no holder, no exclusive claim and no descriptor in
    /// any process. Configfs lists each backstore as
    /// `target/core/fileio_<n>/<name>` under each directory
    /// [`configfs_dirs`](Self::configfs_dirs) names for `mounts`, whose
    /// `udev_path` holds the path its creator recorded and whose `info` holds
    /// the path the kernel opens, between `File: ` and the last `  Size: ` on
    /// its line, so a path that holds spaces is read whole. Both are
    /// returned, for a backstore not yet enabled too. A directory without the
    /// target's listing has no backstore.
    ///
    /// The adapters are read one after another, so a file whose backstore is
    /// replaced by one made under an adapter already read is in no single
    /// pass. An adapter or a backstore appears only by an entry made in its
    /// parent, so each pass watches `target/core` and every file adapter for
    /// such an entry, from before it lists them, and a pass is returned only
    /// when it ends with none reported. A pass an entry was reported in is
    /// read again, at most [`BACKSTORE_PASSES`] in all. The paths come with
    /// the pass they were read in, which answers for entries made after it.
    ///
    /// # Errors
    ///
    /// `Unverifiable("targets")` when the reports of `changes` cannot be read,
    /// when the kernel does not tell whether a directory a pass found absent
    /// is absent now, when an entry was reported in every pass, or as
    /// [`target_backing_pass`](Self::target_backing_pass) refuses.
    fn target_backing_files<'a>(
        &self,
        dirs: &[Pinned],
        changes: &'a Changes,
    ) -> Result<(Vec<String>, Pass<'a>), IdentityError> {
        let unverifiable = |_| IdentityError::Unverifiable("targets");
        for _pass in 0..BACKSTORE_PASSES {
            let pass = changes.pass().map_err(unverifiable)?;
            let backing = self.target_backing_pass(dirs, &pass)?;
            if pass.still().map_err(unverifiable)? {
                return Ok((backing, pass));
            }
        }
        Err(IdentityError::Unverifiable("targets"))
    }

    /// One pass over the file backstores: each `target/core` listing read
    /// once and its file adapters in listing order, each listing after
    /// `changes` began to watch its directory.
    ///
    /// # Errors
    ///
    /// `Unverifiable("targets")` when a listing is unreadable or
    /// cannot be watched, or a file backstore's `udev_path` or `info` exists
    /// and is unreadable.
    fn target_backing_pass(
        &self,
        dirs: &[Pinned],
        changes: &Pass<'_>,
    ) -> Result<Vec<String>, IdentityError> {
        let unverifiable = |_| IdentityError::Unverifiable("targets");
        let mut backing = Vec::new();
        for configfs in dirs {
            let core = configfs.join("target/core");
            let adapters = match changes.watch(&core).and_then(|()| fs::read_dir(&core)) {
                Ok(adapters) => adapters,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(unverifiable(error)),
            };
            backing.extend(Self::file_backstores(adapters, changes)?);
        }
        Ok(backing)
    }

    /// The `udev_path` and `info` paths of every file backstore in one
    /// `target/core` listing, as [`target_backing_files`](Self::target_backing_files)
    /// describes, each file adapter listed after `changes` began to watch it.
    ///
    /// # Errors
    ///
    /// `Unverifiable("targets")` as for
    /// [`target_backing_pass`](Self::target_backing_pass).
    fn file_backstores(
        adapters: fs::ReadDir,
        changes: &Pass<'_>,
    ) -> Result<Vec<String>, IdentityError> {
        let unverifiable = |_| IdentityError::Unverifiable("targets");
        let mut backing = Vec::new();
        for adapter in adapters {
            let adapter = adapter.map_err(unverifiable)?;
            let file_adapter = adapter.file_name().to_string_lossy().starts_with("fileio_");
            if !file_adapter || !adapter.file_type().map_err(unverifiable)?.is_dir() {
                continue;
            }
            changes.watch(&adapter.path()).map_err(unverifiable)?;
            for backstore in fs::read_dir(adapter.path()).map_err(unverifiable)? {
                let backstore = backstore.map_err(unverifiable)?;
                if !backstore.file_type().map_err(unverifiable)?.is_dir() {
                    continue;
                }
                for attribute in ["udev_path", "info"] {
                    let text = match fs::read_to_string(backstore.path().join(attribute)) {
                        Ok(text) => text,
                        Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                        Err(error) => return Err(unverifiable(error)),
                    };
                    let path = if attribute == "info" {
                        // The path can hold spaces and no newline, and nothing the kernel prints after
                        // it on the line holds the field's opening words, so their last occurrence ends it.
                        text.split_once("File: ").map(|(_, rest)| {
                            let line = rest.lines().next().unwrap_or(rest);
                            line.rsplit_once("  Size: ").map_or(line, |(path, _)| path)
                        })
                    } else {
                        Some(text.as_str())
                    };
                    backing.extend(path.map(|path| path.trim_end_matches('\n').to_owned()));
                }
            }
        }
        Ok(backing)
    }

    /// The node of the backing file of every USB gadget mass-storage LUN
    /// that has one. The function opens a LUN's backing file inside the
    /// kernel without an exclusive claim, for the USB host to read and
    /// write, so a backing device gains no holder, no mount or swap line and
    /// no descriptor in any process. Configfs lists each LUN under
    /// `kernel/config/usb_gadget/<gadget>/functions/mass_storage.<name>/<lun>`
    /// in sysfs, where `<lun>` is `lun.0` or any directory the administrator
    /// made, which the function takes under any `<name>.<number>` name. A
    /// legacy gadget module has no configfs entry and registers
    /// each LUN as a device under the gadget device of its USB device
    /// controller, `class/udc/<controller>/device/gadget.<n>/lun<n>`, with
    /// the gadget device named `gadget` on kernels before 5.19. In both
    /// listings a LUN's `file` is empty while the LUN has no backing file and
    /// otherwise prints the open file's path and one newline. The path can
    /// be any node of the device and is resolved under [`root`](Self::root).
    /// The kernel prints an unlinked backing file by its path with a
    /// ` (deleted)` suffix, the same text it prints for a linked file of that
    /// literal name, so a path with that suffix refuses: the file found
    /// there may not be the one the LUN serves.
    /// Configfs mounts at any directory, so the configfs listing is read
    /// under each directory [`configfs_dirs`](Self::configfs_dirs) names for
    /// `mounts`, the mount table. A host with no gadget support has neither
    /// listing and backs nothing.
    ///
    /// The LUNs are read one after another, so a backing file moved from a
    /// LUN not yet read to one already read is in no single pass. A LUN
    /// gains a backing file only by a write to its `file`, and a LUN, a
    /// function or a gadget appears only by an entry made in its parent, so
    /// each pass watches every directory it lists and every LUN it reads for
    /// such a change, from before it reads them, and a pass is returned only
    /// when it ends with none reported. A pass a change was reported in is
    /// read again, at most [`LUN_PASSES`] in all. The nodes come with the
    /// pass they were read in, which answers for changes made after it.
    ///
    /// # Errors
    ///
    /// `Unverifiable("gadgets")` when the reports of `changes` cannot be read,
    /// when the kernel does not tell whether a directory a pass found absent
    /// is absent now, when a change was reported in every pass, or as
    /// [`gadget_lun_pass`](Self::gadget_lun_pass) refuses.
    fn gadget_lun_files<'a>(
        &self,
        mounts: &Mounts<'_>,
        dirs: &[Pinned],
        changes: &'a Changes,
    ) -> Result<(Vec<Node>, Pass<'a>), IdentityError> {
        let unverifiable = |_| IdentityError::Unverifiable("gadgets");
        for _pass in 0..LUN_PASSES {
            let pass = changes.pass().map_err(unverifiable)?;
            let backing = self.gadget_lun_pass(mounts, dirs, &pass)?;
            if pass.still().map_err(unverifiable)? {
                return Ok((backing, pass));
            }
        }
        Err(IdentityError::Unverifiable("gadgets"))
    }

    /// One pass over the USB gadget LUNs: each listing read once and each
    /// LUN's `file` read in listing order, each after `changes` began to
    /// watch its directory.
    ///
    /// # Errors
    ///
    /// `Unverifiable("gadgets")` when a `configfs` mount's directory field
    /// contains a malformed escape, when another mount of
    /// `mounts` [covers](Self::shown) `class/udc`, a controller's
    /// device, a gadget device under it or a legacy LUN's `file`, which
    /// then shows the covering mount's entries or text in place of the
    /// kernel's, when a gadget,
    /// function, controller or LUN listing that exists or a LUN's `file` is
    /// unreadable or cannot be watched, or when a LUN's backing file path
    /// ends with ` (deleted)` or resolves to no node, so the device it backs
    /// is unknown.
    fn gadget_lun_pass(
        &self,
        mounts: &Mounts<'_>,
        dirs: &[Pinned],
        changes: &Pass<'_>,
    ) -> Result<Vec<Node>, IdentityError> {
        let unverifiable = || IdentityError::Unverifiable("gadgets");
        let listing = |path: PathBuf| {
            let entries = changes.watch(&path).and_then(|()| fs::read_dir(path));
            match entries {
                Ok(entries) => entries
                    .map(|entry| Ok(entry?.path()))
                    .collect::<io::Result<Vec<_>>>()
                    .map_err(|_| unverifiable()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
                Err(_) => Err(unverifiable()),
            }
        };
        let named = |path: &Path, prefix: &str| {
            (path.file_name()).is_some_and(|name| name.to_string_lossy().starts_with(prefix))
        };
        let mut luns = Vec::new();
        for configfs in dirs {
            for gadget in listing(configfs.join("usb_gadget"))? {
                let functions = listing(gadget.join("functions"))?;
                for function in functions.iter().filter(|path| named(path, "mass_storage.")) {
                    // The function makes a LUN for any directory named `<name>.<number>`, so
                    // every directory is one; its other entries are attribute files.
                    for lun in listing(function.clone())? {
                        if fs::metadata(&lun).map_err(|_| unverifiable())?.is_dir() {
                            luns.push(lun);
                        }
                    }
                }
            }
        }
        // A mount at or above a directory shows its own entries there, and
        // one at a LUN's `file` its own text, so each legacy listing and
        // each legacy LUN's `file` is read only where no mount covers it.
        let uncovered = |path: PathBuf| match self.judged(mounts, "gadgets", &path) {
            Ok(_) => Ok(path),
            Err(_) => Err(unverifiable()),
        };
        for controller in listing(uncovered(self.sys.join("class/udc"))?)? {
            let devices = listing(uncovered(controller.join("device"))?)?;
            for gadget in devices.iter().filter(|path| named(path, "gadget")) {
                for lun in listing(uncovered(gadget.clone())?)? {
                    if named(&lun, "lun") {
                        uncovered(lun.join("file"))?;
                        luns.push(lun);
                    }
                }
            }
        }
        let mut backing = Vec::new();
        for lun in luns {
            changes.watch(&lun).map_err(|_| unverifiable())?;
            let file = fs::read_to_string(lun.join("file")).map_err(|_| unverifiable())?;
            // Only the last newline is the kernel's; one before it is the path's.
            let file = file.strip_suffix('\n').unwrap_or(&file);
            if file.is_empty() {
                continue;
            }
            if file.ends_with(" (deleted)") {
                return Err(unverifiable());
            }
            let node = Self::node(&self.under_root(Path::new(file)));
            backing.push(node.ok_or_else(unverifiable)?);
        }
        Ok(backing)
    }

    /// The node of every enabled namespace of the kernel's NVMe target, which
    /// its `device_path` resolves to under [`root`](Self::root).
    /// The target opens an enabled namespace's device inside the kernel with
    /// no holder and no exclusive claim, so the device gains no holder entry,
    /// no descriptor in any process and no mount or swap line. Configfs lists
    /// each namespace under `kernel/config/nvmet/subsystems/<nqn>/namespaces/<nsid>`
    /// in sysfs, with its `enable` flag and `device_path`. The listing is read
    /// under each directory [`configfs_dirs`](Self::configfs_dirs) names for
    /// `mounts`. The kernel opens the path its creator wrote, following
    /// links, so the path can be a `/dev/disk/by-id` link or another node of
    /// the device. [`check_unused`](Self::check_unused) refuses as
    /// unverifiable any returned node other than the namespace's or a
    /// partition's, since the writer may have resolved the path in another
    /// mount namespace. A
    /// directory with no such listing exports nothing.
    ///
    /// The namespaces are read one after another, so an export moved from a
    /// namespace not yet read to one already read is in no single pass. A
    /// namespace exports a device only after writes to its `enable` and
    /// `device_path`, and a namespace or a subsystem appears only by an entry
    /// made in its parent, so each pass watches every directory it lists and
    /// every namespace it reads for such a change, from before it reads them,
    /// and a pass is returned only when it ends with none reported. A pass a
    /// change was reported in is read again, at most [`TARGET_PASSES`] in
    /// all. The nodes come with the pass they were read in, which answers
    /// for changes made after it.
    ///
    /// # Errors
    ///
    /// `Unverifiable("targets")` when the reports of `changes` cannot be read,
    /// when the kernel does not tell whether a directory a pass found absent
    /// is absent now, when a change was reported in every pass, or as
    /// [`target_pass`](Self::target_pass) refuses.
    fn target_device_paths<'a>(
        &self,
        dirs: &[Pinned],
        changes: &'a Changes,
    ) -> Result<(Vec<Node>, Pass<'a>), IdentityError> {
        let unverifiable = |_| IdentityError::Unverifiable("targets");
        for _pass in 0..TARGET_PASSES {
            let pass = changes.pass().map_err(unverifiable)?;
            let exported = self.target_pass(dirs, &pass)?;
            if pass.still().map_err(unverifiable)? {
                return Ok((exported, pass));
            }
        }
        Err(IdentityError::Unverifiable("targets"))
    }

    /// One pass over the NVMe target namespaces: each listing read once and
    /// each namespace's `enable`, and an enabled one's `device_path`, read in
    /// listing order, each after `changes` began to watch its directory.
    ///
    /// # Errors
    ///
    /// `Unverifiable("targets")` when a `configfs` mount's directory field
    /// contains a malformed escape, a subsystem or namespace
    /// listing that exists is unreadable or cannot be watched, an existing
    /// namespace cannot be watched or its `enable` or an enabled namespace's
    /// `device_path` is unreadable, or an enabled namespace's `device_path`
    /// resolves to no node.
    fn target_pass(&self, at: &[Pinned], changes: &Pass<'_>) -> Result<Vec<Node>, IdentityError> {
        let unverifiable = |_| IdentityError::Unverifiable("targets");
        let listing = |path: &Path| match changes.watch(path).and_then(|()| fs::read_dir(path)) {
            Ok(entries) => entries
                .map(|entry| Ok(entry?.path()))
                .collect::<io::Result<Vec<_>>>()
                .map_err(unverifiable),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(unverifiable(error)),
        };
        let field = |path: PathBuf| match fs::read_to_string(path) {
            Ok(text) => Ok(Some(text.trim_end_matches('\n').to_owned())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(unverifiable(error)),
        };
        let mut exported = Vec::new();
        for configfs in at {
            for subsystem in listing(&configfs.join("nvmet/subsystems"))? {
                for namespace in listing(&subsystem.join("namespaces"))? {
                    match changes.watch(&namespace) {
                        Ok(()) => {}
                        // A namespace removed since the listing exports nothing.
                        Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                        Err(error) => return Err(unverifiable(error)),
                    }
                    if field(namespace.join("enable"))?.as_deref() != Some("1") {
                        continue;
                    }
                    if let Some(path) = field(namespace.join("device_path"))? {
                        let node = Self::node(&self.under_root(Path::new(&path)))
                            .ok_or(IdentityError::Unverifiable("targets"))?;
                        exported.push(node);
                    }
                }
            }
        }
        Ok(exported)
    }

    /// Whether `mounts`, the mount table, names a mount at a process's
    /// directory `proc/<pid>` or inside it. Under such a mount the process's
    /// descriptor tables are absent or are another directory's entries while
    /// the process table still lists the process, so the walk and the ring
    /// pass, which skip a missing table as a process that exited, would pass
    /// over a live process. The kernel removes a mount inside a process's
    /// directory when the process exits, so a listed one covers a process
    /// that may hold the namespace. Each directory is decoded and taken under
    /// [`root`](Self::root) as [`configfs_dirs`](Self::configfs_dirs) does.
    ///
    /// The table names a mount below `proc` from the place it prints for
    /// the `proc` mount, and that place and the canonical name of `proc`
    /// are two texts. A directory therefore counts where it lies at or
    /// inside `<pid>` below either: the canonical name, or
    /// [the place of the whole `proc` mount whose root `proc` as spelled
    /// is](Self::mounted_at), where the table gives one.
    pub(super) fn process_covered(&self, mounts: &Mounts<'_>) -> bool {
        let Some((_, proc)) = self.placed(mounts, &self.proc) else {
            return true;
        };
        let mounted = self.mounted_at(mounts, &self.proc, "proc");
        let places = [Some(proc.as_path()), mounted.as_deref()];
        let table = &mounts.table;
        (0..table.len()).any(|index| {
            let directory = unescaped(table[index].at);
            let inside = directory.is_some_and(|at| {
                let at = at.strip_prefix("/").unwrap_or(&at);
                places.iter().flatten().any(|place| {
                    let process =
                        (at.strip_prefix(place).ok()).and_then(|inside| inside.components().next());
                    process.is_some_and(|pid| {
                        let pid = pid.as_os_str().as_encoded_bytes();
                        pid.iter().all(u8::is_ascii_digit)
                    })
                })
            });
            inside && mounts.reachable(index)
        })
    }

    /// Every directory a configfs listing may sit under: `sys/kernel/config`,
    /// where configfs is conventionally mounted, and every directory `mounts`,
    /// the mount table, names as a `configfs` mount and no later mount
    /// covers, each with its octal escapes decoded and taken under
    /// [`root`](Self::root). Configfs mounts at any directory, and the target
    /// listings appear under each of its mounts that no later mount covers.
    /// The kernel prints a space, tab, newline or backslash of the directory
    /// as `\040`, `\011`, `\012` or `\134`. `configfs` holds the table's
    /// configfs mounts as [`configfs_mounts`] lists them.
    fn configfs_dirs(
        &self,
        mounts: &Mounts<'_>,
        configfs: &[(usize, &str, bool)],
    ) -> Option<Vec<(PathBuf, Option<usize>)>> {
        let conventional = self.sys.join("kernel/config");
        let (_, placed) = self.placed(mounts, &conventional)?;
        let mut listed = false;
        for (index, mount) in mounts.table.iter().enumerate() {
            let at = unescaped(mount.at)?;
            listed |= at.strip_prefix("/").unwrap_or(&at) == placed && mounts.reachable(index);
        }
        let mut dirs = Vec::new();
        // A tie at or above `sys/kernel/config` leaves the directory that
        // path lookup reaches there ambiguous.
        let table = &mounts.table;
        let on_path: Vec<usize> = (0..table.len())
            .filter(|&index| {
                placed.starts_with(
                    table[index]
                        .point()
                        .strip_prefix("/")
                        .unwrap_or(Path::new("")),
                )
            })
            .collect();
        let hidden = mounts.hidden(&on_path);
        let reached: Vec<usize> = (on_path.iter().zip(&hidden))
            .filter(|&(_, &hidden)| !hidden)
            .map(|(&index, _)| index)
            .collect();
        if mounts.tied(&reached) {
            return None;
        }
        if !listed && !self.sysfs_covered(mounts, &conventional) {
            dirs.push((placed, None));
        }
        for &(index, at, covered) in configfs {
            if !covered {
                let at = unescaped(at)?;
                let at = at.strip_prefix("/").unwrap_or(&at).to_path_buf();
                dirs.push((at, Some(index)));
            }
        }
        Some(dirs)
    }

    /// Refuses a mount table that lists configfs only at directories later
    /// mounts cover, obscuring the listings at those directories, and one
    /// that lists a mount strictly inside a directory
    /// [`configfs_dirs`](Self::configfs_dirs) names: after the uncovered
    /// configfs mount at that directory, or on any line for
    /// `sys/kernel/config` where [`configfs_dirs`](Self::configfs_dirs) names it.
    /// Such a mount can hide a target, backstore, gadget or heartbeat
    /// listing. The refusal reports `configfs` because a hidden directory
    /// can contain any reader's listing.
    ///
    /// A table that lists no configfs mount shows a host with no configfs
    /// entry only on a kernel without configfs: a kernel that has it keeps
    /// every configured entry while no mount shows them. The kernel lists
    /// its file systems in `proc/filesystems`, so such a table refuses when
    /// that list names configfs, cannot be read, or sits under a mount that
    /// [covers](Self::shown) it.
    ///
    /// Each returned directory carries the mount ID of its record, or `None`
    /// for `sys/kernel/config`.
    fn configfs_chosen(
        &self,
        mounts: &Mounts<'_>,
        held: Option<&[Pinned]>,
    ) -> Result<Vec<(PathBuf, Option<u64>)>, IdentityError> {
        let refused = || IdentityError::Unverifiable("configfs");
        let listed = configfs_mounts(mounts).ok_or_else(refused)?;
        let shown = || match listed.first() {
            Some(_) => listed.iter().any(|&(_, _, covered)| !covered),
            None => {
                let filesystems = self.proc.join("filesystems");
                let kernel =
                    (self.judged(mounts, "configfs", &filesystems).ok()).and_then(Self::read);
                // Each line is a file system's name after `nodev` or an empty field.
                let named = |line: &str| line.split('\t').nth(1) == Some("configfs");
                kernel.is_some_and(|kernel| !kernel.lines().any(named))
            }
        };
        // `inside` is a directory relative to the root, as the mount table names it.
        let table = &mounts.table;
        let mounted_inside = |over: Option<usize>, inside: &Path| {
            (0..table.len()).any(|index| {
                let strictly = unescaped(table[index].at).is_some_and(|later| {
                    let later = later.strip_prefix("/").unwrap_or(&later);
                    later.starts_with(inside) && later != inside
                });
                strictly
                    && mounts.reachable(index)
                    && over.is_none_or(|over| {
                        let pair = [over.min(index), over.max(index)];
                        match mounts.on_top(&pair) {
                            Top::Mount(top) => top == index,
                            Top::Ambiguous => true,
                            Top::Absent => false,
                        }
                    })
            })
        };
        let dirs = self.configfs_dirs(mounts, &listed).ok_or_else(refused)?;
        let hidden = (dirs.iter()).any(|(at, line)| mounted_inside(*line, at));
        let chosen = dirs.into_iter();
        let chosen: Vec<_> = chosen
            .map(|(at, line)| (at, line.map(|line| table[line].id)))
            .collect();
        let kept = held.is_none_or(|held| {
            let held = held.iter().map(|pin| (&pin.at, pin.id));
            chosen.iter().map(|(at, id)| (at, *id)).eq(held)
        });
        if hidden || !kept || !shown() {
            return Err(refused());
        }
        Ok(chosen)
    }

    /// For the duration of the check, each pin holds the selected directory
    /// open beneath the resolved root when `id` is `Some`, or its parent
    /// when `id` is `None`.
    fn configfs_reached(&self, mounts: &Mounts<'_>) -> Result<Vec<Pinned>, IdentityError> {
        let refused = || IdentityError::Unverifiable("configfs");
        let chosen = self.configfs_chosen(mounts, None)?;
        let (root, _) = self.placed(mounts, &self.sys).ok_or_else(refused)?;
        let root = opened_path(root, libc::O_PATH | libc::O_DIRECTORY, 0).map_err(|_| refused())?;
        (chosen.into_iter())
            .map(|(at, id)| self.pinned(&root, at, id))
            .collect()
    }

    /// `configfs_kept` rereads the calling thread's mount table and compares
    /// its selected `(at, id)` pairs with those `pinned` holds. Equal pairs
    /// show each held mount ID at an uncovered configfs record at the same
    /// directory. `configfs_chosen` rejects directories containing nested
    /// mounts. From its open on, a held descriptor keeps its mount's ID from
    /// reuse, so the ID names the held mount in the table read here.
    /// `configfs_kept` then passes each entry recorded in `first` through
    /// [`shown`](Self::shown) under the reread table.
    ///
    /// # Errors
    ///
    /// `Unverifiable("mounts")` when the table cannot be read or parsed,
    /// and `Unverifiable("configfs")` when the pairs differ, when
    /// [`aliased`](Self::aliased) returns false for a pin, or when
    /// [`configfs_chosen`](Self::configfs_chosen) refuses the table.
    /// `Unverifiable` with an entry's recorded label when the reread table
    /// covers the entry, and `Unverifiable("processes-covered")` when
    /// [`process_covered`](Self::process_covered) returns true for the
    /// reread table.
    fn configfs_kept(&self, first: &Mounts<'_>, pinned: &[Pinned]) -> Result<(), IdentityError> {
        let unreadable = |_| IdentityError::Unverifiable("mounts");
        let text = self.mount_table().map_err(unreadable)?;
        let mounts = Mounts::of(&text, self).map_err(unreadable)?;
        self.configfs_chosen(&mounts, Some(pinned))?;
        let mut judged = first.judged.take();
        judged.sort_unstable();
        judged.dedup();
        for (entry, what) in judged {
            (self.shown(&mounts, &entry)).map_err(|_| IdentityError::Unverifiable(what))?;
        }
        if self.process_covered(&mounts) {
            return Err(IdentityError::Unverifiable(COVERED));
        }
        let aliased = pinned.iter().all(|pin| {
            let alias = (pin.id).map_or(pin.path.parent(), |_| Some(&pin.path));
            alias.is_some_and(|alias| self.aliased(alias, &pin.held, pin.id))
        });
        if aliased {
            Ok(())
        } else {
            Err(IdentityError::Unverifiable("configfs"))
        }
    }

    fn pinned(&self, root: &File, at: PathBuf, id: Option<u64>) -> Result<Pinned, IdentityError> {
        let refused = || IdentityError::Unverifiable("configfs");
        // When `id` is `None`, holding the parent lets the readers find the
        // conventional directory if it appears during the check.
        let (dir, name) = match id {
            Some(_) => (at.as_path(), None),
            None => (at.parent().unwrap_or(&at), at.file_name()),
        };
        let held = beneath(root, dir).map_err(|_| refused())?;
        // `path` uses the alias as the base for `name`, so the alias and
        // `held` must identify the same directory.
        let mut path = PathBuf::from(format!("/proc/thread-self/fd/{}", held.as_raw_fd()));
        if !self.aliased(&path, &held, id) {
            return Err(refused());
        }
        path.extend(name);
        Ok(Pinned { held, path, at, id })
    }

    fn aliased(&self, alias: &Path, held: &File, id: Option<u64>) -> bool {
        let same = match (fs::metadata(alias), held.metadata()) {
            (Ok(alias), Ok(held)) => (alias.dev(), alias.ino()) == (held.dev(), held.ino()),
            _ => false,
        };
        let Ok(followed) = CString::new(alias.as_os_str().as_bytes()) else {
            return false;
        };
        let root = |alias| self.mount_root_id(held, alias);
        same && id.is_none_or(|id| root(None) == Some(id) && root(Some(&followed)) == Some(id))
    }

    /// `held_sysfs` opens the resolved `sys` base beneath the resolved root
    /// and returns it only when it is the root of the whole sysfs mount
    /// [`whole`](Self::whole) selects for `mounts`. Three facts tie the
    /// descriptor to that mount: the mount table read again while the
    /// descriptor is open selects the same mount ID, the descriptor carries
    /// that ID with the mount-root attribute, and `on_sysfs` accepts the
    /// descriptor. `on_sysfs` requires `fstatfs` to report `SYSFS_MAGIC`
    /// except in tests with `file_nodes` set. For a test host with a
    /// non-root fixture path and `file_nodes` set to false, `sysfs_root`
    /// accepts `held` unconditionally.
    fn held_sysfs(&self, mounts: &Mounts<'_>, listing: &Path) -> Option<io::Result<Directory>> {
        let id = self.whole(mounts, &self.sys, "sysfs")?;
        let (root, named) = self.placed(mounts, &self.sys)?;
        let root = opened_path(root, libc::O_PATH | libc::O_DIRECTORY, 0).ok()?;
        let held = beneath(&root, &named).ok()?;
        let text = match self.mount_table() {
            Ok(text) => text,
            Err(unreadable) => return Some(Err(unreadable)),
        };
        let again = match Mounts::of(&text, self) {
            Ok(again) => again,
            Err(refused) => return Some(Err(refused)),
        };
        // The first table places `devices`, so the base must have the same
        // placement under both tables.
        let kept = self.placed(&again, &self.sys) == self.placed(mounts, &self.sys);
        let tied = self.whole(&again, &self.sys, "sysfs") == Some(id) && self.sysfs_root(&held, id);
        if !kept || !tied {
            return None;
        }
        // The table read with the base held must also show `listing` and
        // place each reachable mount in the table outside the strict
        // descendants of `listing` and outside `devices`, where the
        // listing's class links lead.
        self.shown(&again, listing).ok()?;
        let (_, at) = self.placed(&again, listing)?;
        let devices = named.join("devices");
        let inside = |index: usize| {
            let point = again.table[index].point();
            let point = point.strip_prefix("/").unwrap_or(&point);
            let listed = point.starts_with(&at) && point != at;
            (listed || point.starts_with(&devices)) && again.reachable(index)
        };
        if (0..again.table.len()).any(inside) {
            return None;
        }
        Directory::open(held.as_raw_fd(), c".").ok().map(Ok)
    }

    fn sysfs_root(&self, held: &File, id: u64) -> bool {
        // A test host with a non-root fixture path and `file_nodes` set to
        // false uses a plain directory for `sys`.
        #[cfg(test)]
        if !self.file_nodes && self.root != Path::new("/") {
            return true;
        }
        self.mount_root_id(held, None) == Some(id) && self.on_sysfs(held)
    }

    fn on_sysfs(&self, held: &File) -> bool {
        #[cfg(test)]
        if self.file_nodes {
            return true;
        }
        let mut found = MaybeUninit::<libc::statfs>::zeroed();
        // SAFETY: `held` is open and `found` is writable for one `statfs`
        // record.
        let result = unsafe { libc::fstatfs(held.as_raw_fd(), found.as_mut_ptr()) };
        // SAFETY: the record is plain integers and every byte of it is
        // initialized to zero ahead of the call.
        result == 0 && unsafe { found.assume_init() }.f_type == libc::SYSFS_MAGIC
    }

    fn mount_root_id(&self, held: &File, alias: Option<&CStr>) -> Option<u64> {
        #[cfg(test)]
        if self.file_nodes {
            let planted = format!("/proc/thread-self/fd/{}/.mount-id", held.as_raw_fd());
            return Self::read(Path::new(&planted))?.parse().ok();
        }
        let found = match alias {
            Some(alias) => mount_id(libc::AT_FDCWD, alias, 0)?,
            None => mount_id(held.as_raw_fd(), c"", libc::AT_EMPTY_PATH)?,
        };
        mount_root(&found)
    }

    /// Whether `base` as spelled stands on the mount whose ID is `id`, the
    /// mount a read through `base` starts on. [`placed`](Self::placed)
    /// keeps the canonical name of `base`, and the table names the mount on
    /// top at that name. A base spelled through the working directory, a
    /// descriptor link or a link whose text names a `..` can stand on
    /// another mount under the same name, the lower of two mounts stacked
    /// at one place among them. [`covered`](Self::covered) therefore takes
    /// a mount's answer for an entry only where this holds for that mount.
    /// An ID that cannot be read refuses.
    fn stands_on(&self, base: &Path, id: u64) -> bool {
        // A fixture's base is a plain directory, and its table names no
        // mount by an ID of the kernel's. A test host over a fixture stands
        // on the mount whose ID a case planted at the base, and on the
        // mount the table selects where the case planted none.
        #[cfg(test)]
        if self.file_nodes || self.root != Path::new("/") {
            return match fs::read_to_string(base.join(PLANTED_BASE)) {
                Ok(planted) => planted.trim_end().parse() == Ok(id),
                Err(unplanted) => unplanted.kind() == io::ErrorKind::NotFound,
            };
        }
        let Ok(spelled) = CString::new(base.as_os_str().as_bytes()) else {
            return false;
        };
        mount_id(libc::AT_FDCWD, &spelled, 0).is_some_and(|found| found.stx_mnt_id == id)
    }

    /// Detects mount coverage that makes a missing `entry`, a path under
    /// [`sys`](Self::sys), inconclusive evidence of disuse. Sysfs class links
    /// lead into `sys/devices` and the mount table names a mount by its
    /// resolved directory, so `entry` is matched by its nearest existing
    /// ancestor with links followed and the absent names below it. Among
    /// the mounts path lookup reaches whose mount points are at or below
    /// `sys` and at or above the resolved entry path, or at or above a
    /// place where a name is looked up on the way to it, the one
    /// [on top](Mounts::on_top) decides coverage, and
    /// mounts the table leaves [tied](Mounts::tied) count as coverage. Bind
    /// mounts of sysfs subtrees retain the `sysfs` type, so a mount
    /// strictly below `sys` counts as coverage regardless of type, and a
    /// mount at `sys` counts unless it is a `sysfs` mount whose root is
    /// `/`, parent links [place it above](Mounts::over_each) every other
    /// of those mounts and `sys` as spelled [stands on](Self::stands_on)
    /// it: list order places no mount on another. Where the
    /// table holds no record at or below the resolved `sys` on that way,
    /// the entry counts as coverage unless `sys` as spelled is the root of
    /// a mount, the table names that mount by its ID as a `sysfs` mount
    /// whose root is `/`, and these rules pass the entry from that mount's
    /// place, as [`covered`](Self::covered) states. Resolution
    /// failures and paths outside `sys` also count as
    /// coverage, and so does an entry whose walk hands on a place outside
    /// `sys`, as [`covered`](Self::covered) states of a place under
    /// neither name of a base.
    fn sysfs_covered(&self, mounts: &Mounts<'_>, entry: &Path) -> bool {
        self.covered(mounts, &self.sys, "sysfs", entry)
    }

    /// What the cover check accepts for `entry`, a path under
    /// [`proc`](Self::proc), and `None` where the entry counts as covered.
    /// As under [`sysfs_covered`](Self::sysfs_covered), a mount at or above the entry and at or below
    /// `proc` shows its own entries or text in place of the kernel's. A
    /// mount at `proc` counts unless it is a `proc` mount whose root is `/`
    /// and whose superblock options name no `subset=`,
    /// parent links [place it above](Mounts::over_each) every other mount
    /// the lookup reaches at or below `proc` and `proc` as spelled
    /// [stands on](Self::stands_on) it. A `proc` mounted with `subset=pid`
    /// has that type and that root. Its root holds the task directories
    /// and the links `self` and `thread-self` and no other entry, so `sys`
    /// and `meminfo` are absent there, and its record names the option
    /// among its superblock options, the record's last field. Such a mount
    /// on top at `proc` counts for every entry below `proc`, one it shows
    /// as one it lacks: the absence of an entry under it shows nothing of
    /// the kernel.
    ///
    /// One layout below `proc` shows the kernel's own entries and counts as
    /// no cover. The entry's lookup reaches one mount below `proc`, and
    /// that mount is a `proc` mount at `proc/sys` whose root is `/sys`,
    /// attached to the whole `proc` mount on top at `proc` and on that
    /// mount's device. Parent links alone place that mount on top: a mount
    /// at `proc` that the links leave unordered against it refuses the
    /// layout. Where [`Mounts::on_top`], which takes the last candidate in
    /// list order that is no parent-link ancestor of another, selects a
    /// mount at `proc` and not the bind, the rule for a mount at `proc`
    /// judges the entry, and that rule passes no mount the links leave
    /// unordered against another candidate. A
    /// container runtime keeps `/proc/sys` read-only by
    /// binding the directory on itself and remounting the bind read-only,
    /// and that bind has this record. It shows the `sys` directory of the
    /// `proc` instance at `proc`, the directory path lookup reaches without
    /// it, so the entries below it are the kernel's own. The layout is the
    /// record's place, type, root, parent and device. The bind's access
    /// mode is no part of it: the bind ahead of its read-only remount shows
    /// the same directory. The layout answers for an entry spelled as a
    /// descent alone whose lookup stays below `proc`. An entry whose path
    /// names a `..`, below `proc` or in the spelling of `proc` itself,
    /// counts as covered under the bind, and so does an entry that is not
    /// absolute, which the kernel looks up from the working directory. The
    /// rule walks the spelling of `proc` and the entry below its canonical
    /// name, and it steps each `..` back
    /// lexically; the kernel's step up to the thread's root directory
    /// enters a mount on that directory. An entry on whose way below the
    /// canonical name of `proc` a parent step, or the absolute text of a
    /// followed link, puts the lookup at a place outside `proc` counts as
    /// covered under the bind too, by the report of the
    /// [name walk](walk_names). The walk of the spelling of `proc` makes
    /// no such report: a link on that way whose text leads outside `proc`
    /// refuses nothing by that step. A link whose text steps up
    /// and stays below `proc` is walked as a descent is.
    ///
    /// Where the candidate [on top](Mounts::on_top) stands below `proc`,
    /// every other layout counts:
    ///
    /// - a mount of another type at `proc/sys`;
    /// - a `proc` mount there with another root, another device or another
    ///   parent;
    /// - that bind attached to a `proc` mount whose superblock options name
    ///   `subset=`, which is no whole `proc`. A bind that stood when such
    ///   a mount took the option goes on showing the entries below `sys`,
    ///   and the rule reads none of them;
    /// - that bind where `proc` as spelled does not
    ///   [stand on](Self::stands_on) the whole `proc` mount it is attached
    ///   to;
    /// - a second mount the lookup reaches below `proc`. On top of the bind
    ///   or on another branch of the lookup, a name looked up inside it is
    ///   that mount's entry. Under the bind, the bind is attached to it,
    ///   where the layout requires the whole `proc` mount;
    /// - a `proc` mount at any other place below `proc`. The same record
    ///   there shows another directory than the one lookup reaches without
    ///   it, and the bind of a deeper directory on itself has, below
    ///   `sys/net`, the root text of another network namespace's directory.
    ///
    /// The exception is derived: its evidence is the kernel's path lookup,
    /// the runtimes' sources and runs of the two mount calls on one kernel
    /// family (6.12, aarch64). A mount table read inside a container is
    /// outside that evidence. The other records of such a table are judged
    /// as every record is: the container's root, whose parent the table
    /// omits, passes [`Mounts::of`] only with a readable root mount ID
    /// where no record away from `/` names that parent; the runtime's
    /// other read-only binds and masks below `proc` and `sys` cover the
    /// entries below them; and a mount on top at `sys` passes only as the
    /// whole `sysfs`, while a lookup with no record at or below `sys` in
    /// the table is judged by the record that carries the ID of the mount
    /// whose root `sys` as spelled is: it passes only where `sys` is a
    /// mount's root, that record is the whole `sysfs` and the rule passes
    /// the lookup from that record's place.
    fn procfs_answering(&self, mounts: &Mounts<'_>, entry: &Path) -> Option<Accepted> {
        self.answering(mounts, &self.proc, "proc", entry)
    }

    /// The calling thread's mount table, the one text every cover is judged
    /// by. A table that is itself another file system's text is outside
    /// what the binder guards: placing one takes the privilege to unbind
    /// the device directly.
    ///
    /// # Errors
    ///
    /// An error when the table cannot be read.
    pub(super) fn mount_table(&self) -> io::Result<String> {
        let mut table = self.mount_table_read()?;
        for _ in 1..MOUNT_TABLE_READS {
            if !lists_an_id_twice(&table) {
                break;
            }
            table = self.mount_table_read()?;
        }
        Ok(table)
    }

    fn mount_table_read(&self) -> io::Result<String> {
        let path = self.proc.join("thread-self/mountinfo");
        #[cfg(test)]
        TABLE_AHEAD.with_borrow_mut(|hook| hook.iter_mut().for_each(|hook| hook(&path)));
        let read =
            Self::regular(&path).and_then(|table| Self::bytes_within(table, MOUNT_TABLE_BYTES));
        #[cfg(test)]
        TABLE_READ.with_borrow_mut(|hook| hook.iter_mut().for_each(|hook| hook(&path)));
        let table = read.map_err(|error| io::Error::other(UnreadMountTable(path, error)))?;
        let table = table.ok_or_else(|| {
            io::Error::other(format!("the mount table exceeds {MOUNT_TABLE_BYTES} bytes"))
        })?;
        Ok(Self::escaped(table).trim().to_owned())
    }

    pub(super) fn root_mount(&self) -> Option<u64> {
        #[cfg(test)]
        if self.file_nodes {
            let planted = self.proc.join(PLANTED_ROOT);
            let text = Self::bytes_of(&planted, super::host::STATUS_BYTES)?;
            let mut ids = (text.split(|&byte| byte == b'\n'))
                .filter_map(|line| line.strip_prefix(b"mnt_id:\t"));
            return match (ids.next(), ids.next()) {
                (Some(id), None) if !id.is_empty() && id.iter().all(u8::is_ascii_digit) => {
                    std::str::from_utf8(id).ok()?.parse().ok()
                }
                _ => None,
            };
        }
        let root = CString::new(self.root.as_os_str().as_bytes()).ok()?;
        let flags = libc::AT_NO_AUTOMOUNT | libc::AT_STATX_DONT_SYNC;
        mount_id(libc::AT_FDCWD, &root, flags).map(|found| found.stx_mnt_id)
    }

    /// `entry`, a file or directory under [`proc`](Self::proc) or
    /// [`sys`](Self::sys), when it is the kernel's own: no mount of
    /// `mounts` covers it. A read of kernel state that the binder takes as
    /// evidence through this rule resolves its path here first and reads
    /// the path returned, so the text or the entries of a mount of `mounts`
    /// that covers the path are not read as the kernel's state. The answer
    /// is a verdict on the table as read, on a path alone: it holds no
    /// object, so a mount placed behind the table's read, ahead of the
    /// caller's open by name, is read as the kernel's. A read that must
    /// come from the object the verdict accepted goes through
    /// [`held`](Self::held), which holds the entry's objects ahead of the
    /// table's read and holds each to the mount this rule accepted. The
    /// fixed-path reads that the `bind` module's text lists, the overflow
    /// user ID below `proc/sys` among them, do not pass through it. An
    /// entry under `proc` is judged as
    /// [`procfs_answering`](Self::procfs_answering) does and one under `sys` as
    /// [`sysfs_covered`](Self::sysfs_covered) does. Debugfs is a mount of
    /// its own at `sys/kernel/debug`, so an entry inside it is judged
    /// against that mount, and against a mount over `sys/kernel`, which
    /// hides it. An entry that is absent is the kernel's own absence only
    /// when this returns it.
    ///
    /// The base an entry lies under names the rule that judges it, so an
    /// entry under both bases is refused. Under a host whose `sys` stands
    /// at or below its `proc`, or whose `proc` stands at or below its
    /// `sys`, the path of such an entry names no one rule, and the `proc`
    /// rule passes a bind that shows no `sysfs`. The bases of
    /// [`Host::system`] stand apart, so no entry lies under both of them.
    ///
    /// The answer assumes of its caller an entry that is absolute, names no
    /// `..` and passes on its lookup no link whose text leads outside its
    /// base, as an absolute text does, and no link of `proc` that leads to
    /// a held place and not along a path, as a descriptor link does. The
    /// rule walks the names of the base as spelled and the entry from
    /// its base's canonical name, and a link by its text, where the
    /// kernel starts an entry that is not absolute at the working
    /// directory, steps up at a `..` into a mount on the thread's root
    /// directory, looks a name up outside the base in the mount that stands
    /// there, and follows such a link of `proc` to the place it holds.
    ///
    /// The rule refuses part of what that premise sets aside. An entry
    /// whose lookup passes a [task's place link](place_link), one of three
    /// links of `proc` that lead to a held place, counts as covered, and so
    /// does an entry whose own path spells such a link, or whose resolved
    /// end names one, present or not. So
    /// does an entry whose walk hands on a place outside its base, under
    /// neither name the rule holds for the base: the end of a descent, an
    /// absent name or a link there, as [`lookups`] keeps them. The one
    /// link at the base's own spelling is no such place, as
    /// [`covered`](Self::covered) states. Under the
    /// bind that [`procfs_answering`](Self::procfs_answering) admits, an entry
    /// counts as covered where any step of the entry's walk below the
    /// canonical name of `proc` puts it outside `proc`.
    ///
    /// What stays assumed of a link whose text leads outside the base is a
    /// lookup under the whole mount whose descent from the outside place
    /// ends below the base. The walk hands on that end alone, so the rule
    /// judges the entry by its places below the base. It does so also
    /// where a parent step on the way reaches the thread's root directory
    /// and a mount stands on that directory.
    ///
    /// # Errors
    ///
    /// An error of a kind other than `NotFound` when `entry` counts as
    /// covered by the rules above or lies under both bases, so a caller
    /// that reads `NotFound` as absence does not read a cover as one.
    pub(super) fn shown<'a>(&self, mounts: &Mounts<'_>, entry: &'a Path) -> io::Result<&'a Path> {
        self.accepted(mounts, entry).map(|_| entry)
    }

    /// The base whose rule judges `entry`, with the kind of the file system the kernel mounts there: `proc`,
    /// the debugfs directory below `sys`, or `sys`.
    ///
    /// # Errors
    ///
    /// An error of kind `Other` for an entry under both bases.
    fn based(&self, entry: &Path) -> io::Result<(PathBuf, &'static str)> {
        if entry.starts_with(&self.proc) && entry.starts_with(&self.sys) {
            return Err(io::Error::other("the entry lies under both bases"));
        }
        let debug = self.sys.join("kernel/debug");
        Ok(if entry.starts_with(&self.proc) {
            (self.proc.clone(), "proc")
        } else if entry.starts_with(&debug) {
            (debug, "debugfs")
        } else {
            (self.sys.clone(), "sysfs")
        })
    }

    /// [`shown`](Self::shown) with what the cover check accepted for the entry: the base's directory and the
    /// mounts that [`held`](Self::held) holds the entry's objects to.
    fn accepted(&self, mounts: &Mounts<'_>, entry: &Path) -> io::Result<Accepted> {
        (mounts.judged.borrow_mut()).push((entry.to_owned(), "mounts"));
        let (base, own) = self.based(entry)?;
        let answering = match own {
            "proc" => self.procfs_answering(mounts, entry),
            "debugfs" => (self.answering(mounts, &base, own, entry))
                .filter(|_| !self.sysfs_covered(mounts, &self.sys.join("kernel"))),
            _ => self.answering(mounts, &base, own, entry),
        };
        answering.ok_or_else(|| io::Error::other("a mount covers the entry"))
    }

    fn judged<'a>(
        &self,
        mounts: &Mounts<'_>,
        what: &'static str,
        entry: &'a Path,
    ) -> io::Result<&'a Path> {
        let shown = self.shown(mounts, entry);
        if let Some(last) = mounts.judged.borrow_mut().last_mut() {
            last.1 = what;
        }
        shown
    }

    /// `shown_link` judges a link that leads outside `proc`, such as a
    /// namespace file, by its name. [`shown`](Self::shown) checks the link's
    /// parent directory, and a mount that path lookup reaches at the link's
    /// own path covers it. The link's target stays unresolved.
    ///
    /// A record names the link by its resolved path or by the link as
    /// spelled, each taken from the root. The table names a mount below
    /// `proc` from the place it prints for the `proc` mount, so each record
    /// is also held against both paths taken from
    /// [that place](Self::mounted_at), where the table gives one.
    ///
    /// # Errors
    ///
    /// `shown_link` propagates errors from [`shown`](Self::shown) and
    /// `fs::canonicalize` and returns `ErrorKind::Other` when a reachable
    /// mount covers the link.
    pub(super) fn shown_link(&self, mounts: &Mounts<'_>, link: &Path) -> io::Result<PathBuf> {
        let covered = || io::Error::other("a mount covers the entry");
        let (directory, name) = (link.parent().zip(link.file_name())).ok_or_else(covered)?;
        let directory = self.shown(mounts, directory)?;
        let (root, proc) = self.placed(mounts, &self.proc).ok_or_else(covered)?;
        let resolved = fs::canonicalize(directory)?.join(name);
        let unplaced = |_| covered();
        let mut spelled = vec![
            resolved.strip_prefix(root).map_err(unplaced)?.to_owned(),
            link.strip_prefix(&self.root).map_err(unplaced)?.to_owned(),
        ];
        if let Some(place) = self.mounted_at(mounts, &self.proc, "proc") {
            let below = [
                spelled[0].strip_prefix(&proc),
                link.strip_prefix(&self.proc),
            ];
            let from_mount: Vec<PathBuf> = (below.into_iter().flatten())
                .map(|below| place.join(below))
                .collect();
            spelled.extend(from_mount);
        }
        let table = &mounts.table;
        let at_link = |index: usize| {
            let point = table[index].point();
            let point = point.strip_prefix("/").unwrap_or(&point);
            spelled.iter().any(|path| path == point)
        };
        if (0..table.len()).any(|index| at_link(index) && mounts.reachable(index)) {
            return Err(covered());
        }
        Ok(directory.join(name))
    }

    /// As [`shown`](Self::shown), by the mount table read now, for a read
    /// outside a check that holds one. Like it, the answer is a verdict on
    /// the table as read: the caller opens the path it returns by name, and
    /// a mount placed between the verdict and that open changes what is
    /// read.
    ///
    /// # Errors
    ///
    /// Returns the errors listed for [`shown`](Self::shown). Reading the
    /// mount table can also fail, and [`Mounts::of`] can reject its contents.
    pub(super) fn kernel<'a>(&self, entry: &'a Path) -> io::Result<&'a Path> {
        self.shown(&Mounts::of(&self.mount_table()?, self)?, entry)
    }

    /// The trimmed text of `entry` when it is the kernel's own by the mount
    /// table read now; `None` when it counts as covered by the rules of
    /// [`shown`](Self::shown) or cannot be read. The name is judged by
    /// [`kernel`](Self::kernel) and then opened again by name, so the text
    /// stands behind a verdict on the table as read and on no held object.
    /// [`shown_text`](Self::shown_text) reads through a held file.
    pub(super) fn kernel_text(&self, entry: &Path) -> Option<String> {
        Self::read(self.kernel(entry).ok()?)
    }

    /// A descriptor of `entry`, a file, a directory or a name that leads to one under
    /// [`proc`](Self::proc) or [`sys`](Self::sys), that is the kernel's own object: the one on the mount
    /// that the cover check accepted for the entry, held from ahead of the verdict to the caller's read.
    /// A read of kernel state that the binder takes as evidence through a descriptor goes through this
    /// one, and opens the entry by name no second time.
    ///
    /// `held` walks the entry first ([`pinned`](super::binder::pinned)): the walk opens every name in
    /// the directory it holds above it, from the root down, follows a link by the text it reads through
    /// the link's own descriptor, takes its one look at each entry through the descriptor it opened, which
    /// reads the entry's device, inode and mount, and keeps a descriptor of each entry. `held` then reads
    /// the calling thread's mount table and judges the entry by name as [`shown`](Self::shown) does. It
    /// holds the walk's [looks](Look) to that verdict by
    /// two rules, each of which refuses alone. The walk is the one the judgment
    /// [accepted](Accepted::holds): the entry at which the walk resolved the base as spelled is the place
    /// the judgment accepted, by its directory and its mount, and every entry the walk took behind that
    /// one stands on the mount that answers for the entry. And the table [lists](Self::stands) the mount
    /// of the object the walk ended at for the entry's base, above the name the walk resolved.
    /// The order closes two windows. A mount placed between the verdict and the read changes nothing of
    /// what is read, since the object is held by then. A mount that stood while the walk ran and is gone
    /// from the table stands under a kept descriptor, whose mount ID is then none the table accepts.
    ///
    /// The looks stand ahead of the table's read, and say of each entry what a look behind it would say.
    /// A look reads the open file and no name: the device, the inode and the mount of a descriptor do
    /// not change while it is open, and the kept descriptor holds its mount, so the mount's ID is given
    /// to no other mount before the comparison. A cover that is detached behind the walk keeps its ID
    /// under the kept descriptor and has left the table. A mount that is moved behind the walk keeps its
    /// ID and is listed at its new place, which the second rule holds against the name the walk
    /// resolved. A mount laid over a name behind the walk is in the table that judges the entry by name,
    /// and laid behind the table's read it changes nothing of the objects that are held.
    ///
    /// A link on the way is the kernel's own where the link itself stands on the mount that answers: a
    /// function's link in `bus/pci/devices` and a device's in `class/net` are objects of the `sysfs`
    /// mount, while a link that another mount supplies stands on that mount, as the directory it is
    /// looked up in does. A text that leads the walk above the base, as an absolute one does, takes it
    /// through a directory of another mount and is refused the same way. Where the table prints the
    /// base's mount under another spelling than the name the walk resolved, the second rule finds no
    /// record above the entry and the entry is refused, though its objects are the kernel's own.
    ///
    /// # Errors
    ///
    /// `NotFound` from one place alone, the lookup of a name in a directory that the read holds: the
    /// walk's own lookup of a name of the entry as spelled found the name absent; the directory it held
    /// above that name passes both rules as the walk's end does; the same directory, held anew by its
    /// name as spelled through a held read of its own, is the walk's by device, inode and mount; and a
    /// lookup of the name in it, behind both verdicts, finds it absent still. A caller then reads the
    /// kernel's own absence. `InvalidInput` for a miss on the way of an entry spelled past a name, as
    /// `class/iommu/` is. Every other failure is an error of another kind, whatever its number: that of
    /// [`mount_table`](Self::mount_table) and of [`Mounts::of`], that of [`shown`](Self::shown) for an
    /// entry that counts as covered, that of the [walk](super::binder::pinned), a failed look at an
    /// object the walk opened, an entry of the walk on another mount than the one that answers, a walk's
    /// end whose mount the table lists nowhere above it, a directory of a miss that cannot be held anew
    /// or is another one by then, and a lookup that ended at no object, as under a link with no target or
    /// a name that came behind the walk.
    pub(super) fn held(&self, entry: &Path) -> io::Result<File> {
        self.ended(entry).map(|(held, _)| held)
    }

    /// [`held`](Self::held), with the [`Look`] that the read took at the object it hands out.
    fn ended(&self, entry: &Path) -> io::Result<(File, Look)> {
        // No step up to the verdict is the lookup of a name in a held directory for its caller: each
        // looks at something that is open, reads the table or judges a name. A `NotFound` among their
        // errors is the entry unread.
        let (mut walk, look, end) =
            (self.walked(entry)).map_err(past_pin("judgment of a held read"))?;
        let Some(missed) = walk.missed.take() else {
            #[cfg(test)]
            JUDGED.with_borrow_mut(|hook| hook.iter_mut().for_each(|hook| hook(entry)));
            return Ok((walk.entries.swap_remove(end).held, look));
        };
        // The walk stopped on a name that its own directory lacks, and that directory passed both rules
        // as the walk's end. The entry as spelled is split at each name down to the missing one, which
        // turns down a spelling that continues past a name. The directory is then held anew by its name,
        // through a held read of its own, and the name is absent only where that directory is the walk's,
        // by device, inode and mount, and lacks the name.
        let (mut above, mut name) = (entry, OsStr::new(""));
        for _ in walk.resolved.len()..entry.components().count() {
            (above, name) = HeldDirectory::split(above)?;
        }
        let (anew, found) = (self.ended(above)).map_err(past_pin("hold of a miss's directory"))?;
        if name != missed || found != look {
            return Err(io::Error::other(
                "the directory of the entry's miss is not the one that stands at its name",
            ));
        }
        Err(
            match entry_of(&anew, &missed, libc::O_PATH | libc::O_NOFOLLOW) {
                Ok(_) => io::Error::other("the entry's lookup ended at no object"),
                Err(absent) => absent,
            },
        )
    }

    /// The walk of `entry` with the verdict on it: the walk, the [`Look`] at its end, and the index of
    /// that end among the walk's entries. The end is the object the entry leads to, or the directory
    /// that lacks the walk's [missed](super::binder::Walk::missed) name.
    fn walked(&self, entry: &Path) -> io::Result<(super::binder::Walk, Look, usize)> {
        let pinned = super::binder::pinned(entry);
        let table = self.mount_table()?;
        let mounts = Mounts::of(&table, self)?;
        let accepted = self.accepted(&mounts, entry)?;
        let walk = pinned?;
        let mut looks = Vec::with_capacity(walk.entries.len());
        for kept in &walk.entries {
            looks.push(self.looked(kept)?);
        }
        // The base of the walk is the entry at which the base as spelled was resolved, its own links
        // followed to their end: the directory in which the first name behind the base was looked up.
        let (base, _) = self.based(entry)?;
        let from = (base.components().count().checked_sub(1))
            .and_then(|last| walk.resolved.get(last).copied());
        let (Some(from), Some(&end)) = (from, walk.resolved.last()) else {
            return Err(io::Error::other("the entry's lookup ended above its base"));
        };
        let (_, stood) = looks[end];
        let resolved = &walk.entries[end].path;
        if !accepted.holds(&looks, from) || !self.stands(&mounts, entry, resolved, stood) {
            return Err(io::Error::other("a mount covers the entry"));
        }
        Ok((walk, looks[end], end))
    }

    /// The [`Look`] at `kept`, an entry of a held read's walk: what the walk's one look at the entry read
    /// through the descriptor it opened, with no call of its own.
    ///
    /// # Errors
    ///
    /// `Unsupported` where the kernel reported no mount for the entry's descriptor.
    fn looked(&self, kept: &Walked) -> io::Result<Look> {
        let object = (kept.seen.dev, kept.seen.ino);
        // A fixture makes no mount: the object is its own, and its mount is the one a case states.
        #[cfg(test)]
        if self.file_nodes || self.root != Path::new("/") {
            let stated = STOOD
                .with_borrow_mut(|stated| stated.as_mut().and_then(|stated| stated(&kept.path)));
            return Ok((object, stated));
        }
        let mount = kept.seen.mount.ok_or(io::ErrorKind::Unsupported)?;
        Ok((object, Some(mount)))
    }

    /// The trimmed text of the regular file `entry`, read through the descriptor that
    /// [`held`](Self::held) hands out: the file is held ahead of the mount table's read, every object on
    /// the way to it stands on the mount the table's judgment accepted, and the read opens the entry by
    /// name no second time. The boot ID, the kernel's release and the IPv6 switch for new devices, which
    /// rest on the layout [`procfs_answering`](Self::procfs_answering) admits, are read this way.
    ///
    /// # Errors
    ///
    /// The errors of [`held`](Self::held), `NotFound` for an absent name among them, and no other
    /// `NotFound`: the file is open by then, and a look at it or a read of it that fails is the file
    /// unread. Those of [`reopened_evidence`] for an entry that is no regular file, and `InvalidData`
    /// where the descriptor it opens and the held one do not show one whole place; the read's error,
    /// with `NotFound` as `Other`; `InvalidData` for bytes outside UTF-8; and `Other` for a file of more
    /// than `limit` bytes.
    pub(super) fn shown_text(&self, entry: &Path, limit: u64) -> io::Result<String> {
        let pin = self.held(entry)?;
        let file = reopened_evidence(entry.as_os_str(), &pin)?;
        let text = Opened::Named(entry.as_os_str()).read("read", || Self::fitting(file, limit))?;
        let text = text.ok_or_else(|| io::Error::other("the file exceeds its bound"))?;
        Ok(text.trim().to_owned())
    }

    /// The names that the directory `entry` lists, read through the descriptor that [`held`](Self::held)
    /// hands out.
    ///
    /// # Errors
    ///
    /// The errors of [`held`](Self::held), `NotFound` for an absent name among them, and those of the
    /// listing, with `NotFound` as `Other`: the directory is open by then, and a listing of it that fails
    /// is the directory unread.
    pub(super) fn shown_names(&self, entry: &Path) -> io::Result<Vec<OsString>> {
        let held = self.held(entry)?;
        let listed = || HeldDirectory::duplicate(held.as_fd())?.names();
        Opened::Named(entry.as_os_str()).read("list", listed)
    }

    /// `shown_target` reads the symbolic link at `link` through a
    /// descriptor of the link.
    ///
    /// # Errors
    ///
    /// `shown_target` returns `InvalidInput` when the entry is not a
    /// symbolic link. `NotFound` is the answer of two lookups alone: that of [`held`](Self::held) for the
    /// link's directory, and that of the link's name in that held directory. A look at the held directory
    /// or at the pinned link that fails, and a read of the link's text that fails, give `NotFound` as
    /// `Other`.
    pub(super) fn shown_target(&self, mounts: &Mounts<'_>, link: &Path) -> io::Result<PathBuf> {
        self.shown(mounts, link)?;
        let (above, name) = HeldDirectory::split(link)?;
        let held = self.held(above)?;
        let opened = Opened::Named(link.as_os_str());
        let above = opened.read("fstat", || HeldDirectory::duplicate(held.as_fd()))?;
        let pin = above.placed(name)?;
        if !opened
            .read("fstat", || pin.metadata())?
            .file_type()
            .is_symlink()
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        opened.read("readlink", || link_target(&pin))
    }

    pub(super) fn kernel_target(&self, link: &Path) -> io::Result<PathBuf> {
        self.shown_target(&Mounts::of(&self.mount_table()?, self)?, link)
    }

    /// Whether `mounts` lists, for the entry's base, the mount `stood` that the object the walk ended at stands
    /// on: a record that carries that mount's ID, is a mount of the base's kind, is one that path lookup
    /// reaches, and whose decoded mount point stands at or above `resolved`, the name the walk resolved. The
    /// comparison is one of spellings, so it turns down an entry whose walk went through another name than the
    /// one the table prints for the mount. An entry below the debugfs directory is held to the `sysfs` kind,
    /// which a debugfs mount is not. An object of a test's fixture that its case states no mount for passes
    /// unread, since a fixture makes no mount.
    fn stands(
        &self,
        mounts: &Mounts<'_>,
        entry: &Path,
        resolved: &Path,
        stood: Option<u64>,
    ) -> bool {
        let Some(stood) = stood else {
            return true;
        };
        let (base, own) = match entry.starts_with(&self.proc) {
            true => (&self.proc, "proc"),
            false => (&self.sys, "sysfs"),
        };
        let Some((root, _)) = self.placed(mounts, base) else {
            return false;
        };
        let Ok(below) = resolved.strip_prefix(root) else {
            return false;
        };
        mounts.lists(stood, own, below)
    }

    /// The `config` and `reset` attributes of the PCI function at `bdf`, in
    /// that order, each the kernel's own as [`shown`](Self::shown) judges
    /// it under one read of the calling thread's mount table. The native
    /// port opens the function through the two paths: it proves its stop
    /// by a clear of bus mastering that it writes to `config` and reads
    /// back from it and by a read of the function's pending requests from
    /// the same file, and it counts one write to `reset` as the function's
    /// reset, so a mount over either takes the write in the function's
    /// place.
    ///
    /// The judgment covers the two paths under the table as read here. A
    /// caller that opens them reads the file type and the file system of
    /// each descriptor itself.
    ///
    /// # Errors
    ///
    /// `InvalidInput`, ahead of the table's read, where `bdf` is no
    /// canonical PCI address: both paths are built from it, and a string of
    /// another form names another directory than one function's. Otherwise
    /// an error of a kind other than `NotFound`: that of
    /// [`mount_table`](Self::mount_table) for a table that cannot be read,
    /// that of [`Mounts::of`] for a table it rejects, and that of
    /// [`shown`](Self::shown) where either attribute counts as covered.
    pub(crate) fn function_attributes(&self, bdf: &str) -> io::Result<(PathBuf, PathBuf)> {
        let [config, reset] = self.function_entries(bdf, ["config", "reset"])?;
        Ok((config, reset))
    }

    /// The `config` attribute of the PCI function at `bdf` alone, the kernel's own as [`shown`](Self::shown) judges it under one read of the calling thread's mount table. A caller that clears the function's bus mastering and reads the clear back needs `config` and nothing else of the function, so this judges no other entry: a mount over the function's `reset` refuses [`function_attributes`](Self::function_attributes) and not this.
    ///
    /// # Errors
    ///
    /// As [`function_attributes`](Self::function_attributes), for `config` alone.
    pub(crate) fn function_config(&self, bdf: &str) -> io::Result<PathBuf> {
        let [config] = self.function_entries(bdf, ["config"])?;
        Ok(config)
    }

    /// The entries `names` of the PCI function at `bdf`, in their order, each judged by [`shown`](Self::shown) under one read of the calling thread's mount table, which follows the check of the address.
    fn function_entries<const N: usize>(
        &self,
        bdf: &str,
        names: [&str; N],
    ) -> io::Result<[PathBuf; N]> {
        if !canonical_bdf(bdf) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("function address {bdf:?} is not a canonical PCI address"),
            ));
        }
        let table = self.mount_table()?;
        let mounts = Mounts::of(&table, self)?;
        let function = self.pci(bdf);
        let entries = names.map(|name| function.join(name));
        for entry in &entries {
            self.shown(&mounts, entry)?;
        }
        Ok(entries)
    }

    /// Candidates are mounts that path lookup reaches and whose mount points
    /// are at or below `base` and at or above `entry`. The candidate
    /// [on top](Mounts::on_top) decides: a mount at `base` covers the entry
    /// unless it is a mount of `own`, the type of the file system the kernel
    /// mounts there, with root `/` and, for a `proc`, with no `subset=`
    /// among its superblock options, and parent links
    /// [place it above](Mounts::over_each) every other candidate, and a
    /// mount strictly below `base` covers
    /// it unless `base` is [`proc`](Self::proc), `own` is `proc`, the mount
    /// is the only candidate below `base`, it is the
    /// [bind of that base's `sys` directory on itself](Mounts::own_sys_bind),
    /// `entry` is absolute and names no `..`, and no step of the entry's
    /// walk below the canonical name of `base` puts it at a place outside
    /// `base`, the exception
    /// [`procfs_answering`](Self::procfs_answering) states. The order of the
    /// table's records places no mount on another: a mount at `base` that
    /// the links leave unordered against another candidate answers for no
    /// entry, wherever the table lists it. An
    /// entry whose mounts at or below `base` are all
    /// [hidden](Mounts::hidden) counts as covered. An entry that is not
    /// absolute or that names a `..` counts as covered where the table
    /// lists a mount [on the thread's root directory](Mounts::on_root):
    /// the kernel starts the first at the working directory and steps up
    /// at the second to that directory, into the mount, and the candidates
    /// hold no mount of its tree. Resolution failures and
    /// entries outside `base` count as covered.
    ///
    /// A mount answers for the entry only where `base` as spelled
    /// [stands on](Self::stands_on) it: the whole mount on top at `base`,
    /// and for the exception the whole mount the bind is attached to. The
    /// candidates are chosen by the canonical name of `base`, and the read
    /// starts on the mount that `base` as spelled reaches.
    ///
    /// The canonical name of `base` is resolved once for a table and the
    /// entry's lookups are walked from it, while the read starts at `base`
    /// as spelled. Either judgment therefore answers only where `base` as
    /// spelled and that name were one directory when the tie was read:
    /// [one `statx`](Self::base_place) on each gives the same [`Place`],
    /// whose mount ID and inode the kernel must report. A base that names
    /// another directory, as a link does once it leads elsewhere, and a
    /// directory whose mount ID or inode the kernel does not report count
    /// as covered.
    ///
    /// The canonical name of `base` and the place the table prints for a
    /// mount are two texts, so a table with no record at or below that name
    /// on the entry's lookup is no evidence that no mount stands there: it
    /// can name the mount `base` stands on, and a mount over the entry,
    /// under another spelling. Such an entry counts as covered unless
    /// `base` as spelled is the [root of a mount](Self::base_mount), one
    /// record of the table carries that mount's ID, that record is the
    /// whole mount of `own`, and the entry, [judged once
    /// more](Self::answering_at) with [that record's place](Self::mounted_at)
    /// in the place of the canonical name, has a candidate that passes it
    /// by the rules above. That place is the origin of the second
    /// judgment, and it is the place of `base` only where `base` is the
    /// mount's root: for a plain directory inside the mount the table
    /// gives no origin. The mount is read from the `statx` record that
    /// held `base` to its canonical name, so the origin is that of the
    /// directory the lookups were walked from.
    ///
    /// Each judgment holds the table's places against one name of `base`,
    /// its origin: the canonical name for the first, the place the table
    /// prints for the second. A place the walk hands on, the end of a
    /// descent, an absent name or a link, counts as below `base` under the
    /// canonical name or under the judgment's own origin, so the second
    /// judgment counts a place spelled as the table spells the mount, and
    /// a mount that supplies a link there is a candidate. A place that
    /// [`lookups`] keeps under neither name is outside what the candidates
    /// of a judgment hold: where a judgment answers, such a place counts
    /// the entry as covered, under the whole mount as under the admitted
    /// bind. So does, below `proc`, a [task's place link](place_link)
    /// under either name, the canonical name first, and an entry whose own
    /// path spells such a link, or whose resolved end names one, whether
    /// or not the link stands there when the entry is walked. The link at
    /// the base's own spelling is no place outside the base: where the
    /// base is a link, a lookup that passes it came to the directory the
    /// walk starts at when the tie above was read. That holds for the one
    /// link whose place is the base's whole path below the root, taken
    /// from the root as spelled and, where the base is not spelled below
    /// it, from the canonical root. Any other link the
    /// spelling passes, and an absent name at that place, is judged as
    /// every other place is. The entry's own end counts under the
    /// canonical name alone: an entry that resolves to a place under the
    /// table's spelling counts as covered ahead of both judgments.
    ///
    /// A link inside a mount can lead to an uncovered part of `base`. A
    /// mount point therefore counts as above the entry when it is at or
    /// above the entry's resolved path or one of its [`lookups`]: a name
    /// looked up inside a mount is the mount's entry, wherever it leads.
    /// The kernel looks up the names of `base` as spelled ahead of the
    /// entry's, so those are [walked](base_lookups) as the entry's are,
    /// from the thread's root directory or, for a `base` that is not
    /// absolute, from the working directory. Each of their places joins a
    /// judgment where it lies under the canonical name of `base` or under
    /// that judgment's origin, so a mount there that holds a link on the
    /// way to `base` is a candidate for every entry, under the place the
    /// table prints for the base's mount as under the canonical name. A
    /// place above or beside `base` on that way is no place of an entry's
    /// lookup and refuses nothing: the tie above holds `base` as spelled to
    /// the directory the entry's walk starts at, whatever names led there.
    /// An entry whose own walk passes one of those names is judged by that
    /// walk's places, as the paragraph above states. A `base` whose names
    /// cannot be walked to their end counts as covered.
    fn covered(&self, mounts: &Mounts<'_>, base: &Path, own: &str, entry: &Path) -> bool {
        self.answering(mounts, base, own, entry).is_none()
    }

    /// What the rules of [`covered`](Self::covered) accept for `entry`, and `None` where the entry counts as
    /// covered. The cover check hands this out so that a caller which holds the entry's objects can hold each
    /// of them to the mount that answers for the entry, as [`held`](Self::held) does.
    fn answering(
        &self,
        mounts: &Mounts<'_>,
        base: &Path,
        own: &str,
        entry: &Path,
    ) -> Option<Accepted> {
        let resolved = entry.ancestors().find_map(|above| {
            let below = entry.strip_prefix(above).ok()?;
            match fs::symlink_metadata(above) {
                Ok(_) => Some(fs::canonicalize(above).ok().map(|real| real.join(below))),
                // A name below a file is absent as a name below nothing is.
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    ) =>
                {
                    None
                }
                Err(_) => Some(None),
            }
        });
        let resolved = resolved??;
        // The lookup and the mount-point comparison need `base` to
        // canonicalize to `root.join(&named)`, so both use one base directory.
        let (root, named) = self.placed(mounts, base)?;
        let real = root.join(&named);
        let own_base = base == self.sys || base == self.proc;
        if !own_base && fs::canonicalize(base).ok().as_ref() != Some(&real) {
            return None;
        }
        // `real` is a name the table keeps for its life and the walk below
        // starts there, while the read starts at `base` as spelled. A
        // judgment answers for the read only where the two are one
        // directory when this tie is read. A base that names another
        // directory, and an identity the kernel does not report, count as
        // covered.
        let (directory, rooted) = self.base_place(base)?;
        if place_of(&real) != Some(directory) {
            return None;
        }
        // The mount that the base's directory stood on at that one look is the mount ID of its record. A
        // fixture makes no mount: there it is what a case states for the base as spelled, or else the ID
        // the case planted at the base, and the mount the table selects where the case did neither.
        #[cfg(test)]
        let stated = (self.file_nodes || self.root != Path::new("/")).then(|| {
            let stated =
                STOOD.with_borrow_mut(|stated| stated.as_mut().and_then(|stated| stated(base)));
            stated.or(rooted)
        });
        let inside = resolved.strip_prefix(&real).ok()?;
        let (places, left, _) = entry
            .strip_prefix(base)
            .ok()
            .and_then(|below| lookups(root, &real, below))?;
        // The kernel looks up the names of `base` as spelled ahead of the
        // entry's. A base whose names cannot be walked counts as covered.
        let to_base = base_lookups(root, base)?;
        // A judgment with no answer refuses nothing: a place under neither
        // of its names can stand under the next judgment's origin.
        let tasks = base == self.proc;
        // The entry's own names are judged as the walk's places are, and so
        // are the names of the place its path resolves to: a task's link
        // that is absent at the walk can stand at the read.
        let spells = |path: &Path| path.ancestors().any(place_link);
        let names_link = tasks && (entry.strip_prefix(base).is_ok_and(spells) || spells(inside));
        let spelled = (base.strip_prefix(&self.root))
            .or_else(|_| base.strip_prefix(root))
            .ok();
        let judge = |origin: &Path| {
            let mut lookups = Vec::new();
            let mut refused = names_link;
            for (seen, place) in &places {
                // The canonical name first: the walk starts there, and the
                // tie above holds it to the base's own directory.
                let below = place.strip_prefix(&named);
                match below.or_else(|_| place.strip_prefix(origin)) {
                    Ok(below) => {
                        refused |= tasks && matches!(seen, Seen::Link) && place_link(below);
                        lookups.push(below);
                    }
                    // The base as spelled led to the directory the walk
                    // starts at when the tie was read.
                    Err(_) if matches!(seen, Seen::Link) && spelled == Some(place.as_path()) => {}
                    Err(_) => refused = true,
                }
            }
            // A place of the base's own walk joins the judgment under one
            // of the judgment's two names. Under neither it refuses
            // nothing: the names above and beside a base are no part of it.
            for (seen, place) in &to_base {
                let below = place.strip_prefix(&named);
                if let Ok(below) = below.or_else(|_| place.strip_prefix(origin)) {
                    refused |= tasks && matches!(seen, Seen::Link) && place_link(below);
                    lookups.push(below);
                }
            }
            let answering =
                self.answering_at(mounts, base, own, entry, origin, inside, &lookups, left)?;
            Some(answering.filter(|_| !refused))
        };
        // The base is accepted by one observation: the look that gave its directory gave its mount, and
        // that mount is the whole mount the table selected. A later look at the base as spelled fills no
        // part of it.
        let accepted = |(whole, entry): (u64, u64)| {
            let mount = directory.mount;
            #[cfg(test)]
            let mount = stated.map_or(mount, |stated| stated.unwrap_or(whole));
            let base = Place { mount, ..directory };
            (base.mount == whole).then_some(Accepted { base, entry })
        };
        if let Some(answering) = judge(&named) {
            return answering.and_then(accepted);
        }
        // A fixture's base is a plain directory and its table names no
        // mount by an ID of the kernel's, so a case that plants no ID at
        // the base states nothing of the mount there. A test host over a
        // fixture shows the entry to such a case, under no mount's ID.
        #[cfg(test)]
        if self.unplanted(base) {
            return accepted((0, 0));
        }
        // One second pass at the most: an entry it does not pass stays
        // covered. Its origin is the mount whose root the directory held to
        // `real` above is, by the same `statx` record.
        (rooted.and_then(|id| Self::mounted_from(mounts, id, own)))
            .and_then(|place| judge(&place))
            .flatten()
            .and_then(accepted)
    }

    /// [`answering`](Self::answering) with the table's places held against
    /// `named`, a place of `base` relative to the root. `inside` is the
    /// entry's resolved path below `base`. `lookups` holds, relative to
    /// `base`, the end of each descent below it on the way to the entry,
    /// each link and an absent name, and a prefix of one stands for an
    /// earlier place where a name is looked up in that descent.
    /// `None` where no rule refuses the entry and no record of the table,
    /// reached or hidden, stands at or below `named` on that way, so that
    /// no mount there answers for it. `Some(None)` where the entry counts
    /// as covered. Otherwise two mount IDs: that of the whole mount `base`
    /// stands on, and that of the mount that answers for the entry, which
    /// is the same mount or, under the admitted layout, the bind attached
    /// to it. `left` is the report of the entry's
    /// walk that a step of the lookup put it at a place outside `base`,
    /// which refuses the admitted bind as a `..` in the entry's own path
    /// does. The walk of the base's own names makes no such report.
    #[expect(clippy::too_many_arguments)]
    fn answering_at(
        &self,
        mounts: &Mounts<'_>,
        base: &Path,
        own: &str,
        entry: &Path,
        named: &Path,
        inside: &Path,
        lookups: &[&Path],
        left: bool,
    ) -> Option<Option<(u64, u64)>> {
        let table = &mounts.table;
        let initial = named.as_os_str().as_encoded_bytes().first().copied();
        // `Some(at_base)` marks a candidate at or below `base`.
        let mut on_path = Vec::new();
        for (index, mount) in table.iter().enumerate() {
            let at = mount.at;
            // A literal initial byte survives mount-table decoding and path
            // normalization. Dot components and escapes need the full check.
            if let (Some(first), Some(&byte)) =
                (initial, at.trim_start_matches('/').as_bytes().first())
                && !matches!(first, b'.' | b'/')
                && !matches!(byte, b'.' | b'\\')
                && first != byte
            {
                continue;
            }
            let Some(at) = unescaped(at) else {
                continue;
            };
            let at = at.strip_prefix("/").unwrap_or(&at);
            if let Ok(below) = at.strip_prefix(named) {
                if inside.starts_with(below)
                    || lookups.iter().any(|lookup| lookup.starts_with(below))
                {
                    on_path.push((index, Some(below.as_os_str().is_empty())));
                }
            } else if named.starts_with(at) {
                on_path.push((index, None));
            }
        }
        let indices: Vec<usize> = on_path.iter().map(|&(index, _)| index).collect();
        // The lookups follow the spelling of `base` to its canonical name
        // and the entry down from it. The kernel starts an entry that is
        // not absolute at the
        // working directory, and its step up at a `..` to the thread's root
        // directory enters a mount on that directory, whose tree the
        // candidates leave out. This rule reads the entry's own path: the
        // report of the entry's walk on a step in a link's text joins the
        // guard of the admitted bind below and no other rule.
        let strays =
            !entry.is_absolute() || entry.components().any(|part| part == Component::ParentDir);
        if strays && indices.iter().any(|&index| mounts.on_root(index)) {
            return Some(None);
        }
        let hidden = mounts.hidden(&indices);
        let reached: Vec<usize> = (indices.iter().zip(&hidden))
            .filter(|&(_, &hidden)| !hidden)
            .map(|(&index, _)| index)
            .collect();
        if mounts.tied(&reached) {
            return Some(None);
        }
        let candidates: Vec<(usize, bool)> = (on_path.iter().zip(&hidden))
            .filter_map(|(&(index, at_base), &hidden)| Some((index, at_base.filter(|_| !hidden)?)))
            .collect();
        if candidates.is_empty() {
            return (on_path.iter())
                .any(|&(_, at_base)| at_base.is_some())
                .then_some(None);
        }
        let indices: Vec<usize> = candidates.iter().map(|&(index, _)| index).collect();
        Some(match mounts.on_top(&indices) {
            Top::Mount(top) => {
                let at_base = candidates.iter().any(|&(index, at)| index == top && at);
                if at_base {
                    // The mount on top at `base` answers only where parent
                    // links place it above every other candidate.
                    let answers = table[top].whole(own)
                        && mounts.over_each(top, indices.iter().copied())
                        && self.stands_on(base, table[top].id);
                    answers.then_some((table[top].id, table[top].id))
                } else {
                    // The admitted bind is attached to the whole mount at
                    // `base`, the mount `base` must stand on, and answers
                    // for a lookup that stays below `base`.
                    let admitted = base == self.proc
                        && own == "proc"
                        && !strays
                        && !left
                        && mounts.own_sys_bind(&candidates, top, own);
                    (mounts.parent(top))
                        .filter(|&whole| admitted && self.stands_on(base, table[whole].id))
                        .map(|whole| (table[whole].id, table[top].id))
                }
            }
            Top::Ambiguous | Top::Absent => None,
        })
    }

    /// The place, relative to the root as the table names places, of the
    /// whole mount of `own` whose root `base` as spelled is. `None` where
    /// `base` is [no mount's root that can be read](Self::base_mount),
    /// where no record of the table or more than one carries the mount's
    /// ID, and where the record that carries it is no
    /// [whole](Mount::whole) mount of `own`: `base` is then the root of a
    /// mount of another kind, of a bind of a subtree, or of a `proc` whose
    /// superblock options name `subset=`.
    ///
    /// The mount's ID is read now and held against a record of a table
    /// read earlier, with no handle kept on the mount between the two
    /// reads. The comparison therefore assumes that no mount was released
    /// and another placed at its ID in between.
    fn mounted_at(&self, mounts: &Mounts<'_>, base: &Path, own: &str) -> Option<PathBuf> {
        let id = self.base_mount(base)?;
        Self::mounted_from(mounts, id, own)
    }

    /// [`mounted_at`](Self::mounted_at) for the mount whose ID is `id`: the
    /// place of the one record of the table that carries `id`, where that
    /// record is the [whole](Mount::whole) mount of `own`.
    fn mounted_from(mounts: &Mounts<'_>, id: u64, own: &str) -> Option<PathBuf> {
        let mut carrying = mounts.table.iter().filter(|mount| mount.id == id);
        let (Some(mount), None) = (carrying.next(), carrying.next()) else {
            return None;
        };
        let at = unescaped(mount.at).filter(|_| mount.whole(own))?;
        Some(at.strip_prefix("/").unwrap_or(&at).to_owned())
    }

    /// The ID of the mount whose root `base` as spelled is, the mount a
    /// read through `base` starts on: one `statx` on that spelling, which
    /// gives the mount ID [`stands_on`](Self::stands_on) holds a record's
    /// ID against and the [mount-root attribute](mount_root). `None` where
    /// the call fails or reports no mount ID, where it does not report the
    /// attribute, and where `base` is a plain directory inside its mount.
    fn base_mount(&self, base: &Path) -> Option<u64> {
        // A fixture makes no mount, so a case's plant at a base states
        // both: the ID of a mount, and that the base is its root.
        #[cfg(test)]
        if self.file_nodes || self.root != Path::new("/") {
            let planted = fs::read_to_string(base.join(PLANTED_BASE)).ok()?;
            return planted.trim_end().parse().ok();
        }
        let spelled = CString::new(base.as_os_str().as_bytes()).ok()?;
        mount_id(libc::AT_FDCWD, &spelled, 0).and_then(|found| mount_root(&found))
    }

    /// What one `statx` on `base` as spelled tells [`covered`](Self::covered)
    /// of the directory a read through `base` starts at: its [`Place`], and
    /// the ID of the mount whose root it is, as
    /// [`base_mount`](Self::base_mount) reads it. Both come from one record,
    /// so the mount is the one the directory of that place is the root of.
    /// `None` where the call fails or reports no mount ID or no inode: the
    /// directory judgment needs the whole place, where the mount's ID alone
    /// serves `base_mount`.
    fn base_place(&self, base: &Path) -> Option<(Place, Option<u64>)> {
        let spelled = CString::new(base.as_os_str().as_bytes()).ok()?;
        let found = mount_id(libc::AT_FDCWD, &spelled, 0)?;
        let place = Place::read(&found).ok()?;
        // A fixture makes no mount: the place is its directory's own, and
        // the mount is the one a case plants at the base.
        #[cfg(test)]
        if self.file_nodes || self.root != Path::new("/") {
            return Some((place, self.base_mount(base)));
        }
        Some((place, mount_root(&found)))
    }

    /// Whether this is a test host over a fixture whose case planted no
    /// mount ID at `base`.
    #[cfg(test)]
    fn unplanted(&self, base: &Path) -> bool {
        let planted = fs::read_to_string(base.join(PLANTED_BASE));
        (self.file_nodes || self.root != Path::new("/"))
            && planted.is_err_and(|unplanted| unplanted.kind() == io::ErrorKind::NotFound)
    }

    /// `whole` checks whether `own` is mounted at `base` whole: with mount
    /// root `/` and, for a `proc`, with no `subset=` among the superblock
    /// options of its record. That is the whole file system, so an entry
    /// that no mount [covers](Self::shown) is absent at the corresponding
    /// path in `own`. Under `subset=pid` the root of a `proc` holds the
    /// task directories and the links `self` and `thread-self` alone.
    /// The mount [on top](Mounts::on_top) at `base` answers only where
    /// parent links [place it above](Mounts::over_each) every other mount
    /// path lookup reaches there: a mount that the order of the table's
    /// records alone places on top certifies nothing.
    pub(super) fn whole(&self, mounts: &Mounts<'_>, base: &Path, own: &str) -> Option<u64> {
        let (_, named) = self.placed(mounts, base)?;
        let relative =
            |at: &str| unescaped(at).map(|at| at.strip_prefix("/").unwrap_or(&at).to_owned());
        let table = &mounts.table;
        let on_path: Vec<usize> = (0..table.len())
            .filter(|&index| relative(table[index].at).is_some_and(|at| named.starts_with(at)))
            .collect();
        let hidden = mounts.hidden(&on_path);
        let reached: Vec<usize> = (on_path.iter().zip(&hidden))
            .filter(|&(_, &hidden)| !hidden)
            .map(|(&index, _)| index)
            .collect();
        if mounts.tied(&reached) {
            return None;
        }
        let at: Vec<usize> = (reached.iter())
            .filter(|&&index| relative(table[index].at).as_deref() == Some(named.as_path()))
            .copied()
            .collect();
        match mounts.on_top(&at) {
            Top::Mount(top)
                if table[top].whole(own) && mounts.over_each(top, at.iter().copied()) =>
            {
                Some(table[top].id)
            }
            _ => None,
        }
    }

    /// `placed` returns the resolved [`root`](Self::root) and the path of
    /// `base`, which is [`sys`](Self::sys), [`proc`](Self::proc) or a path
    /// below one of them, relative to that root, where the mount table names
    /// mount points. `placed` resolves links in the root and both bases once
    /// for `mounts`. `None` when the root or a base cannot be resolved, a
    /// base resolves outside the root, or `base` lies under neither base.
    fn placed<'m>(&self, mounts: &'m Mounts<'_>, base: &Path) -> Option<(&'m Path, PathBuf)> {
        let [root, sys, proc] = &mounts.bases;
        let root = (root.get_or_init(|| fs::canonicalize(&self.root).ok())).as_deref()?;
        let inside = |cell: &'m OnceCell<Option<PathBuf>>, base: &Path| {
            let real = || {
                Some(
                    fs::canonicalize(base)
                        .ok()?
                        .strip_prefix(root)
                        .ok()?
                        .to_owned(),
                )
            };
            cell.get_or_init(real).as_deref()
        };
        let named = match base.strip_prefix(&self.proc) {
            Ok(below) => inside(proc, &self.proc)?.join(below),
            Err(_) => inside(sys, &self.sys)?.join(base.strip_prefix(&self.sys).ok()?),
        };
        Some((root, named))
    }

    /// The character devices that carry commands to `namespace`: its
    /// controller's `nvme<c>`, which takes I/O commands for a namespace by
    /// its ID, and the namespace's generic device `ng<c>n<n>` on a kernel
    /// that registers one under the controller. Each is identified by the
    /// number its sysfs `dev` attribute states, so every node of the device
    /// is the one the walk matches, whatever file sits at its `/dev` path.
    ///
    /// # Errors
    ///
    /// `Unverifiable("devices")` when `namespace` is not `nvme<c>n<n>`, the
    /// controller lists no readable entry of that name, the
    /// generic device's sysfs entry cannot be read, or is absent where a
    /// mount of `mounts` [may hide](Self::shown) it, or the `dev`
    /// attribute of the controller, or of a registered generic device, is
    /// unreadable or not `major:minor`.
    fn character_nodes(
        &self,
        namespace: &str,
        mounts: &Mounts<'_>,
    ) -> Result<Vec<Node>, IdentityError> {
        const UNVERIFIABLE: IdentityError = IdentityError::Unverifiable("devices");
        let (controller, generic) = character_names(namespace).ok_or(UNVERIFIABLE)?;
        let controller = self.sys.join("class/nvme").join(controller);
        // A generic device stands beside its namespace, so its absence under
        // the controller is evidence only when the controller lists the
        // namespace.
        self.judged(mounts, "devices", &controller.join(namespace))
            .and_then(fs::symlink_metadata)
            .map_err(|_| UNVERIFIABLE)?;
        let registered = controller.join(generic);
        let mut entries = vec![controller];
        match self
            .judged(mounts, "devices", &registered)
            .and_then(fs::symlink_metadata)
        {
            Ok(_) => entries.push(registered),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(UNVERIFIABLE),
        }
        let identified = |entry: &PathBuf| -> Option<Node> {
            let number = entry.join("dev");
            let number = self.judged(mounts, "devices", &number).ok()?;
            // A fixture's devices are regular files, identified at the
            // path under `dev` that carries the sysfs entry's name.
            #[cfg(test)]
            if self.file_nodes {
                return Self::node(&self.dev.join(entry.file_name()?));
            }
            let (major, minor) = Self::read(number).as_deref().and_then(device_number)?;
            Some(Node::Device {
                block: false,
                major,
                minor,
            })
        };
        entries
            .iter()
            .map(identified)
            .collect::<Option<_>>()
            .ok_or(UNVERIFIABLE)
    }

    /// Whether an enabled passthrough subsystem of the kernel's NVMe target
    /// forwards to `namespace`'s controller. A passthrough takes the
    /// controller inside the kernel and sends it every remote host's
    /// commands, so the namespace gains no holder, no exclusive claim, no
    /// mount or swap line and no descriptor in any process. Configfs lists
    /// each subsystem under `kernel/config/nvmet/subsystems/<nqn>` in sysfs,
    /// with `passthru/enable` and, in `passthru/device_path`, the path the
    /// passthrough was configured with, which can be any node of the
    /// controller's character device. The kernel opens that path where the
    /// writer resolves it, in the writer's mount namespace and root, and
    /// keeps no other record of the controller it took, so the path read
    /// here can name a different node, or none, while the passthrough holds
    /// the namespace's controller. Configfs mounts at any directory, so the
    /// listing is read under each directory
    /// [`configfs_dirs`](Self::configfs_dirs) names for `mounts`, the mount
    /// table. The controller of a namespace
    /// [`resolve`](Self::resolve) accepts is the one whose name precedes the
    /// namespace's `n<id>`. A directory with no such listing passes nothing
    /// through.
    ///
    /// A passthrough takes a controller only after writes to its `enable`
    /// and `device_path`, and a subsystem appears only by an entry made in
    /// the listing, so the pass watches the listing and each subsystem's
    /// `passthru` directory from before it reads them. The answer comes
    /// with that pass, which answers for every such change made since.
    ///
    /// # Errors
    ///
    /// `Unverifiable("targets")` when a `configfs` mount's directory field
    /// contains a malformed escape, a subsystem listing that exists,
    /// an existing `enable` or an enabled passthrough's `device_path` is
    /// unreadable, or an existing `passthru` directory cannot be watched,
    /// or when an enabled passthrough's path is neither the
    /// controller's `/dev` path nor a node of the controller here, so the
    /// controller it forwards to is unknown.
    fn passed_through<'a>(
        &self,
        namespace: &str,
        dirs: &[Pinned],
        changes: &'a Changes,
    ) -> Result<(bool, Pass<'a>), IdentityError> {
        let unverifiable = || IdentityError::Unverifiable("targets");
        let changes = changes.pass().map_err(|_| unverifiable())?;
        let field = |path: PathBuf| match fs::read_to_string(path) {
            Ok(text) => Ok(Some(text.trim_end_matches('\n').to_owned())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(unverifiable()),
        };
        let controller = namespace
            .rsplit_once('n')
            .filter(|(controller, id)| {
                !controller.is_empty() && !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
            })
            .map(|(controller, _)| controller);
        for configfs in dirs {
            let listing = configfs.join("nvmet/subsystems");
            let subsystems = match changes.watch(&listing).and_then(|()| fs::read_dir(listing)) {
                Ok(subsystems) => subsystems,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => return Err(unverifiable()),
            };
            for subsystem in subsystems {
                let passthru = subsystem
                    .map_err(|_| unverifiable())?
                    .path()
                    .join("passthru");
                match changes.watch(&passthru) {
                    Ok(()) => {}
                    // A kernel built without passthrough gives a subsystem no such directory.
                    Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                    Err(_) => return Err(unverifiable()),
                }
                if field(passthru.join("enable"))?.as_deref() != Some("1") {
                    continue;
                }
                let path = field(passthru.join("device_path"))?.ok_or_else(unverifiable)?;
                let controller = controller.ok_or_else(unverifiable)?;
                // The kernel prints the path as configured; `/dev/<controller>`
                // names the controller whether or not this process can see it.
                if path == format!("/dev/{controller}") {
                    return Ok((true, changes));
                }
                let forwarded = Self::node(&self.under_root(Path::new(&path)));
                let own = Self::node(&self.dev.join(controller));
                // The kernel opened the path where its writer resolved it, so
                // a different node here does not show another controller.
                if forwarded.is_none() || forwarded != own {
                    return Err(unverifiable());
                }
                return Ok((true, changes));
            }
        }
        Ok((false, changes))
    }

    /// The node the kernel records as the backing file of loop device
    /// `name`, from `LOOP_GET_STATUS64` on its node in [`dev`](Self::dev):
    /// the block device the file is the node of, or else the file by its
    /// filesystem and inode. The kernel takes these from the open backing
    /// file, whatever path names it. The node opened must be the block
    /// device `sys/block/<name>/dev` names. On a host with `file_nodes`
    /// set, the loop device's node is a hard link of its backing file and
    /// stands in for the record.
    ///
    /// `None` when the node cannot be opened or is not that block device,
    /// the device number is unreadable, or the request fails, as it does
    /// once the loop device is no longer configured.
    fn loop_record(&self, mounts: &Mounts<'_>, name: &OsStr) -> Option<Node> {
        let path = self.dev.join(name);
        let number = self.sys.join("block").join(name).join("dev");
        let number = self.judged(mounts, "loops", &number).ok()?;
        #[cfg(test)]
        if self.file_nodes {
            return Self::node(&path);
        }
        let number = Self::read(number).as_deref().and_then(device_number)?;
        // `O_NONBLOCK` keeps a FIFO substituted at the node path from blocking the open.
        let device = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
            .ok()?;
        if !block_device(&device.metadata().ok()?, number) {
            return None;
        }
        let mut info = MaybeUninit::<LoopInfo>::zeroed();
        // SAFETY: `info` is writable for one `loop_info64` record, for the
        // call's duration, on a descriptor `device` owns.
        let result =
            unsafe { libc::ioctl(device.as_raw_fd(), LOOP_GET_STATUS64, info.as_mut_ptr()) };
        if result != 0 {
            return None;
        }
        // SAFETY: every `LoopInfo` field accepts every bit pattern. Zeroing initializes every field,
        // and `device`, `inode` and `rdevice` stay `0` until the request overwrites them.
        let info = unsafe { info.assume_init() };
        Some(if info.rdevice == 0 {
            Node::File {
                major: libc::major(info.device),
                minor: libc::minor(info.device),
                inode: info.inode,
            }
        } else {
            Node::Device {
                block: true,
                major: libc::major(info.rdevice),
                minor: libc::minor(info.rdevice),
            }
        })
    }

    /// Refuses while the pNFS block layout client's module is in use, and
    /// reports whether the module is present.
    /// `blocklayoutdriver` opens the block devices its servers' layouts name
    /// inside the kernel with no holder, so such a device gains no holder
    /// link, no exclusive claim and no descriptor in any process, and the
    /// mount table names the NFS export. The kernel lists those devices
    /// nowhere, so no namespace is shown unused while an NFS mount uses the
    /// driver. Each such mount holds a reference on the module, which
    /// `sys/module/blocklayoutdriver/refcnt` counts. A driver built into
    /// the kernel has no entry under `sys/module`, since it declares no
    /// parameter and no version, and no count of its mounts; the kernel's
    /// symbol table lists its symbols with no module name. So `Ok(false)`,
    /// for a host without the module, leaves the answer to
    /// [`ImageSymbols`]: a host with neither the module nor the built-in
    /// driver has no such mount.
    ///
    /// # Errors
    ///
    /// `Unverifiable("layouts")` when another mount of `mounts`
    /// [covers](Self::shown) the module's count, when the count is
    /// above zero, or when the module is present and its count is
    /// unreadable or not a decimal.
    fn layout_module_idle(&self, mounts: &Mounts<'_>) -> Result<bool, IdentityError> {
        let module = self.sys.join("module/blocklayoutdriver");
        let count = module.join("refcnt");
        let count = (self.judged(mounts, "layouts", &count))
            .map_err(|_| IdentityError::Unverifiable("layouts"))?;
        if matches!(fs::symlink_metadata(&module), Err(error) if error.kind() == io::ErrorKind::NotFound)
        {
            return Ok(false);
        }
        // The kernel prints the count of a module being unloaded as -1.
        Self::read(count)
            .and_then(|count| count.parse::<i64>().ok())
            .filter(|&count| count <= 0)
            .map(|_| true)
            .ok_or(IdentityError::Unverifiable("layouts"))
    }

    /// The name of every block device the RNBD server exports. The server
    /// opens an exported device inside the kernel without an exclusive
    /// claim, for its remote clients to read and write, so the device gains
    /// no holder, no mount or swap line and no descriptor in any process.
    /// Sysfs lists each exported device by its block device name under
    /// `class/rnbd-server/ctl/devices` while a client session maps it. A
    /// host without the server module has no such listing and exports
    /// nothing.
    ///
    /// The listing is not read at one instant: sysfs returns it in name-hash
    /// order and resumes after the last name it returned, so an export
    /// created during a reading lists behind the reading whenever its hash is
    /// lower, and an export moved from a device not yet listed to one already
    /// listed is in no single reading. The server sends no uevent when it
    /// adds or removes an export, so no counter brackets a reading. The
    /// listing is read until two readings in a row name the same exports, at
    /// most [`RNBD_PASSES`] times, and every export any reading names is
    /// returned. A reading that missed a moved export lacks the export the
    /// next reading lists, unless the export moves again during that reading
    /// too, so a reading that missed one is read again.
    ///
    /// # Errors
    ///
    /// `Unverifiable("rnbd")` when another mount of `mounts`
    /// [covers](Self::shown) the listing, when the listing exists
    /// and is unreadable, or when no two readings in a row named the same
    /// exports.
    fn rnbd_exports(&self, mounts: &Mounts<'_>) -> Result<Vec<OsString>, IdentityError> {
        let unverifiable = |_| IdentityError::Unverifiable("rnbd");
        let listing = self.sys.join("class/rnbd-server/ctl/devices");
        let listing = (self.judged(mounts, "rnbd", &listing))
            .map_err(|_| IdentityError::Unverifiable("rnbd"))?;
        let reading = || -> Result<BTreeSet<OsString>, IdentityError> {
            match fs::read_dir(listing) {
                Ok(entries) => entries
                    .map(|entry| Ok(entry?.file_name()))
                    .collect::<io::Result<_>>()
                    .map_err(unverifiable),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeSet::new()),
                Err(error) => Err(unverifiable(error)),
            }
        };
        let mut previous = reading()?;
        let mut exports = previous.clone();
        for _pass in 1..RNBD_PASSES {
            let next = reading()?;
            if next == previous {
                return Ok(exports.into_iter().collect());
            }
            exports.extend(next.iter().cloned());
            previous = next;
        }
        Err(IdentityError::Unverifiable("rnbd"))
    }

    /// The device of each OCFS2 disk heartbeat region, by the name configfs
    /// prints in `cluster/<cluster>/heartbeat/<region>/dev`. The region opens
    /// its device inside the kernel without an exclusive claim, after which
    /// the tool that started it closes its descriptor, and its heartbeat
    /// thread reads and writes the device whether or not a volume is mounted
    /// from it. A region with no device prints nothing. The listing is read
    /// under each directory [`configfs_dirs`](Self::configfs_dirs) names for
    /// `mounts`. A directory with no cluster listing has no region.
    ///
    /// The regions are read one after another, so a device moved from a
    /// region not yet read to one already read is in no single pass. A
    /// region gains a device only by a write to its `dev`, and a region or a
    /// cluster appears only by an entry made in its parent, so each pass
    /// watches every directory it lists and every region it reads for such
    /// a change, from before it reads them, and a pass is returned only when
    /// it ends with none reported. A pass a change was reported in is read
    /// again, at most [`HEARTBEAT_PASSES`] in all. The devices come with the
    /// pass they were read in, which answers for changes made after it.
    ///
    /// # Errors
    ///
    /// `Unverifiable("heartbeats")` when a `configfs` mount's directory field
    /// contains a malformed escape, when the reports of
    /// `changes` cannot be read, when the kernel does not tell whether a
    /// directory a pass found absent is absent now, when a change was
    /// reported in every pass, or as
    /// [`heartbeat_devices_under`](Self::heartbeat_devices_under) refuses.
    fn heartbeat_devices<'a>(
        &self,
        dirs: &[Pinned],
        changes: &'a Changes,
    ) -> Result<(Vec<String>, Pass<'a>), IdentityError> {
        let unverifiable = |_| IdentityError::Unverifiable("heartbeats");
        for _pass in 0..HEARTBEAT_PASSES {
            let pass = changes.pass().map_err(unverifiable)?;
            let mut devices = Vec::new();
            for configfs in dirs {
                Self::heartbeat_devices_under(configfs, &pass, &mut devices)?;
            }
            if pass.still().map_err(unverifiable)? {
                return Ok((devices, pass));
            }
        }
        Err(IdentityError::Unverifiable("heartbeats"))
    }

    /// Appends to `devices` the device of each heartbeat region listed under
    /// `configfs`, one configfs mount, each listing and each region's `dev`
    /// read after `changes` began to watch its directory.
    ///
    /// # Errors
    ///
    /// `Unverifiable("heartbeats")` when a cluster listing exists and it,
    /// a cluster's region listing or a region's device entry is unreadable,
    /// or one of their directories cannot be watched.
    fn heartbeat_devices_under(
        configfs: &Path,
        changes: &Pass<'_>,
        devices: &mut Vec<String>,
    ) -> Result<(), IdentityError> {
        let unverifiable = |_| IdentityError::Unverifiable("heartbeats");
        let absent = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
        let listing = configfs.join("cluster");
        let clusters = match changes.watch(&listing).and_then(|()| fs::read_dir(listing)) {
            Ok(clusters) => clusters,
            Err(error) if absent(&error) => return Ok(()),
            Err(error) => return Err(unverifiable(error)),
        };
        for cluster in clusters {
            let regions = cluster.map_err(unverifiable)?.path().join("heartbeat");
            changes.watch(&regions).map_err(unverifiable)?;
            for region in fs::read_dir(regions).map_err(unverifiable)? {
                let region = region.map_err(unverifiable)?.path();
                // The heartbeat directory holds the cluster's heartbeat settings as files beside its regions.
                match changes
                    .watch(&region)
                    .and_then(|()| fs::read_to_string(region.join("dev")))
                {
                    Ok(device) => {
                        let device = device.strip_suffix('\n').unwrap_or(&device);
                        if !device.is_empty() {
                            devices.push(device.to_owned());
                        }
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                        ) => {}
                    Err(error) => return Err(unverifiable(error)),
                }
            }
        }
        Ok(())
    }

    /// Whether a host with `file_nodes` set claims `opened`: a regular file
    /// with the filesystem and inode of `resolved`, on the filesystem whose
    /// device number is `number`.
    #[cfg(test)]
    fn fixture_claim(&self, opened: &fs::Metadata, resolved: Node, number: (u32, u32)) -> bool {
        let filesystem = (libc::major(opened.dev()), libc::minor(opened.dev()));
        let node = Node::File {
            major: filesystem.0,
            minor: filesystem.1,
            inode: opened.ino(),
        };
        self.file_nodes && opened.file_type().is_file() && node == resolved && filesystem == number
    }
}

/// One check's read of the kernel's symbol table for the pNFS block layout
/// driver built into the kernel's own image. The image lists the same
/// symbols for as long as the kernel runs, so one check reads the table at
/// most once, for the first layout reading that finds no module, and every
/// later reading takes that answer. The read is megabytes of text, so
/// [`begin`](Self::begin) starts it on a thread of its own, where it runs
/// beside the check's other readings until one needs its answer.
struct ImageSymbols {
    /// The symbol table's path, `proc/kallsyms`.
    table: PathBuf,
    /// The read [`begin`](Self::begin) started, until its answer is taken.
    ahead: Cell<Option<JoinHandle<Option<bool>>>>,
    /// Whether a layout reading called [`begin`](Self::begin).
    begun: Cell<bool>,
    /// Whether the image lists the driver; `None` inside for a table that
    /// is unreadable or holds bytes outside UTF-8.
    built_in: OnceCell<Option<bool>>,
}

impl ImageSymbols {
    fn of(table: PathBuf) -> Self {
        Self {
            table,
            ahead: Cell::new(None),
            begun: Cell::new(false),
            built_in: OnceCell::new(),
        }
    }

    /// Starts the read for a layout reading on a host without the module.
    /// When the thread fails to start, the first call that needs the answer
    /// reads the table.
    fn begin(&self) {
        self.begun.set(true);
        let table = self.table.clone();
        let read = thread::Builder::new().spawn(move || built_in_layout_driver(&table));
        self.ahead.set(read.ok());
    }

    /// Refuses a kernel whose image holds the driver, waiting for the read
    /// [`begin`](Self::begin) started or reading the table now.
    ///
    /// # Errors
    ///
    /// `Unverifiable("layouts")` when the symbol table lists the built-in
    /// driver or is unreadable.
    ///
    /// # Panics
    ///
    /// With the panic of the thread that read the table.
    fn lists_no_driver(&self) -> Result<(), IdentityError> {
        let built_in = self.built_in.get_or_init(|| match self.ahead.take() {
            Some(ahead) => ahead
                .join()
                .unwrap_or_else(|panic| panic::resume_unwind(panic)),
            None => built_in_layout_driver(&self.table),
        });
        built_in
            .filter(|built_in| !built_in)
            .map(drop)
            .ok_or(IdentityError::Unverifiable("layouts"))
    }

    /// The verdict of the layout reading that called
    /// [`begin`](Self::begin); `Ok` before any reading has called it.
    ///
    /// # Errors
    ///
    /// As [`lists_no_driver`](Self::lists_no_driver).
    ///
    /// # Panics
    ///
    /// As [`lists_no_driver`](Self::lists_no_driver).
    fn settle(&self) -> Result<(), IdentityError> {
        if self.begun.get() {
            self.lists_no_driver()
        } else {
            Ok(())
        }
    }
}

/// Whether the kernel's symbol table at `table` lists the pNFS block layout
/// driver's `bl_alloc_deviceid_node` as a symbol of the kernel's own image,
/// or `None` when the table is unreadable or holds bytes outside UTF-8. A
/// symbol of a loaded module carries the module's name as a fourth field; a
/// built-in driver's has three. The table holds a line for each symbol the
/// kernel records, so only the lines that hold the symbol's name are split
/// into fields.
fn built_in_layout_driver(table: &Path) -> Option<bool> {
    const SYMBOL: &str = "bl_alloc_deviceid_node";
    let mut symbols = Vec::new();
    Host::stream(table, |chunk| symbols.extend_from_slice(chunk))?;
    let symbols = std::str::from_utf8(&symbols).ok()?.trim();
    Some(
        memchr::memmem::find_iter(symbols.as_bytes(), SYMBOL).any(|at| {
            let start = symbols[..at].rfind('\n').map_or(0, |end| end + 1);
            let line = symbols[start..].split('\n').next().unwrap_or_default();
            let mut fields = line.split_ascii_whitespace().skip(2);
            fields.next() == Some(SYMBOL) && fields.next().is_none()
        }),
    )
}

/// The controller `nvme<c>` and the generic device `ng<c>n<n>` of the
/// namespace `nvme<c>n<n>`, or `None` for another name. For a namespace
/// that sysfs lists under its controller, the kernel uses the controller
/// number in all three names and the namespace number in both namespace
/// device names. Both numbers must use canonical decimal spelling and fit
/// in an `i32`, and the namespace number must be at least 1.
fn character_names(namespace: &str) -> Option<(String, String)> {
    let numbers = namespace.strip_prefix("nvme")?;
    let (controller, id) = numbers.split_once('n')?;
    let spelled = |digits: &str| canonical_number::<i32>(digits.as_bytes());
    (spelled(controller).is_some() && spelled(id).is_some_and(|id| id >= 1))
        .then(|| (format!("nvme{controller}"), format!("ng{numbers}")))
}

/// `configfs_mounts` returns each `configfs` record's table index, mount
/// point as written, and covered status. A mount is uncovered when its root
/// is `/` and it is [on top](Mounts::on_top) among the mounts that path
/// lookup reaches at prefixes of its mount point. Lookup at that mount point
/// reaches the configfs root.
fn configfs_mounts<'a>(mounts: &Mounts<'a>) -> Option<Vec<(usize, &'a str, bool)>> {
    let table = &mounts.table;
    let configfs = table.iter().enumerate();
    let configfs = configfs.filter(|(_, mount)| mount.kind == "configfs");
    let listed = configfs.map(|(at, mount)| {
        let on_path = (0..table.len())
            .filter(|&other| mount.point().starts_with(table[other].point()))
            .collect::<Vec<_>>();
        let hidden = mounts.hidden(&on_path);
        let shown: Vec<usize> = (on_path.iter().zip(&hidden))
            .filter(|&(_, &hidden)| !hidden)
            .map(|(&index, _)| index)
            .collect();
        let covered = match mounts.on_top(&shown) {
            Top::Ambiguous => return None,
            Top::Mount(top) => !mount.whole("configfs") || top != at,
            Top::Absent => true,
        };
        Some((at, mount.at, covered))
    });
    listed.collect()
}

/// What the cover check accepted for an entry it shows, as [`Host::answering`] hands it out: the place of the
/// base, and the mount that answers.
#[derive(Clone, Copy, Debug)]
struct Accepted {
    /// The directory of the base as spelled and the mount it stands on, by the one `statx` that held the
    /// directory to the base's canonical name. The mount is the whole mount the table selected for the base:
    /// the judgment accepts no base whose one look shows another.
    base: Place,
    /// The ID of the mount that answers for the entry: the whole mount, or under the admitted layout the bind
    /// of its `sys` directory.
    entry: u64,
}

impl Accepted {
    /// Whether the walk whose entries `looks` are, in the walk's order, is the one this judgment accepted.
    /// `from` is the entry at which the walk resolved the base as spelled. That entry's device, inode and
    /// mount, from one look, are those of the accepted [place](Self::base), and every entry the walk took
    /// behind it stands on the mount that answers for the entry. Nothing searches the walk for the
    /// directory: an entry ahead of `from` is no part of the comparison, whatever it is, and an entry behind
    /// it on another mount refuses the walk. A directory that a mount covers is that mount's root, a link
    /// that a mount supplies is that mount's object, whatever place its text leads to, and a text that leads
    /// above the base takes the walk through a directory of another mount. An object of a test's fixture
    /// that its case states no mount for stands where the rule accepted, since a fixture makes no mount.
    fn holds(&self, looks: &[Look], from: usize) -> bool {
        let on = |mount: u64| move |stood: Option<u64>| stood.is_none_or(|stood| stood == mount);
        let (object, stood) = looks[from];
        object == (self.base.dev, self.base.ino)
            && on(self.base.mount)(stood)
            && (looks[from + 1..].iter()).all(|&(_, stood)| on(self.entry)(stood))
    }
}

/// One look at an object that the walk of a held read keeps: its device and inode, and the ID of the mount it
/// stands on, all by the walk's one `statx` of the descriptor it opened. `None` stands for an object of a
/// test's fixture that its case states no mount for.
type Look = ((u64, u64), Option<u64>);

struct Pinned {
    held: File,
    path: PathBuf,
    at: PathBuf,
    id: Option<u64>,
}

impl std::ops::Deref for Pinned {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

#[repr(C)]
struct OpenHow {
    flags: u64,
    mode: u64,
    resolve: u64,
}

fn beneath(root: &File, at: &Path) -> io::Result<File> {
    let path = CString::new(at.as_os_str().as_bytes())?;
    let how = OpenHow {
        flags: u64::try_from(libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC)
            .map_err(io::Error::other)?,
        mode: 0,
        resolve: libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS,
    };
    let (path, how) = (path.as_ptr(), &raw const how);
    let (path, how) = (
        path.expose_provenance() as Word,
        how.expose_provenance() as Word,
    );
    let size = size_of::<OpenHow>() as Word;
    // SAFETY: `openat2` takes the descriptor, which the borrow of `root`
    // keeps open, and the size by value. It reads the NUL-terminated string
    // at the path's address and `size` bytes at the address of `how`, one
    // `open_how` record. Both stay alive and unchanged across the call, and
    // `openat2` treats both buffers as read-only.
    let words = [Word::from(root.as_raw_fd()), path, how, size, 0, 0];
    let opened = unsafe { raw(libc::SYS_openat2, words) };
    if opened < 0 {
        return Err(io::Error::last_os_error());
    }
    let opened = RawFd::try_from(opened).map_err(io::Error::other)?;
    // SAFETY: a non-negative result is a descriptor the kernel opened for
    // this call, which nothing else owns.
    Ok(unsafe { File::from_raw_fd(opened) })
}

/// The `statx` record of `path`, taken from `at`, where the kernel reports
/// the file's mount ID. The call asks for the inode beside it, which a
/// [`Place`] read from the record needs. In a unit-test build the record
/// loses the mask bits a case withholds on its own thread, as a held
/// directory's does, and stands for a kernel that does not report them. A
/// case that spares records there, by the count `SPARED`, gets that many
/// whole first, so the bits are lost from a later read of one call alone.
fn mount_id(at: RawFd, path: &CStr, flags: libc::c_int) -> Option<libc::statx> {
    let mut found = MaybeUninit::<libc::statx>::zeroed();
    // SAFETY: `path` is NUL-terminated and `found` is writable for one
    // `statx` record.
    let result = unsafe {
        libc::statx(
            at,
            path.as_ptr(),
            flags,
            libc::STATX_MNT_ID | libc::STATX_INO,
            found.as_mut_ptr(),
        )
    };
    if result != 0 {
        return None;
    }
    // SAFETY: the record is plain integers and every byte of it is
    // initialized to zero ahead of the call.
    let found = unsafe { found.assume_init() };
    #[cfg(test)]
    let found = {
        let mut found = found;
        match SPARED.get() {
            0 => found.stx_mask &= !super::held_directory::UNREPORTED.get(),
            spared => SPARED.set(spared - 1),
        }
        found
    };
    (found.stx_mask & libc::STATX_MNT_ID != 0).then_some(found)
}

/// The [`Place`] of the directory `path` names, links followed: its mount
/// ID and its inode, by one `statx`. `None` where the call fails or the
/// kernel reports no mount ID or no inode.
fn place_of(path: &Path) -> Option<Place> {
    let spelled = CString::new(path.as_os_str().as_bytes()).ok()?;
    Place::read(&mount_id(libc::AT_FDCWD, &spelled, 0)?).ok()
}

/// The ID of the mount whose root the file of `found` is: the record's
/// mount ID where the kernel reports that ID, reports the mount-root
/// attribute and sets it. `None` for a file that is no mount's root, for a
/// record whose attribute mask lacks the bit, and for a record whose mask
/// lacks the mount ID: an attribute the kernel does not report is read
/// neither as a root nor as no root, and an ID it does not report is no
/// mount's.
pub(super) fn mount_root(found: &libc::statx) -> Option<u64> {
    let root = u64::try_from(libc::STATX_ATTR_MOUNT_ROOT).ok()?;
    let identified = found.stx_mask & libc::STATX_MNT_ID != 0;
    let reported = found.stx_attributes_mask & root != 0;
    (identified && reported && found.stx_attributes & root != 0).then_some(found.stx_mnt_id)
}

/// Whether `opened` is a block device whose device number is `number`.
fn block_device(opened: &fs::Metadata, number: (u32, u32)) -> bool {
    opened.file_type().is_block_device()
        && (libc::major(opened.rdev()), libc::minor(opened.rdev())) == number
}

/// The kernel follows at most this many symbolic links while it resolves one
/// path and returns `ELOOP` at the next one.
pub(super) const LINKS_FOLLOWED: u32 = 40;

/// The places of one walk as [`lookups`] keeps them: each relative to the
/// root, with what the walk saw there.
type Places = Vec<(Seen, PathBuf)>;

/// The places where a name is looked up on the way of `below`, a path
/// walked from `start`, as [`walk_names`] hands them on: each with what
/// the walk saw there, a name or a link, and relative to `root` as the
/// mount table names places. For an entry, `start` is the canonical name
/// of its base and `below` the entry's path below it; [`base_lookups`]
/// walks a base's own spelling from the place the kernel starts it at. A
/// place outside `start` is kept, since [`Host::covered`] holds each place
/// against both names of the base. A place outside `root` has no name in
/// the table and is left out. Two flags stand beside the places. The
/// first is the walk's report that a parent step, or the absolute text of
/// a followed link, put it at a place outside `start`. The second is
/// whether the walk reached the end of `below`: an absent name ends it
/// ahead of that, with the places up to the name.
///
/// `None` where the walk gives none: reading a name or a link fails, or it
/// follows more than [`LINKS_FOLLOWED`] links.
fn lookups(root: &Path, start: &Path, below: &Path) -> Option<(Places, bool, bool)> {
    let mut places = Vec::new();
    let mut left = false;
    let mut note = |seen, place: &Path| match seen {
        Seen::Outside => left = true,
        Seen::Name | Seen::Link => {
            if let Ok(rooted) = place.strip_prefix(root) {
                places.push((seen, rooted.to_path_buf()));
            }
        }
    };
    let ended = walk_names(below, start, &mut note)?;
    Some((places, left, ended))
}

/// The places where a name is looked up while the kernel resolves `base`
/// as its host spells it, as [`walk_names`] hands them on from the place
/// the kernel starts at: the thread's root directory, or the working
/// directory for a `base` that is not absolute. [`lookups`] keeps each
/// place below `root` with what the walk saw there, relative to `root`,
/// as it keeps an entry's. [`Host::covered`] holds each against the
/// names of the base in a judgment and leaves out a place under none of
/// them: the names above and beside a base are no part of it. The walk
/// reports a step [outside](Seen::Outside) against the place it starts
/// at, which says nothing of the base, so that report is dropped.
///
/// The working directory is the one the calling thread holds, and the walk
/// starts at the name the kernel prints for it. A mount over that
/// directory leaves the name on another directory, so the name is taken
/// only where it names the held directory by mount ID and inode when both
/// are read. A mount made behind that reading is outside what it holds.
///
/// `None` where the walk gives none or does not reach the end of `base`.
/// For a `base` that is not absolute, also where the working directory
/// cannot be read, where its printed name is another directory than the
/// held one, and where the kernel does not report the mount ID and the
/// inode of both. A walk that reaches the end of `base` does not show
/// that the kernel resolves `base`: the walk steps a `..` back by the
/// text, and [`Host::covered`] holds `base` to its directory first.
pub(super) fn base_lookups(root: &Path, base: &Path) -> Option<Places> {
    let start = match base.is_absolute() {
        true => PathBuf::from("/"),
        false => {
            let printed = std::env::current_dir().ok()?;
            let held = place_of(Path::new("."))?;
            (place_of(&printed)? == held).then_some(printed)?
        }
    };
    let (places, _, ended) = lookups(root, &start, base)?;
    ended.then_some(places)
}

/// Whether `below`, a place below the `proc` base under one of its names,
/// is a task's `root`, `cwd` or `exe`: one of the three names directly in
/// a process's directory, whose name is digits, or in a thread's,
/// `task/<digits>` below one. The kernel follows such a link to the place
/// the task holds, its root directory, its working directory or its
/// executable, and not along the path the link prints, so the places
/// behind the link's text are no lookup's. The kernel's manual says so of
/// `exe` and `root` (symlink(7), proc(5)); for `cwd` and for a thread's
/// three it is this rule's reading. The cases pin the refusal on a
/// fixture's links. [`Host::covered`] holds the entry's own path and its
/// resolved end to the same test, so a link that is absent when the entry
/// is walked is refused by its name as well, also where the entry reaches
/// it behind another link.
fn place_link(below: &Path) -> bool {
    let numbered = |name: &OsStr| name.as_encoded_bytes().iter().all(u8::is_ascii_digit);
    let mut names = below.iter();
    let held = (names.next_back())
        .is_some_and(|name| ["root", "cwd", "exe"].iter().any(|held| name == *held));
    held && match *names.collect::<Vec<_>>() {
        [process] => numbered(process),
        [process, task, thread] => numbered(process) && task == "task" && numbered(thread),
        _ => false,
    }
}

/// What [`walk_names`] tells its caller of a place on the way.
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(super) enum Seen {
    /// A name is looked up at the place: the end of a descent, or a name
    /// that is absent.
    Name,
    /// A link stands at the place. The walk tells of it when it meets it,
    /// ahead of the link's count and of the read of its text, and goes on
    /// by that text where it follows the link.
    Link,
    /// A parent step, or the absolute text of a followed link, put the walk
    /// at the place, outside its base. The names behind it are looked up
    /// from there, and the descent they begin can end below the base again,
    /// where its end alone does not show where it began.
    Outside,
}

/// Walks the names of `path`, an entry's path below `base`, from `base`,
/// a canonical name, and tells `seen` of the end of each descent, of an
/// absent name, of each link it meets and of each place
/// outside `base` that a parent step or an absolute text puts it at, each
/// with what the walk [saw](Seen) there. It reports a parent step or an
/// absolute text only where the step puts it outside `base`: a link whose
/// text steps up inside the base is walked as a descent is. A parent step
/// is taken lexically, also behind a name that is no directory, where the
/// kernel ends the lookup.
/// [`base_lookups`] walks a base's own spelling the same way, with the
/// place the kernel starts it at for `base`.
///
/// The deepest lookup represents each uninterrupted descent: every earlier
/// name in that descent is a prefix. An absent name ends the whole walk,
/// including the pending suffix of a path that led through a link. `None`
/// where reading a name or a link fails and where one more link would pass
/// [`LINKS_FOLLOWED`], with what `seen` was told until then; otherwise
/// whether the walk reached the end of `path`.
pub(super) fn walk_names(
    path: &Path,
    base: &Path,
    seen: &mut impl FnMut(Seen, &Path),
) -> Option<bool> {
    walk_from(path, base, &mut base.to_path_buf(), &mut 0, seen)
}

/// [`walk_names`] for the names of `path` from the place `at`, with
/// `links` followed on the walk so far: the walk's own step for the text
/// of a link.
fn walk_from(
    path: &Path,
    base: &Path,
    at: &mut PathBuf,
    links: &mut u32,
    seen: &mut impl FnMut(Seen, &Path),
) -> Option<bool> {
    let mut descending = false;
    for component in path.components() {
        match component {
            Component::RootDir => {
                *at = PathBuf::from("/");
                if !at.starts_with(base) {
                    seen(Seen::Outside, at);
                }
            }
            Component::ParentDir => {
                if descending {
                    seen(Seen::Name, at);
                    descending = false;
                }
                at.pop();
                if !at.starts_with(base) {
                    seen(Seen::Outside, at);
                }
            }
            Component::Normal(name) => {
                at.push(name);
                match fs::symlink_metadata(&*at) {
                    Ok(found) if found.is_symlink() => {
                        seen(Seen::Link, at);
                        *links += 1;
                        if *links > LINKS_FOLLOWED {
                            return None;
                        }
                        let target = fs::read_link(&*at).ok()?;
                        at.pop();
                        if !walk_from(&target, base, at, links, seen)? {
                            return Some(false);
                        }
                        descending = false;
                    }
                    Ok(_) => descending = true,
                    Err(error)
                        if matches!(
                            error.kind(),
                            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                        ) =>
                    {
                        seen(Seen::Name, at);
                        return Some(false);
                    }
                    Err(_) => return None,
                }
            }
            Component::CurDir | Component::Prefix(_) => {}
        }
    }
    if descending {
        seen(Seen::Name, at);
    }
    Some(true)
}

#[cfg(test)]
type Judged = Box<dyn FnMut(&Path)>;

#[cfg(test)]
type Stated = Box<dyn FnMut(&Path) -> Option<u64>>;

#[cfg(test)]
thread_local! {
    pub(super) static JUDGED: RefCell<Option<Judged>> = const { RefCell::new(None) };
    /// Runs on the calling thread ahead of each read of the mount table's bytes, with the table's path.
    pub(super) static TABLE_AHEAD: RefCell<Option<Judged>> = const { RefCell::new(None) };
    /// Runs on the calling thread behind each read of the mount table's bytes, ahead of any judgment by
    /// them, with the table's path.
    pub(super) static TABLE_READ: RefCell<Option<Judged>> = const { RefCell::new(None) };
    /// What a case states of the mounts under a fixture, for the held reads on its thread: the ID of the
    /// mount that the object at a path stands on, and `None` for an object it states nothing for. The
    /// path is the one the walk resolved for the object.
    pub(super) static STOOD: RefCell<Option<Stated>> = const { RefCell::new(None) };
    /// The number of `statx` records [`mount_id`] still hands to the calling
    /// thread whole, ahead of the mask bits a case
    /// [withholds](super::held_directory::UNREPORTED). Each record it hands
    /// on whole takes one from the count, so a case that sets it withholds
    /// a field from a later read of one call alone, and reads zero behind
    /// the call where the reads ahead of that one were made.
    pub(super) static SPARED: Cell<u32> = const { Cell::new(0) };
}

const MOUNT_TABLE_READS: usize = 3;

/// Whether each record of `mounts` parses and two records share a mount ID.
fn lists_an_id_twice(mounts: &str) -> bool {
    let ids: Option<Vec<u64>> = records(mounts)
        .map(|record| record.map(|mount| mount.id))
        .collect();
    ids.is_some_and(|mut ids| {
        ids.sort_unstable();
        ids.windows(2).any(|pair| pair[0] == pair[1])
    })
}

/// `Mount` borrows fields from one `mountinfo` record, preserving any
/// kernel octal escapes.
#[derive(Clone, Copy)]
pub(super) struct Mount<'a> {
    /// The mount's ID, the record's first field.
    pub(super) id: u64,
    /// The ID of the mount this mount is attached to, the second field.
    pub(super) parent: u64,
    /// The device number of the file system the mount shows, the third
    /// field: `major:minor` in decimal digits, as the record spells it.
    /// Every mount of one file system instance names that instance's
    /// device, a bind mount of a subtree among them, and the kernel gives
    /// no two instances mounted at once one device, so two records of one
    /// table with equal texts show one instance. The kernel may give a
    /// released instance's number to a later one, so texts of two tables
    /// settle nothing. Equality of the texts is the one comparison the
    /// field supports: the field keeps the record's own spelling, so equal
    /// texts name one device and unequal texts leave the question open. It
    /// is no decoded device number: a comparison with a numeric device
    /// takes a decoding that the reader brings.
    pub(super) device: &'a str,
    /// The mount's source, the second field after the ` - ` separator.
    pub(super) source: &'a str,
    /// The mount point, relative to the process's root.
    pub(super) at: &'a str,
    /// The file system type, the first field after the separator.
    pub(super) kind: &'a str,
    /// The directory of the file system that the mount shows at `at`: `/`
    /// for the file system's root directory, and the subtree's path for a
    /// bind mount of a subtree. A mount with root `/` shows the whole file
    /// system only where the file system keeps none of its entries from
    /// that mount. Of the options by which a file system does so,
    /// [`whole`](Self::whole) reads one from `superblock`, `subset=` of a
    /// `proc`, and reads no other: `hidepid=` of a `proc` is not read.
    pub(super) root: &'a str,
    /// The superblock options, the record's last field: the access mode of
    /// the file system instance, `rw` or `ro`, and behind it, each behind a
    /// comma, the options the file system prints of itself. A `proc` whose
    /// root holds the task directories and the links `self` and
    /// `thread-self` alone names `subset=pid` here. The
    /// per-mount options, the record's sixth field, are another text and
    /// are not kept.
    superblock: &'a str,
}

impl<'a> Mount<'a> {
    fn attached(&self) -> Option<u64> {
        (self.parent != self.id).then_some(self.parent)
    }

    /// `point` decodes the mount point and returns it verbatim if any escape
    /// is malformed.
    fn point(&self) -> Cow<'a, Path> {
        unescaped(self.at).unwrap_or(Cow::Borrowed(Path::new(self.at)))
    }

    /// A mount of `own` whose decoded root is `directory` shows that
    /// directory of the file system.
    fn shows(&self, own: &str, directory: &str) -> bool {
        self.kind == own && unescaped(self.root).is_some_and(|root| *root == *Path::new(directory))
    }

    /// A mount of `own` with decoded root `/` exposes the whole file system,
    /// but for a `proc` whose superblock options name `subset=`, at any
    /// place among them and with any value. A `proc` mounted with
    /// `subset=pid` has the root `/`, and that root holds the task
    /// directories and the links `self` and `thread-self` and no other
    /// entry: `sys` and `meminfo` are absent there, so the absence of an
    /// entry under it shows nothing of the kernel. The kernel takes no other
    /// value of the option, and a record that names one is refused with
    /// it: the option restricts what the mount shows. It is procfs's own
    /// and the kernel prints it among the superblock options: the
    /// per-mount options decide nothing, and neither do the same words on
    /// a record of another type.
    fn whole(&self, own: &str) -> bool {
        let subset = || {
            let mut options = self.superblock.split(',');
            options.any(|option| option.starts_with("subset="))
        };
        self.shows(own, "/") && !(own == "proc" && subset())
    }
}

/// `Mounts` holds the records of one `mountinfo` table in input order, with
/// each mount ID's index. [`Mounts::of`] checks the table once for the cover
/// and reachability readers: each record parses, each mount ID is listed
/// once, the parent links are acyclic, and each mount point decodes and
/// lies at or below the mount point of its listed parent.
pub(super) struct Mounts<'a> {
    table: Vec<Mount<'a>>,
    /// Each mount ID with its index in `table`, in ID order.
    links: Vec<(u64, usize)>,
    /// The IDs of the omitted mounts that hold the thread's root directory,
    /// in ID order. The kernel lists a mount when the thread's root reaches
    /// the mount's root, so it omits the mount that contains a root
    /// directory below that mount's root. Each mount attached to the
    /// omitted mount lists the omitted mount's ID as its parent ID. For a
    /// record at a mount point other than `/`, an omitted parent ID
    /// identifies a mount that holds the thread's root directory. Where
    /// records at `/` alone name the omitted parent, `root_holders` holds
    /// the omitted parent's ID when the thread's root mount ID equals it.
    root_holders: Vec<u64>,
    /// The host's resolved root, then its `sys` and `proc` bases relative to
    /// that root, each resolved at its first use. `None` caches a failed
    /// resolution or containment check.
    bases: [OnceCell<Option<PathBuf>>; 3],
    /// Each entry [`Host::shown`] judged under this table, with the label
    /// [`Host::judged`] recorded for it or `mounts`.
    judged: RefCell<Vec<(PathBuf, &'static str)>>,
}

impl<'a> Mounts<'a> {
    /// The checked records of `mounts`, the text of a `mountinfo` table.
    /// Parent traversal ends when the parent ID equals the mount's own ID or
    /// falls outside the table.
    ///
    /// # Errors
    ///
    /// An error of a kind other than `NotFound` if a record fails to parse,
    /// two records share an ID, a parent cycle spans multiple records, a
    /// mount point lies outside the mount point of its listed parent, or the
    /// records name more than one distinct parent ID that the table omits,
    /// or records at `/` alone name the omitted parent and `host`'s
    /// [`root_mount`](Host::root_mount) is neither the omitted parent's ID
    /// nor the ID of the one such record.
    pub(super) fn of(mounts: &'a str, host: &Host) -> io::Result<Self> {
        let malformed = || io::Error::other("the mount table is malformed");
        let table: Vec<Mount<'a>> =
            (records(mounts).collect::<Option<_>>()).ok_or_else(malformed)?;
        let mut links: Vec<(u64, usize)> = table.iter().map(|mount| mount.id).zip(0..).collect();
        links.sort_unstable();
        if links.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(malformed());
        }
        let mut mounts = Self {
            table,
            links,
            root_holders: Vec::new(),
            bases: Default::default(),
            judged: RefCell::default(),
        };
        let count = mounts.table.len();
        let (mut walked, mut done) = (vec![false; count], vec![false; count]);
        let mut path = Vec::new();
        for start in 0..count {
            let mut at = Some(start);
            while let Some(index) = at.filter(|&index| !done[index]) {
                if walked[index] {
                    return Err(malformed());
                }
                walked[index] = true;
                path.push(index);
                at = mounts.parent(index);
            }
            path.drain(..).for_each(|index| done[index] = true);
        }
        let (mut root_holders, mut omitted_parents) = (Vec::new(), Vec::new());
        let mut on_root = Vec::new();
        for index in 0..count {
            let mount = mounts.table[index];
            let above = mounts.parent(index);
            if let (Some(child), Some(above)) = (
                unescaped(mount.at),
                above.and_then(|row| unescaped(mounts.table[row].at)),
            ) && !child.starts_with(&above)
            {
                return Err(malformed());
            }
            if mounts.parent(index).is_none()
                && let Some(omitted) = mount.attached()
            {
                omitted_parents.push(omitted);
                if mount.point() != Path::new("/") {
                    root_holders.push(omitted);
                } else {
                    on_root.push(mount.id);
                }
            }
        }
        omitted_parents.sort_unstable();
        omitted_parents.dedup();
        if omitted_parents.len() > 1 {
            return Err(malformed());
        }
        // A namespace's root mount and a mount on the root directory of an
        // omitted mount give the same records, so the thread's root mount ID
        // tells them apart.
        if root_holders.is_empty() && !on_root.is_empty() {
            match host.root_mount() {
                Some(id) if omitted_parents == [id] => root_holders.push(id),
                Some(id) if on_root == [id] => {}
                _ => return Err(io::Error::other("the thread's root mount is unverifiable")),
            }
        }
        root_holders.sort_unstable();
        root_holders.dedup();
        mounts.root_holders = root_holders;
        Ok(mounts)
    }

    /// `parent` returns the parent mount's index in the table, or `None` if
    /// the parent ID equals the mount's own ID or falls outside the table.
    fn parent(&self, index: usize) -> Option<usize> {
        let parent = self.table[index].attached()?;
        let found = (self.links)
            .binary_search_by_key(&parent, |link| link.0)
            .ok()?;
        Some(self.links[found].1)
    }

    /// For each parent-link ancestor of a candidate, `on_top` marks the
    /// ancestor's first occurrence in `candidates`, if present. It returns
    /// the last unmarked candidate, so list order breaks a tie between
    /// candidates the links leave unordered. [Tied](Self::tied) candidates
    /// give [`Top::Ambiguous`]. [`Host::answering_at`] and [`Host::whole`]
    /// hold the answer to [`over_each`](Self::over_each) over the same
    /// candidates before they take the mount's word for a path.
    fn on_top(&self, candidates: &[usize]) -> Top {
        if self.tied(candidates) {
            return Top::Ambiguous;
        }
        let mut under = vec![false; candidates.len()];
        let find = position(candidates);
        for &candidate in candidates {
            let mut at = self.parent(candidate);
            while let Some(index) = at {
                if let Some(found) = find(index) {
                    // A marked candidate already has every candidate ancestor marked.
                    if under[found] {
                        break;
                    }
                    under[found] = true;
                }
                at = self.parent(index);
            }
        }
        let mut tops = candidates.iter().zip(&under).filter(|&(_, &under)| !under);
        let top = tops.next_back();
        top.map_or(Top::Absent, |(&candidate, _)| Top::Mount(candidate))
    }

    /// Whether parent links place the mount at `top` above each mount of
    /// `others`: each of them is `top` itself or a mount that `top` is
    /// attached above, through one parent link or more. The order of the
    /// table's records places no mount on another, so a mount that
    /// [`on_top`](Self::on_top) selects among candidates the links leave
    /// unordered is not above the rest of them.
    fn over_each(&self, top: usize, others: impl IntoIterator<Item = usize>) -> bool {
        let under: Vec<usize> =
            std::iter::successors(self.parent(top), |&lower| self.parent(lower)).collect();
        let below = position(&under);
        (others.into_iter()).all(|index| index == top || below(index).is_some())
    }

    /// Two mounts of `reached` that name one parent ID, other than their
    /// own, at one decoded mount point are tied: the table leaves the path
    /// lookup result between them ambiguous.
    fn tied(&self, reached: &[usize]) -> bool {
        if reached.len() < 2 {
            return false;
        }
        let mut attached: Vec<(u64, Cow<'_, Path>)> = (reached.iter())
            .filter_map(|&mount| Some((self.table[mount].attached()?, self.table[mount].point())))
            .collect();
        attached.sort_unstable();
        attached.windows(2).any(|pair| pair[0] == pair[1])
    }

    /// Whether the mount at `index` stands on the thread's root directory:
    /// its mount point is `/`, and the table lists its parent or
    /// `root_holders` holds its parent ID. Path lookup starts at that
    /// directory, below such a mount, and the kernel's step up to the
    /// directory enters the mount.
    fn on_root(&self, index: usize) -> bool {
        let mount = &self.table[index];
        let holds_root = |parent: u64| self.root_holders.binary_search(&parent).is_ok();
        mount.point() == Path::new("/")
            && (self.parent(index).is_some() || mount.attached().is_some_and(holds_root))
    }

    /// `hidden` flags each mount of `on_path` that path lookup cannot reach:
    /// a mount attached to the same parent at a strictly higher mount point
    /// hides that mount and every mount attached below it. `on_path` holds
    /// every mount whose mount point is a prefix of the lookup path.
    ///
    /// Path lookup starts at the thread's root directory, below a mount on
    /// that directory. A mount [on that directory](Self::on_root) is hidden.
    fn hidden(&self, on_path: &[usize]) -> Vec<bool> {
        let table = &self.table;
        let find = position(on_path);
        let mut siblings: Vec<(Option<u64>, usize)> = (on_path.iter())
            .map(|&mount| (table[mount].attached(), mount))
            .collect();
        siblings.sort_unstable();
        let mut state: Vec<Option<bool>> = vec![None; on_path.len()];
        for group in siblings.chunk_by(|left, right| left.0 == right.0) {
            for &(parent, mount) in group {
                let at = table[mount].point();
                let root = Path::new("/");
                let shadowed = self.on_root(mount)
                    || parent.is_some()
                        && group.iter().any(|&(_, other)| {
                            let above = table[other].point();
                            above != root && at.starts_with(&above) && at != above
                        });
                state[find(mount).unwrap_or_default()] = shadowed.then_some(true);
            }
        }
        let mut walked = Vec::new();
        for &start in on_path {
            let mut at = Some(start);
            let mut found = false;
            while let Some(index) = at {
                if let Some(position) = find(index) {
                    if let Some(known) = state[position] {
                        found = known;
                        break;
                    }
                    walked.push(position);
                }
                at = self.parent(index);
            }
            walked
                .drain(..)
                .for_each(|position| state[position] = Some(found));
        }
        state.into_iter().map(|state| state == Some(true)).collect()
    }

    /// Whether path lookup reaches the mount at `index`:
    /// [`hidden`](Self::hidden) leaves it unflagged among the mounts whose
    /// mount points are prefixes of its own.
    fn reachable(&self, index: usize) -> bool {
        let table = &self.table;
        let on_path = (0..table.len())
            .filter(|&other| table[index].point().starts_with(table[other].point()))
            .collect::<Vec<_>>();
        let hidden = self.hidden(&on_path);
        (on_path.iter().zip(&hidden)).any(|(&other, &hidden)| other == index && !hidden)
    }

    pub(super) fn lists(&self, id: u64, own: &str, entry: &Path) -> bool {
        let above = |mount: &Mount<'_>| {
            let point = mount.point();
            entry.starts_with(point.strip_prefix("/").unwrap_or(&point))
        };
        let table = self.table.iter().enumerate();
        table
            .filter(|(_, mount)| mount.id == id && mount.kind == own && above(mount))
            .any(|(index, _)| self.reachable(index))
    }

    /// Whether the one mount an entry's lookup reaches below a base is the
    /// bind of the base's `sys` directory on itself, the layout
    /// [`Host::procfs_answering`] admits. [`Host::answering_at`], its one
    /// caller, asks it for the `proc` base alone, with `own` the `proc`
    /// kind, where `sys` is one entry of the file system's root.
    /// `candidates` holds each mount that path lookup reaches at or below
    /// the base on the way to the entry, marked where its mount point is
    /// the base; `top`, the one on top among them, stands below the base.
    ///
    /// The mount at the base is the candidate there that `top` names as its
    /// parent. Parent links alone place it on top there: each other
    /// candidate at the base is a mount it is attached above, and one the
    /// links leave unordered against it refuses the layout, so the order of
    /// the table's records decides nothing here. The parent link and the
    /// device tie the bind to the instance at the base, and the root to
    /// that instance's own `sys` directory, so path lookup reaches through
    /// `top` the directory it reaches without it. A second candidate below
    /// the base, under `top` or on another branch of the lookup, refuses
    /// the layout: the bind answers for its own directory alone.
    fn own_sys_bind(&self, candidates: &[(usize, bool)], top: usize, own: &str) -> bool {
        let table = &self.table;
        let based = |above: &usize| candidates.contains(&(*above, true));
        let Some(whole) = self.parent(top).filter(based) else {
            return false;
        };
        let stacked = (candidates.iter()).filter_map(|&(index, at_base)| at_base.then_some(index));
        table[top].shows(own, "/sys")
            && table[whole].whole(own)
            && table[top].device == table[whole].device
            && table[top].point() == table[whole].point().join("sys")
            && self.over_each(whole, stacked)
            && (candidates.iter()).all(|&(index, at_base)| at_base || index == top)
    }
}

/// `Top` describes the path lookup outcome inferred from parent links and
/// candidate order at one path.
enum Top {
    Absent,
    Mount(usize),
    Ambiguous,
}

/// `position` maps a table index to its place in `of`.
fn position(of: &[usize]) -> impl Fn(usize) -> Option<usize> {
    let mut sorted: Vec<(usize, usize)> = of.iter().copied().zip(0..).collect();
    sorted.sort_unstable();
    move |index| {
        let found = sorted
            .binary_search_by_key(&index, |&(index, _)| index)
            .ok()?;
        Some(sorted[found].1)
    }
}

/// `records` yields one item per line of `mounts`, a `mountinfo` table, in
/// input order. A record holds its mount ID, parent ID, device, root,
/// mount point and options, then optional fields that the field `-` ends,
/// then the file system type, the source and the superblock options, each
/// field between single spaces. The kernel escapes a space inside a field,
/// so the first ` - ` ends the optional fields. `records` yields `None`
/// when a line lacks the ` - ` separator.
pub(super) fn records(mounts: &str) -> impl Iterator<Item = Option<Mount<'_>>> {
    mounts.lines().map(|record| {
        let (head, tail) = record.split_once(" - ")?;
        let mut head = head.split(' ');
        let digits = |field: &str| field.bytes().all(|byte| byte.is_ascii_digit());
        let number = |field: &str| digits(field).then(|| field.parse().ok()).flatten();
        let (id, parent) = (number(head.next()?)?, number(head.next()?)?);
        let (device, root, at, options) = (head.next()?, head.next()?, head.next()?, head.next()?);
        let (major, minor) = device.split_once(':')?;
        let paired = [major, minor]
            .iter()
            .all(|part| !part.is_empty() && digits(part));
        let mut tail = tail.split(' ');
        let (kind, source, superblock) = (tail.next()?, tail.next()?, tail.next()?);
        let flagged = |options: &str| matches!(options.split(',').next(), Some("rw" | "ro"));
        let fields = paired && !root.is_empty() && at.starts_with('/') && !kind.is_empty();
        let placed = unescaped(at).is_some_and(|point| beneath_root(&point).is_some());
        (fields && placed && flagged(options) && flagged(superblock)).then_some(Mount {
            id,
            parent,
            device,
            source,
            at,
            kind,
            root,
            superblock,
        })
    })
}

/// `beneath_root` checks a decoded mount point lexically before
/// [`Host::under_root`] maps it.
pub(super) fn beneath_root(path: &Path) -> Option<&Path> {
    let parent = path.components().any(|part| part == Component::ParentDir);
    let nul = path.as_os_str().as_bytes().contains(&0);
    (path.is_absolute() && !parent && !nul).then_some(path)
}

/// `unescaped` decodes each mount-table `\ooo` escape to one byte in the
/// returned path. `unescaped` returns `None` for a malformed escape.
pub(super) fn unescaped(path: &str) -> Option<Cow<'_, Path>> {
    if !path.contains('\\') {
        return Some(Cow::Borrowed(Path::new(path)));
    }
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let [first, tail @ ..] = rest {
        if *first == b'\\' {
            let (digits, tail) = tail.split_at_checked(3)?;
            if !digits.iter().all(|digit| (b'0'..=b'7').contains(digit)) {
                return None;
            }
            bytes.push(u8::from_str_radix(std::str::from_utf8(digits).ok()?, 8).ok()?);
            rest = tail;
        } else {
            bytes.push(*first);
            rest = tail;
        }
    }
    Some(Cow::Owned(PathBuf::from(OsString::from_vec(bytes))))
}

#[derive(Debug)]
struct UnreadMountTable(PathBuf, io::Error);

impl std::fmt::Display for UnreadMountTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self(path, error) = self;
        write!(
            f,
            "the mount table is unreadable: {}: {error}",
            path.display()
        )
    }
}

impl std::error::Error for UnreadMountTable {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.1)
    }
}

#[cfg(test)]
#[path = "function_left_tests.rs"]
mod function_left_tests;
