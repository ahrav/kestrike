//! The SPDK driver's decisions over native results, kept apart from the
//! native calls so each rule is checked on its own.

use super::super::acceptance::AcceptedIdentity;
use super::super::config::IO_UNIT;
use super::super::disk::{QuiesceStatus, RefusalReason};
use super::super::identify::identify_text;
use crate::bind::{NvmeBinding, SerialRule, format_pci, identity_row, is_serial, serial_of};

/// Attach checks the live controller against the identity recorded for its address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityPart {
    /// The mappings file records no NVMe device.
    Record,
    /// The identity table has no row for the recorded kind and PCI pair.
    Row,
    /// The recorded serial breaks the row's [`SerialRule`]: on a volume-ID row it differs from the volume's `vol`
    /// form, and on a stated row [`is_serial`] refuses it.
    SerialRule,
    /// SPDK returned no controller Identify data.
    Controller,
    /// The namespace of the recorded ID is absent from the controller, or differs between the attach's two reads.
    Namespace,
    /// `read: Some` holds a serial that differs from the recorded serial; `read: None` means the serial failed to
    /// decode as text.
    Serial { read: Option<String> },
    /// `read: Some` holds a model that differs from the table row's model; `read: None` means the model failed to
    /// decode as text.
    Model { read: Option<String> },
    /// `read: Some` holds a PCI pair that differs from the recorded pair; `read: None` means the host, ahead of the
    /// connect, or SPDK, behind it, reported no pair.
    Pci { read: Option<(u16, u16)> },
    /// The device entry records no mark of the instance its bind bound, so an attach ahead of the tenure's
    /// admission cannot hold the function at the recorded address to that instance.
    Unmarked,
    /// The function at the recorded address shows another mark than the entry records, or none: it is not shown
    /// to be the instance the bind bound.
    Instance,
}

impl std::fmt::Display for IdentityPart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = |f: &mut std::fmt::Formatter<'_>, part, read: &Option<String>| match read {
            Some(read) => write!(f, "part={part} read={read:?}"),
            None => write!(f, "part={part} read=unreadable"),
        };
        match self {
            Self::Record => f.write_str("part=record"),
            Self::Row => f.write_str("part=row"),
            Self::SerialRule => f.write_str("part=serial-rule"),
            Self::Controller => f.write_str("part=controller"),
            Self::Namespace => f.write_str("part=namespace"),
            Self::Serial { read } => text(f, "serial", read),
            Self::Model { read } => text(f, "model", read),
            Self::Pci { read: Some(pci) } => write!(f, "part=pci read={}", format_pci(*pci)),
            Self::Pci { read: None } => f.write_str("part=pci read=unreadable"),
            Self::Unmarked => f.write_str("part=mark"),
            Self::Instance => f.write_str("part=instance"),
        }
    }
}

pub(crate) fn attaches_binding(binding: &NvmeBinding) -> bool {
    unattached(binding).is_none()
}

/// A rule of [`attaches_binding`] that a recorded binding breaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unattached {
    Kind,
    Identity,
    Namespace,
    Geometry,
}

/// If `binding` breaks multiple rules, [`unattached`] reports the first in this order: `Kind`, `Identity`,
/// `Namespace`, `Geometry`.
pub(crate) fn unattached(binding: &NvmeBinding) -> Option<Unattached> {
    if !crate::storage::device::attaches_kind(binding.kind, binding.pci) {
        Some(Unattached::Kind)
    } else if recorded_identity(binding).is_err() {
        Some(Unattached::Identity)
    } else if recorded_namespace(binding).is_err() {
        Some(Unattached::Namespace)
    } else if !recorded_geometry(binding) {
        Some(Unattached::Geometry)
    } else {
        None
    }
}

/// The NVMe broadcast namespace ID addresses all namespaces.
const BROADCAST_NSID: u32 = 0xFFFF_FFFF;

const SMALLEST_SECTOR: u32 = 512;

/// An individual NVMe namespace has an `nsid` from 1 through `0xFFFFFFFE`.
pub(crate) fn recorded_namespace(binding: &NvmeBinding) -> Result<(), IdentityPart> {
    if !individual(binding.nsid) {
        return Err(IdentityPart::Namespace);
    }
    Ok(())
}

fn individual(nsid: u32) -> bool {
    nsid != 0 && nsid != BROADCAST_NSID
}

/// `recorded_geometry` enforces the NVMe format's 512-byte minimum sector size.
/// `limits` requires the live sector size to divide `IO_UNIT` and the live capacity to span at least `IO_UNIT`
/// bytes.
pub(crate) fn recorded_geometry(binding: &NvmeBinding) -> bool {
    let unit = IO_UNIT as u32;
    binding.sector_size >= SMALLEST_SECTOR
        && super::limits::divides_unit(binding.sector_size)
        && binding.capacity >= u64::from(unit)
        && binding
            .capacity
            .is_multiple_of(u64::from(binding.sector_size))
}

/// Validates `binding` against the identity table's row for its kind and PCI
/// pair ([`identity_row`]) and takes the model from that row.
///
/// # Errors
///
/// `Row` when the table has no row for the recorded kind and PCI pair;
/// `SerialRule` when the row uses [`SerialRule::VolumeId`] and
/// `serial_of(&binding.volume)` returns `None` or a serial other than
/// `binding.serial`, or the row uses [`SerialRule::Stated`] and
/// [`is_serial`] refuses `binding.serial`.
pub(crate) fn recorded_identity(binding: &NvmeBinding) -> Result<AcceptedIdentity, IdentityPart> {
    let row = identity_row(binding.kind, binding.pci).ok_or(IdentityPart::Row)?;
    let broken = match row.serial {
        SerialRule::VolumeId => {
            serial_of(&binding.volume).as_deref() != Some(binding.serial.as_str())
        }
        SerialRule::Stated => !is_serial(&binding.serial),
    };
    if broken {
        return Err(IdentityPart::SerialRule);
    }
    Ok(AcceptedIdentity {
        address: binding.bdf.clone(),
        serial: binding.serial.clone(),
        model: row.identity.model.to_owned(),
        pci: row.identity.pci,
        nsid: binding.nsid,
        sector_size: binding.sector_size,
        capacity: binding.capacity,
    })
}

/// Holds the live controller's serial, model and PCI pair to `expected`, in
/// that order, decoding both text fields with [`identify_text`].
///
/// # Errors
///
/// The first part that differs, with the value read: `None` for a text
/// field that fails to decode, and the caller's `pci` value for a PCI
/// mismatch.
pub(crate) fn identity_matches(
    serial: &[i8],
    model: &[i8],
    pci: Option<(u16, u16)>,
    expected: &AcceptedIdentity,
) -> Result<(), IdentityPart> {
    let text =
        |field: &[i8]| identify_text(&field.iter().map(|&b| b as u8).collect::<Vec<_>>()).ok();
    let serial = text(serial);
    if serial.as_deref() != Some(expected.serial.as_str()) {
        return Err(IdentityPart::Serial { read: serial });
    }
    let model = text(model);
    if model.as_deref() != Some(expected.model.as_str()) {
        return Err(IdentityPart::Model { read: model });
    }
    if pci != Some(expected.pci) {
        return Err(IdentityPart::Pci { read: pci });
    }
    Ok(())
}

/// SPDK enumerates active namespace IDs in ascending order, ending at `0`. A
/// step that fails to ascend ends the walk as unlisted, which bounds it.
pub(crate) fn namespace_listed(nsid: u32, first: u32, mut next: impl FnMut(u32) -> u32) -> bool {
    if !individual(nsid) {
        return false;
    }
    let mut id = first;
    while id != 0 && id < nsid {
        let following = next(id);
        if following <= id {
            return false;
        }
        id = following;
    }
    id == nsid
}

/// What the driver's one read of the Changed Namespace List says of its namespace. The driver reads the list by a
/// request of its own wherever an admin poll may have served a Namespace Attribute Changed notice that the library
/// left uncleared: behind a statistics page, ahead of the I/O queue pair of an attach that can carry an authority,
/// and ahead of the authority of an install. [`Spared`](Self::Spared) alone lets the driver go on: under every other
/// verdict it issues no reservation command and takes no authority on the connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListVerdict {
    /// SPDK accepted the read and its completion has not been observed, so the request is still SPDK's to write.
    /// A wait that ends at its deadline, under a failed admin poll or with the controller's loss ends here, with
    /// the request kept.
    Open,
    /// The read succeeded, and no entry names the namespace and none names every namespace: the read cleared the
    /// notice, and the controller reports the next change.
    Spared,
    /// An entry names the driver's namespace.
    Named,
    /// An entry names every namespace: more namespaces changed than the list holds.
    Every,
    /// The read gave no list: SPDK refused its submit, or it completed with an error status.
    Unread,
}

impl ListVerdict {
    /// The verdict of `list`, a Changed Namespace List the driver read, for namespace `nsid`: [`Every`](Self::Every)
    /// where an entry names every namespace, else [`Named`](Self::Named) where one names `nsid`, else
    /// [`Spared`](Self::Spared). The list holds up to 1,024 namespace IDs of four little-endian bytes each, zero
    /// behind the last, and its first entry is `0xFFFF_FFFF` where more namespaces changed than it holds (NVMe
    /// base specification 2.0c, section 5.16.1.5). Every entry is read, so a list that is not zero behind its last
    /// ID still answers for each ID it holds.
    pub(crate) fn of(list: &[u8; 4096], nsid: u32) -> Self {
        let names = |id: u32| list.as_chunks::<4>().0.contains(&id.to_le_bytes());
        if names(u32::MAX) {
            Self::Every
        } else if names(nsid) {
            Self::Named
        } else {
            Self::Spared
        }
    }
}

/// The refusal for a nonzero `spdk_nvme_ns_cmd_*` result, and whether it
/// makes the driver gone. SPDK queued nothing for any of them: `-ENOMEM` is
/// an exhausted request pool, `-ENXIO` a failed or removed qpair, and any
/// other error a request SPDK could not build.
pub(crate) fn refusal_for(rc: i32) -> (RefusalReason, bool) {
    match -rc {
        libc::ENOMEM => (RefusalReason::QueueFull, false),
        libc::ENXIO => (RefusalReason::DeviceGone, true),
        _ => (RefusalReason::InvalidRange, false),
    }
}

/// What starting the controller disable proved: nothing yet, or a failure
/// when SPDK refused to start it for a reason other than a disable already
/// in progress (`-EBUSY`). Either way the register reads decide later.
pub(crate) fn disconnect_outcome(rc: i32) -> QuiesceStatus {
    if rc == 0 || rc == -libc::EBUSY {
        QuiesceStatus::Pending
    } else {
        QuiesceStatus::Failed(Some(-rc))
    }
}
