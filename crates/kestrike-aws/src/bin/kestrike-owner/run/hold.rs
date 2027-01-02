use std::io::Write;
use std::sync::Arc;
use std::sync::mpsc;

use kestrike::bind::supervise::CUSTODY;
use kestrike::native::{
    Drained, Ended, Handoff, LEFT, ReleaseStage, Stage, StartError, Supervisor, leave,
};

use super::exits::End;
use super::lines::{DRAIN, kept_panic};
use super::stage::{Given, Way, wall_us};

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

/// What a run does behind a stop that is not proven. A run that ends there names the word on the controller
/// its stage attached, where it has a stage ([`Unproven::naming`]).
#[derive(Clone)]
pub(crate) enum Unproven {
    Parks,
    Ends(Drained, Option<Arc<Given>>),
}

impl Unproven {
    pub(crate) fn of(files: bool, err: &Handoff) -> Self {
        match files {
            true => Self::Ends(err.drained(), None),
            false => Self::Parks,
        }
    }

    /// The same rule for a run whose stage shares `given` with it: where the run ends behind a stop that is
    /// not proven, it says that the controller is not given back, where the stage attached one and the run
    /// has said no line of it (GIVEN-BACK-SAID of `stage`). A run that parks ends nothing and names none.
    pub(crate) fn naming(self, given: &Arc<Given>) -> Self {
        match self {
            Self::Ends(lines, _) => Self::Ends(lines, Some(Arc::clone(given))),
            Self::Parks => Self::Parks,
        }
    }

    pub(crate) fn hold(&self, why: &str) -> ! {
        self.hold_as(End::Left, why)
    }

    pub(crate) fn hold_as(&self, end: End, why: &str) -> ! {
        let panicked = kept_panic().map(|panicked| format!("; {panicked}"));
        let panicked = panicked.unwrap_or_default();
        let head = format!("kestrike-owner: run: {why}{panicked}");
        let Self::Ends(lines, given) = self else {
            let line = format!("{head}; {KEPT}");
            let _ = writeln!(std::io::stderr().lock(), "{line}");
            let _ = std::io::stdout()
                .lock()
                .write_all(format!("{CUSTODY}{line}\n").as_bytes());
            loop {
                std::thread::park();
            }
        };
        lines.within(DRAIN);
        // GIVEN-BACK-SAID: the line is made ahead of the helper thread and written by it behind the run's
        // last line, inside the one wait that line has, so it delays the process's end by nothing more.
        let left = given.as_ref();
        let left = left.and_then(|given| given.says(Way::Left, wall_us()));
        let (writing, written) = mpsc::channel::<()>();
        let line = std::thread::Builder::new().spawn(move || {
            let _writing = writing;
            let _ = writeln!(std::io::stderr().lock(), "{head}; {LEFT}");
            if let Some(left) = left {
                let left = format!("kestrike-owner: run: {left}\n");
                let _ = std::io::stdout().lock().write_all(left.as_bytes());
            }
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
        matches!(self.0, Unproven::Ends(..))
    }
}
