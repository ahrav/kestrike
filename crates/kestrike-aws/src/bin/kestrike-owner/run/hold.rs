//! Keeping the process while a device may still write its memory.
//!
//! A controller or a port whose stop is not proven, and a function the environment probed and no stop
//! followed, may still write the memory it was given. So nothing it could reach is released and the process
//! does not end: [`hold`] parks the calling thread for good, with what it was handed still allocated and with
//! the owner lock held. The arena stands mapped where the release left it mapped: behind a held release it
//! stands, and behind a start that was refused at the environment's stage or behind it, whose release ran to
//! its end, it is unmapped, and what a probed function could reach is the environment's own pages, which
//! stay while the process lives. That holds on every host, with an IOMMU or without one. On a host its
//! configuration lists as one that may run without an IOMMU the mark of the boot stands beside it, laid
//! ahead of the start's first hugepage and never lifted on this path: where the held process is ended from
//! outside, the boot's next start reads the mark and is refused. A held process ends by no stop request;
//! containing the host is its operator's.
//!
//! A teardown that passes its deadline keeps the process as well, whatever its stops had proven: the
//! watchdog asks [`Parked`] to contain on its own thread, which is held there, and the watchdog's drop joins
//! that thread, so the run's thread waits inside the release for good and no end is returned.

use std::io::Write;

use kestrike::native::{Ended, EnvError, ReleaseStage, Stage, StartError, Supervisor};

use super::lines::kept_panic;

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

/// Writes `why` once on standard error and parks the calling thread for good. Where the process's hook kept
/// a panic (`lines::kept_panic`), the line holds its text behind `why`: a kept process never reaches the
/// run's end, which would name it. A line standard error refuses is dropped: the write signals are ignored
/// for the process ahead of its first word, so the write fails as a write.
pub(crate) fn hold(why: &str) -> ! {
    let panicked = kept_panic().map(|panicked| format!("; {panicked}"));
    let panicked = panicked.unwrap_or_default();
    let _ = writeln!(
        std::io::stderr().lock(),
        "kestrike-owner: run: {why}{panicked}; the process keeps its custody until the host is contained"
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
