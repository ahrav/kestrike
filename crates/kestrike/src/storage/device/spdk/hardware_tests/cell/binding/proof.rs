//! The read of the stop mark ahead of an environment, and the lift of a mark of this boot behind the proof that the volume's controller is quiet while it cannot write memory.
//!
//! The file stands in the head form alone: the proof and its route are the crate's `storage::device::spdk::quiet`, which the start commit's crate lacks, and the start form of the binding file holds the read as the standing refusal of a mark of this boot.
//!
//! Invariants:
//!
//! - PROOF-ALONE: the removal of a mark of this boot, [`lifted`], takes the proof's certificate by value and has one caller, the proof's last step. No word, option or environment value reaches it.
//! - UNDER-BOTH-LOCKS: The caller holds the state directory's owner lock throughout the proof. [`proved`] holds the controller's address lock through its `DeviceClaim` and releases it before the driver acquires its claim.
//! - RECORDED-FUNCTION: [`proved`] acquires the driver's `DeviceClaim` before the proof's first call; [`claimed`] acquires it before environment setup. Under the address lock, `DeviceClaim::acquire_marked` checks the live PCI pair against the record and, when present, checks the recorded instance mark. An unreadable PCI pair or a failed match leaves the function untouched.
//! - MARKED-RECORD: Under a mark from this boot, both [`proved`] and the owner's start require a recorded instance mark. Format 4 records lack that mark.
//! - MARK-KEPT: every refusal ahead of the removal leaves the mark with its bytes, and its line ends with the words on the reboot.
//! - STANDING-READS: with no mark of this boot the read is the standing one, and the controller is not called.

use std::io;
use std::path::Path;
use std::time::Duration;

use super::super::super::super::IdentityPart;
use super::super::super::super::disk::{DeviceClaim, SpdkAttachError};
use super::super::super::super::quiet::{Certificate, Controller, OnHost, admitted};
use super::super::measure::{BOOT_BYTES, UNSTOPPED, hugepages_pooled, marked, marked_now};
use super::super::owner::Refused;
use super::{Host, Recorded, SysfsKernel, bind};

/// The words every refusal of a start under a mark of this boot ends with.
const REBOOT: &str = "reboot the host before the next bind";

const UNMARKED: &str = "the mapped device entry carries no mark of the instance its bind bound";

/// `quiet` is the read of the stop mark ahead of an environment, made under the owner lock of `state` by a start that has admitted `nvme`: [`proved`] over the recorded controller as the host's kernel shows it, with the proof's pauses slept.
pub(crate) fn quiet(host: &Host, nvme: &Recorded, state: &Path, boot: &str) -> Result<(), String> {
    let controller = OnHost {
        host: &host.0,
        kernel: &SysfsKernel,
        bdf: nvme.bdf(),
    };
    let recorded = (&nvme.0, nvme.1.marks.nvme);
    proved(host, &controller, recorded, std::thread::sleep, state, boot)
}

/// The returned `DeviceClaim` holds the controller's address lock until the claim drops.
pub(crate) fn claimed(host: &Host, nvme: &Recorded) -> Result<DeviceClaim, Refused> {
    let claim = DeviceClaim::acquire_marked(&host.0, &nvme.0, nvme.1.marks.nvme);
    claim.map_err(|error| Refused::new(unclaimed(&error, nvme.0.pci)))
}

fn unclaimed(error: &SpdkAttachError, recorded: (u16, u16)) -> String {
    let pair = |(vendor, device): (u16, u16)| format!("{vendor:04x}:{device:04x}");
    match error {
        SpdkAttachError::DeviceLock(kind) => {
            format!("the lock of the controller's address: {kind:?}")
        }
        SpdkAttachError::Identity(IdentityPart::Pci { read }) => {
            let read = read.map_or("cannot be read".to_owned(), |live| {
                format!("reads {}", pair(live))
            });
            let held = pair(recorded);
            format!(
                "the function at the recorded address: its PCI pair {read}, and the record holds {held}"
            )
        }
        SpdkAttachError::Identity(IdentityPart::Instance) => {
            "the function at the recorded address: the host shows another instance than the one the record's bind bound".to_owned()
        }
        other => format!("the claim of the controller's address: {other:?}"),
    }
}

/// The caller holds the owner lock of `state` and calls `proved` before starting an environment. For a current-boot mark, `proved` requires `nvme`'s instance mark, and the `DeviceClaim` holds the controller's address lock through the hugepage check and the quiet-controller proof. [`lifted`] removes the mark as the proof's final step. For every other mark state, `proved` returns [`marked`]'s result.
///
/// # Errors
///
/// `proved` returns [`marked`]'s error for a malformed mark. For a current-boot mark, the error names the missing instance mark, failed claim, failed hugepage check, or failed proof step and ends with [`REBOOT`]. Failures before unlink leave the entry intact, including when its contents have changed. An error after unlink reports the mark-removal failure.
pub(crate) fn proved<C: Controller>(
    host: &Host,
    controller: &C,
    (nvme, mark): (&bind::NvmeBinding, Option<bind::InstanceMark>),
    pause: impl FnMut(Duration),
    state: &Path,
    boot: &str,
) -> Result<(), String> {
    if !marked_now(state, boot) {
        return marked(state, boot);
    }
    let refused = |why: &dyn std::fmt::Display| {
        format!(
            "a driver's stop was unproven in this boot, and no proof of a quiet controller lifts its mark: {why}: {REBOOT}"
        )
    };
    let Some(bound) = mark else {
        return Err(refused(&UNMARKED));
    };
    let claim = DeviceClaim::acquire_marked(&host.0, nvme, Some(bound));
    let _claim = claim.map_err(|error| refused(&unclaimed(&error, nvme.pci)))?;
    hugepages_pooled(host).map_err(|why| refused(&why))?;
    admitted(controller, pause, |proof| lifted(state, boot, proof))
        .map_err(|refusal| refused(&refusal))
}

/// `lifted` removes the stop mark of this boot by its bytes, behind the proof whose certificate it takes by value: the entry goes only where both reads through one descriptor hold `boot`. No word, option or environment value reaches this removal, since nothing but the proof makes a [`Certificate`].
///
/// # Errors
///
/// The removal's error, and `Other` where the entry no longer holds `boot` and so stays.
fn lifted(state: &Path, boot: &str, proof: Certificate) -> io::Result<()> {
    let holds = |held: &[u8]| held == boot.as_bytes();
    if !super::super::state::remove_read(state, UNSTOPPED, BOOT_BYTES, holds)? {
        return Err(io::Error::other(format!(
            "{UNSTOPPED} no longer holds this boot's id"
        )));
    }
    let lifted =
        format!("the proof of a quiet controller lifted {UNSTOPPED} of this boot: {proof}");
    super::super::device::noted("custody", &lifted);
    Ok(())
}
