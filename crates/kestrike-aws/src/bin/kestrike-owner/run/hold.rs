use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use kestrike::bind::supervise::CUSTODY;
use kestrike::native::{
    Drained, Ended, Handoff, LEFT, ReleaseStage, Stage, StartError, Supervisor, leave,
};

use super::exits::End;
use super::lines::{DRAIN, kept_panic};
use super::tenure::Cycle;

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

/// What a run does behind a stop that is not proven. A run that ends keeps, beside the lines it drains,
/// whether its store cycle was read as ended or as not proven ([`Unproven::cycle_read`]), which
/// every copy of the value shares: the body holds one and the supervisor of the port and of the teardown
/// watchdog another, and a start of several owners builds the value over the flag that a range sets
/// ([`Unproven::over`]).
///
/// A LOST CYCLE IS KNOWN WHERE IT IS FIRST SEEN: the value is set in the turn that reads the cycle's end,
/// ahead of every stop behind that turn, and each hold and each caught unwind asks it ([`Unproven::hold`],
/// [`Unproven::resets`]). A cycle that nobody has read yet is not known, and a hold ahead of its reading
/// ends as a hold behind a whole cycle does.
#[derive(Clone)]
pub(crate) enum Unproven {
    Parks,
    Ends(Drained, Arc<AtomicBool>),
}

/// What a hold behind a cycle that ended or is not proven adds to its cause: the instruction of the status
/// it ends with.
const RESET: &str = "no start follows until an operator has made the reset";

impl Unproven {
    pub(crate) fn of(files: bool, err: &Handoff) -> Self {
        Self::over(files, err, Arc::default())
    }

    /// [`of`](Self::of) over `reset`, a flag that another reader of the store cycle sets where it reads the
    /// cycle as ended or as not proven: the flag of the several ranges, which a range sets where it sets
    /// its own, so each hold of the process asks the value the range set.
    pub(crate) fn over(files: bool, err: &Handoff, reset: Arc<AtomicBool>) -> Self {
        match files {
            true => Self::Ends(err.drained(), reset),
            false => Self::Parks,
        }
    }

    /// Whether the store cycle was read as ended or as not proven, by any copy of this value: what a
    /// caught unwind asks, as a hold does. `false` for a run that parks, which ends with no status.
    pub(crate) fn resets(&self) -> bool {
        matches!(self, Self::Ends(_, reset) if reset.load(Ordering::Acquire))
    }

    /// Makes `cycle`, a reading of the store cycle, known to each hold and each caught unwind behind it.
    /// The turn that reads the cycle's end calls this in the act that keeps the end, and the body calls it
    /// once more where it has its end, for a cycle that no turn read and that its whole reading finds
    /// ended or not proven, ahead of its return and so ahead of the release: the port and the teardown
    /// watchdog ask their supervisor inside the release, ahead of the place where the returned end takes
    /// its status.
    pub(crate) fn cycle_read(&self, cycle: Cycle) {
        if let Self::Ends(_, reset) = self
            && cycle != Cycle::Whole
        {
            reset.store(true, Ordering::Release);
        }
    }

    /// Ends or parks the run behind a stop that is not proven. THE CYCLE'S STATUS WINS: behind a cycle
    /// that was read as ended or as not proven, the run ends with [`End::Cycle`], whose status forbids the
    /// next start, and its line says so; else with [`End::Left`], whose status permits one.
    pub(crate) fn hold(&self, why: &str) -> ! {
        match self {
            Self::Ends(_, reset) if reset.load(Ordering::Acquire) => {
                self.hold_as(End::Cycle, &format!("{why}; {RESET}"))
            }
            _ => self.hold_as(End::Left, why),
        }
    }

    pub(crate) fn hold_as(&self, end: End, why: &str) -> ! {
        let panicked = kept_panic().map(|panicked| format!("; {panicked}"));
        let panicked = panicked.unwrap_or_default();
        let head = format!("kestrike-owner: run: {why}{panicked}");
        let Self::Ends(lines, _) = self else {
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
        matches!(self.0, Unproven::Ends(..))
    }
}
