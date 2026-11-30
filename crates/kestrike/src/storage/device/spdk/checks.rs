//! The SPDK driver's decisions over native results, kept apart from the
//! native calls so each rule is checked on its own.

use super::super::disk::{QuiesceStatus, RefusalReason};
use super::super::identify::identify_text;
use super::disk::IdentityPart;
use crate::bind::{DeviceKind, IDENTITIES, NvmeBinding, SerialRule, serial_of};

/// The identity a live controller must show for a mappings record: the
/// recorded serial, the model of the identity table's row for the recorded
/// kind and PCI pair, and that pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordedIdentity {
    pub(crate) kind: DeviceKind,
    pub(crate) serial: String,
    pub(crate) model: &'static str,
    pub(crate) pci: (u16, u16),
}

/// Validates `binding` against [`IDENTITIES`] and takes the model from the
/// matching row.
///
/// # Errors
///
/// `Row` when the table has no row for the recorded kind and PCI pair;
/// `SerialRule` when the row uses [`SerialRule::VolumeId`] and
/// `serial_of(&binding.volume)` returns `None` or a serial other than
/// `binding.serial`.
pub(crate) fn recorded_identity(binding: &NvmeBinding) -> Result<RecordedIdentity, IdentityPart> {
    let row = IDENTITIES
        .iter()
        .find(|row| row.kind == binding.kind && row.identity.pci == binding.pci)
        .ok_or(IdentityPart::Row)?;
    if row.serial == SerialRule::VolumeId
        && serial_of(&binding.volume).as_deref() != Some(binding.serial.as_str())
    {
        return Err(IdentityPart::SerialRule);
    }
    Ok(RecordedIdentity {
        kind: binding.kind,
        serial: binding.serial.clone(),
        model: row.identity.model,
        pci: row.identity.pci,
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
    expected: &RecordedIdentity,
) -> Result<(), IdentityPart> {
    let text =
        |field: &[i8]| identify_text(&field.iter().map(|&b| b as u8).collect::<Vec<_>>()).ok();
    let serial = text(serial);
    if serial.as_deref() != Some(expected.serial.as_str()) {
        return Err(IdentityPart::Serial { read: serial });
    }
    let model = text(model);
    if model.as_deref() != Some(expected.model) {
        return Err(IdentityPart::Model { read: model });
    }
    if pci != Some(expected.pci) {
        return Err(IdentityPart::Pci { read: pci });
    }
    Ok(())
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
