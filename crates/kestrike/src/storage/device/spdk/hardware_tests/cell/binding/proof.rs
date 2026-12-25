//! The read of the stop mark ahead of an environment, and the lift of a mark of this boot behind the proof that the volume's controller is quiet while it cannot write memory.
//!
//! The file stands in the head form alone: the proof and its route are the crate's `storage::device::spdk::quiet`, which the start commit's crate lacks, and the start form of the binding file holds the read as the standing refusal of a mark of this boot.
//!
//! Invariants:
//!
//! - PROOF-ALONE: the removal of a mark of this boot, [`lifted`], takes the proof's certificate by value and has one caller, the proof's last step. No word, option or environment value reaches it.
//! - UNDER-BOTH-LOCKS: the proof runs under the owner lock of the state directory, which its caller holds, and under the lock of the controller's address, which [`proved`] takes as a bind and the driver's attach do and gives back ahead of the driver's own.
//! - MARK-KEPT: every refusal ahead of the removal leaves the mark with its bytes, and its line ends with the words on the reboot.
//! - STANDING-READS: with no mark of this boot the read is the standing one, and the controller is not called.

use std::io;
use std::path::Path;
use std::time::Duration;

use super::super::super::super::quiet::{Certificate, Controller, OnHost, admitted};
use super::super::measure::{BOOT_BYTES, UNSTOPPED, hugepages_pooled, marked, marked_now};
use super::{Host, Recorded, SysfsKernel, bind};

/// The words every refusal of a start under a mark of this boot ends with.
const REBOOT: &str = "reboot the host before the next bind";

/// `quiet` is the read of the stop mark ahead of an environment, made under the owner lock of `state` by a start that has admitted `nvme`: [`proved`] over the recorded controller as the host's kernel shows it, with the proof's pauses slept.
pub(crate) fn quiet(host: &Host, nvme: &Recorded, state: &Path, boot: &str) -> Result<(), String> {
    let controller = OnHost {
        host: &host.0,
        kernel: &SysfsKernel,
        bdf: nvme.bdf(),
    };
    proved(
        host,
        &controller,
        nvme.bdf(),
        std::thread::sleep,
        state,
        boot,
    )
}

/// `proved` reads the stop mark of `state` ahead of an environment, and lifts a mark of this boot behind the proof that `controller`, the volume's controller at `bdf`, is quiet while it cannot write memory, and by nothing else. Its caller holds the owner lock of `state` and has started no environment. A mark of this boot is the mark a killed owner leaves: for it `proved` takes the lock of the controller's address as the driver's attach takes it, reads the host's hugepage counts, and walks the proof, all under both locks; the proof's last step is [`lifted`]. The address lock is given back with the return, ahead of the driver's own. Every other reading is [`marked`]'s, with no call of `controller`: no mark and a stale mark pass, and a malformed one refuses.
///
/// # Errors
///
/// [`marked`]'s line for a malformed mark. Under a mark of this boot, one line that names what refused, the address lock, a hugepage count or the proof's step, and ends with the standing words on the reboot. The mark stands behind every refusal ahead of the removal, and behind a removal that finds other bytes at its name: the removal takes an entry only while it holds this boot's id. A removal that fails behind its unlink answers for the mark itself.
pub(crate) fn proved<C: Controller>(
    host: &Host,
    controller: &C,
    bdf: &str,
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
    let locks = host.0.under_root(Path::new(bind::DEVICE_LOCKS));
    let _address = bind::DeviceLock::acquire(&locks, bdf).map_err(|error| {
        let held = format_args!("the lock of the controller's address: {:?}", error.kind());
        refused(&held)
    })?;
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
