//! `quiet_boot` removes a mark of the running boot once the volume's controller is proven quiet.
//!
//! Invariants:
//!
//! - PROOF-ALONE: only `OwnerLock::lift_proven_boot_mark` removes a mark that holds the running boot's id, and it consumes the certificate from `quiet::admitted`.
//! - UNDER-THE-BOUND-CLAIM: [`under_mark`] validates the host instance and boot in the mappings, then acquires the recorded entry's [`BoundClaim`] before the first controller call. The claim locks the controller's address until [`under_mark`] returns.
//! - CONTROLLER-ALONE: the proof covers the volume's controller alone. When the mappings record a network function, [`under_mark`] returns its refusal before it acquires the [`BoundClaim`] and leaves the mark in place.
//! - MARK-KEPT: a refusal before the removal leaves the mark's entry unchanged. Its line ends with [`REBOOT`].
//! - ENDS-BEHIND-THE-LIFT: after the proof removes the mark, [`under_mark`] returns `Err` with the lift's line. The caller ends the start with that line, and the next start finds no mark.
//! - ENTRY-AT-THE-CALL: the mark identifies the boot. [`under_mark`] checks the `nvme` entry mapped at call time. If a release and a bind map another volume during the same boot, that volume's proof can clear the mark.
//! - STANDING-READS: a boot-mark lookup miss returns `Ok(())` immediately. Mapping reads and controller calls require a mark matching the running boot's id.

use std::fmt::Display;
use std::io;

use super::disk::BoundClaim;
use super::quiet::{Certificate, OnHost, Refusal, admitted};
use crate::bind::{BOOT_MARK_NAME, Host, InstanceMark, NvmeBinding, OwnerLock, SysfsKernel};

/// Each refusal line of [`quiet_boot`] ends with these words.
const REBOOT: &str = "reboot the host before the next start";

/// `Lift` removes the mark. The proof's last step calls it with the certificate.
pub(crate) type Lift<'l> = Box<dyn FnOnce(Certificate) -> io::Result<()> + 'l>;

/// When the mark matches the boot in `shown`, `quiet_boot` proves the volume's controller quiet before removing the mark. `shown` contains the host instance and boot read at startup; `mark` is the instance mark recorded at bind time. The caller holds `lock` and calls `quiet_boot` before starting the environment.
///
/// # Errors
///
/// A refusal before mark removal preserves the entry and produces a line ending in [`REBOOT`]. When the proof removes the mark, `quiet_boot` returns `Err` with the line that reports the lift and ends the start.
pub fn quiet_boot(
    host: &Host,
    lock: &OwnerLock,
    shown: Option<(&str, &str)>,
    mark: Option<InstanceMark>,
) -> Result<(), String> {
    under_mark(host, lock, shown, mark, |entry, lift| {
        let controller = OnHost {
            host,
            kernel: &SysfsKernel,
            bdf: &entry.bdf,
        };
        admitted(&controller, std::thread::sleep, lift)
    })
}

/// When the mark matches the boot in `shown`, [`under_mark`] holds the recorded entry's bound claim while `prove` runs. A refusal or a successful lift ends the matching start with `Err`.
pub(crate) fn under_mark(
    host: &Host,
    lock: &OwnerLock,
    shown: Option<(&str, &str)>,
    mark: Option<InstanceMark>,
    prove: impl FnOnce(&NvmeBinding, Lift<'_>) -> Result<(), Refusal>,
) -> Result<(), String> {
    let Some((instance, boot)) = shown else {
        return Ok(());
    };
    let Some(standing) = lock.current_boot_mark(boot) else {
        return Ok(());
    };
    let refused = |why: &dyn Display| {
        format!(
            "{BOOT_MARK_NAME} holds this boot's id: a process may have taken this state directory's device in \
             this boot, and no proof of a quiet controller lifts the mark: {why}; {REBOOT}"
        )
    };
    let Some(recorded) = mark else {
        let unmarked = "the mapped device entry carries no mark of the instance its bind bound";
        return Err(refused(&unmarked));
    };
    let mappings = lock
        .mappings()
        .map_err(|error| refused(&format_args!("the mappings: {error:?}")))?;
    mappings.check_current(instance, boot).map_err(|other| {
        refused(&format_args!(
            "the mappings are not this host's from this boot: {other:?}"
        ))
    })?;
    if mappings.eni.is_some() {
        let unproven = "the mappings record a network function, and no proof shows it quiet";
        return Err(refused(&unproven));
    }
    let Some(entry) = mappings.nvme.as_ref() else {
        return Err(refused(&"the mappings record no volume"));
    };
    let _claim = BoundClaim::acquire(host, entry, Some(recorded))
        .map_err(|error| refused(&format_args!("the bound claim: {error:?}")))?;
    let lift: Lift<'_> = Box::new(move |proof| {
        lock.lift_proven_boot_mark(standing, boot, proof)
            .map_err(io::Error::other)
    });
    prove(entry, lift).map_err(|refusal| refused(&refusal))?;
    Err(format!(
        "{BOOT_MARK_NAME} held this boot's id, and the proof of a quiet controller lifted it: this start took \
         its memory ahead of the proof and ends here; the next start goes on"
    ))
}

#[cfg(test)]
#[path = "marked_start_tests.rs"]
mod tests;
