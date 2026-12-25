//! The read of the stop mark ahead of an environment, where the proof that the volume's controller is quiet while it cannot write memory lifts a mark of this boot.
//!
//! The file stands in the head form alone: the proof and its route are the crate's `storage::device::spdk::quiet`, which the start commit's crate lacks, and the start form of the binding file holds the read as the standing refusal of a mark of this boot.
//!
//! Here the read makes no proof: [`proved`] is the standing read, [`marked`], so a mark of this boot refuses the start and stands.

use std::path::Path;
use std::time::Duration;

use super::super::super::super::quiet::{Controller, OnHost};
use super::super::measure::marked;
use super::{Host, Recorded, SysfsKernel};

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

/// `proved` reads the stop mark of `state` ahead of an environment. It calls no controller and lifts no mark: every reading is [`marked`]'s, so a mark of this boot refuses.
///
/// # Errors
///
/// [`marked`]'s line.
pub(crate) fn proved<C: Controller>(
    _: &Host,
    _: &C,
    _: &str,
    _: impl FnMut(Duration),
    state: &Path,
    boot: &str,
) -> Result<(), String> {
    marked(state, boot)
}
