use std::io::Write;
use std::sync::{OnceLock, mpsc};

use kestrike::bind::supervise::custody_head;
use kestrike::host::cycle::CycleEnd;
use kestrike::host::panic_note::Mark;
use kestrike::native::{
    Drained, Ended, Handoff, LEFT, ReleaseStage, Stage, StartError, Supervisor, leave,
};
use kestrike::storage::store::SharedTally;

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

/// The store cycle of the process's one tenure: the tally its store client keeps and the mark of the panics
/// that stood ahead of it. A process of several owners sets none.
static CYCLE: OnceLock<(SharedTally, Mark)> = OnceLock::new();

/// Keeps what [`cycle_lost`] reads, from the tenure's first act on.
pub(crate) fn begun(tally: SharedTally, panics: Mark) {
    let _ = CYCLE.set((tally, panics));
}

/// Whether the tenure's store cycle ended, or the process kept a panic since the tenure began, behind which no
/// proof stands that it did not. It reads the client's whole tally at the call, on whichever thread and wherever
/// the client stands, so a request that no serving turn read counts. A request that is still out does not.
pub(crate) fn cycle_lost() -> bool {
    let lost = |(tally, panics): &(SharedTally, Mark)| {
        CycleEnd::of(&tally.read()).is_some() || panics.struck()
    };
    CYCLE.get().is_some_and(lost)
}

/// The act that a lost cycle asks for, in the line of an end that leaves a device.
pub(crate) const RESET: &str = "no start follows until an operator has made the reset";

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

    /// Ends or parks the process behind `why`, as the cycle's end where the tenure lost its store cycle: an end of
    /// [`End::Left`] has the next child behind it, whose proofs of a quiet device say nothing of the store.
    pub(crate) fn hold(&self, why: &str) -> ! {
        match cycle_lost() {
            true => self.hold_as(End::Cycle, &format!("{why}; {RESET}")),
            false => self.hold_as(End::Left, why),
        }
    }

    /// Ends the process with the status of `end`, or parks it. A process that parks has no status, so for a cycle's
    /// end its custody line states that one for its supervisor, ahead of the line on standard error, whose reader
    /// can hold the write.
    pub(crate) fn hold_as(&self, end: End, why: &str) -> ! {
        let panicked = kept_panic().map(|panicked| format!("; {panicked}"));
        let panicked = panicked.unwrap_or_default();
        let head = format!("kestrike-owner: run: {why}{panicked}");
        let Self::Ends(lines) = self else {
            let line = format!("{head}; {KEPT}");
            let stated = (end == End::Cycle).then_some(end.status());
            let _ = std::io::stdout()
                .lock()
                .write_all(format!("{}{line}\n", custody_head(stated)).as_bytes());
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
