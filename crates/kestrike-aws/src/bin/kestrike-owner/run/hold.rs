use std::io::Write;
use std::sync::mpsc;

use kestrike::bind::supervise::CUSTODY;
use kestrike::native::{
    Drained, Ended, Handoff, LEFT, ReleaseStage, Stage, StartError, Supervisor, leave,
};

use super::exits::End;
use super::lines::{DRAIN, kept_panic};

/// Whether a start that ended `ended` left a device that may still write memory: its bring-up reached the
/// environment's stage, whose probe turns a function's bus mastering on, and its release shows no proven
/// stop behind it. A start that was refused ahead of the environment's stage reached no device, and neither
/// did one whose environment refused ahead of the call of its native initialization, by the environment's
/// own class of its refusals (`EnvError::probed`), which this rule reads and does not copy: a configuration
/// it cannot take, and a pin of device memory that refused before the libraries started, as on a posture
/// that cannot be read. A release that ran to its end through the port's stop shows each stop proven, the
/// caller's ahead of the port's, and so does a held release whose stages hold the port's stop and the
/// registration's undo. A start refused at its environment's stage or at its registration registered
/// nothing, so its release has no undo to run: there the port's stop stage is the stop of the network function,
/// no controller was attached, and a release held behind that stage, at the environment's finish or at the
/// arena's release, shows each stop proven.
pub(crate) fn in_reach<R, E>(ended: &Ended<R, E>) -> bool {
    let ahead = match &ended.body {
        Err(StartError::Environment(refused)) => !refused.probed(),
        Err(refused) => matches!(refused.stage(), None | Some(Stage::Arena)),
        Ok(_) => false,
    };
    let stopped = |ran: &[ReleaseStage]| ran.contains(&ReleaseStage::PortStop);
    let unregistered = matches!(
        &ended.body,
        Err(StartError::Environment(_) | StartError::Registration(_))
    );
    let proven = match &ended.release {
        Ok(report) => stopped(&report.stages),
        Err(held) => stopped(&held.ran) && (unregistered || held.ran.contains(&ReleaseStage::Undo)),
    };
    !ahead && !proven
}

/// What a run does behind a stop that is not proven.
#[derive(Clone)]
pub(crate) enum Unproven {
    Parks,
    Ends(Drained),
}

impl Unproven {
    pub(crate) fn of(files: bool, err: &Handoff) -> Self {
        match files {
            true => Self::Ends(err.drained()),
            false => Self::Parks,
        }
    }

    pub(crate) fn hold(&self, why: &str) -> ! {
        self.hold_as(End::Left, why)
    }

    pub(crate) fn hold_as(&self, end: End, why: &str) -> ! {
        let panicked = kept_panic().map(|panicked| format!("; {panicked}"));
        let panicked = panicked.unwrap_or_default();
        let head = format!("kestrike-owner: run: {why}{panicked}");
        let Self::Ends(lines) = self else {
            let line = format!("{head}; {KEPT}");
            // The custody line goes to standard output first, so it does not wait on standard error, which
            // can be a full pipe that nobody reads and whose write then never returns. A write that either
            // stream refuses stops neither the other write nor the park. A standard output that takes no
            // byte holds the line on standard error back the same way.
            let _ = std::io::stdout()
                .lock()
                .write_all(format!("{CUSTODY}{line}\n").as_bytes());
            let _ = writeln!(std::io::stderr().lock(), "{line}");
            loop {
                std::thread::park();
            }
        };
        lines.within(DRAIN);
        let (writing, written) = mpsc::channel::<()>();
        let line = std::thread::Builder::new().spawn(move || {
            let _writing = writing;
            let _ = writeln!(std::io::stderr().lock(), "{head}; {LEFT}");
        });
        if line.is_ok() {
            let _ = written.recv_timeout(DRAIN);
        }
        leave(end.status())
    }
}

const KEPT: &str =
    "the process keeps its custody: the host's IOMMU contains its devices, so end the process";

/// The supervisor of the dataplane's port, of its recoveries and of its teardown watchdog: asked to contain,
/// it goes on as [`Unproven::hold`] does and observes no containment.
pub(crate) struct Parked(pub(crate) Unproven);

impl Supervisor for Parked {
    fn contain(&self) {
        (self.0).hold("a stop of the dataplane stayed unproven or passed its deadline");
    }

    fn leaves(&self) -> bool {
        matches!(self.0, Unproven::Ends(_))
    }
}
