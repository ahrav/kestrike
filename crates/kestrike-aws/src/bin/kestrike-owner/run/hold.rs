//! Keeping the process while a device may still write its memory.
//!
//! A controller or a port whose stop is not proven, and a function the environment probed and no stop
//! followed, may still write the memory it was given. So nothing it could reach is released and the process
//! does not end: [`hold`] parks the calling thread for good, with what it was handed still allocated, with
//! the arena mapped where it stands and with the owner lock held. That holds on every host, with an IOMMU
//! or without one. On a host its configuration lists as one that may run without an IOMMU the mark of the
//! boot stands beside it, laid ahead of the start's first hugepage and never lifted on this path: where the
//! held process is ended from outside, the boot's next start reads the mark and is refused. A held process
//! ends by no stop request; containing the host is its operator's.

use std::io::Write;

use kestrike::native::{Ended, EnvError, ReleaseStage, Stage, StartError, Supervisor};

/// Whether a start that ended `ended` left a device that may still write memory: its bring-up reached the
/// environment's stage, whose probe turns a function's bus mastering on, and its release shows no proven
/// stop behind it. A start that was refused ahead of the environment's stage reached no device, and neither
/// did one whose environment refused its configuration, a hugepage directory it cannot name or a core at or
/// above its limit: that refusal stands ahead of the environment's first native step and started nothing
/// (`EnvError::Config`). A release that ran to its end through the port's stop shows each stop proven, the
/// caller's ahead of the port's, and so does a held release whose stages hold the port's stop and the
/// registration's undo.
pub(crate) fn in_reach<R, E>(ended: &Ended<R, E>) -> bool {
    let ahead = match &ended.body {
        Err(StartError::Environment(EnvError::Config)) => true,
        Err(refused) => matches!(refused.stage(), None | Some(Stage::Arena)),
        Ok(_) => false,
    };
    let stopped = |ran: &[ReleaseStage]| ran.contains(&ReleaseStage::PortStop);
    let proven = match &ended.release {
        Ok(report) => stopped(&report.stages),
        Err(held) => stopped(&held.ran) && held.ran.contains(&ReleaseStage::Undo),
    };
    !ahead && !proven
}

/// Writes `why` once on standard error and parks the calling thread for good. A line standard error
/// refuses is dropped: the write signals are ignored for the process ahead of its first word, so the write
/// fails as a write.
pub(crate) fn hold(why: &str) -> ! {
    let _ = writeln!(
        std::io::stderr().lock(),
        "kestrike-owner: run: {why}; the process keeps its custody until the host is contained"
    );
    loop {
        std::thread::park();
    }
}

/// The supervisor of the dataplane's port, of its recoveries and of its teardown watchdog: asked to contain,
/// it keeps the process ([`hold`]) and observes no containment.
pub(crate) struct Parked;

impl Supervisor for Parked {
    fn contain(&self) {
        hold("a stop of the dataplane stayed unproven or passed its deadline");
    }
}
