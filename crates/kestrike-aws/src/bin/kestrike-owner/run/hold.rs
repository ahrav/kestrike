use std::io::Write;
use std::sync::{Mutex, PoisonError};

use kestrike::bind::supervise::CUSTODY;
use kestrike::host::range_process::RESET;
use kestrike::native::{
    Drained, Ended, Handoff, LEFT, ReleaseStage, Stage, StartError, Supervisor, last_line, leave,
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
    Ends(Last),
}

/// What a run that ends in the place of a park holds for its last line, from ahead of its devices: the
/// handle on the handoff in front of standard error, and the room of one line of it.
///
/// NOTHING IS ALLOCATED ON THE WAY TO THE END: the room is taken where this value is made, and a clone
/// takes a room of its own where it is cloned, so the run makes each of them ahead of the bring-up that
/// starts its devices. The end makes its line in that room and the handoff's queue takes the room as it
/// stands ([`Unproven::hold_as`]).
pub(crate) struct Last {
    lines: Drained,
    /// The room of the last line; empty once an end took it, and where the room could not be had.
    room: Mutex<Vec<u8>>,
}

impl Last {
    fn over(lines: Drained) -> Self {
        let room = Mutex::new(lines.room());
        Self { lines, room }
    }
}

impl Clone for Last {
    fn clone(&self) -> Self {
        Self::over(self.lines.clone())
    }
}

impl Unproven {
    /// What a run with its devices' memory in named files (`files`), or with none, does behind a stop that is
    /// not proven. The run calls this, and clones the value, ahead of the bring-up that starts its devices:
    /// each takes the room of a last line from `err` there ([`Last`]).
    pub(crate) fn of(files: bool, err: &Handoff) -> Self {
        match files {
            true => Self::Ends(Last::over(err.drained())),
            false => Self::Parks,
        }
    }

    pub(crate) fn hold(&self, why: &str) -> ! {
        self.hold_as(End::Left, why)
    }

    /// Ends the process with the status of `end` behind one line on standard error that names `why` and the
    /// panic the process kept, or parks where the run keeps its custody ([`parks`]).
    ///
    /// NOTHING IS ALLOCATED ON THE WAY TO THE END: the line is made in the room that this value took ahead of
    /// the run's devices ([`last_line`]) and is offered, as it stands, to the handoff in front of standard
    /// error, behind the run's earlier lines. The end waits for that handoff twice, each within [`DRAIN`] and
    /// by a wait that hands its error back: once ahead of the offer, so the line finds a free slot, and once
    /// behind it, for the line's write. Then the process leaves with its status ([`leave`]). A refused
    /// allocation would end the process by a signal in the place of that status, and for a cycle that has
    /// ended the status alone bars the next start.
    ///
    /// The last words can be lost, and the status stands: where the handoff refuses the line, because its
    /// queue is still full behind the first wait or it has ended; where the room could not be had or another
    /// end of this value took it; and where the host turns a wait down, which ends that wait at once. The
    /// line keeps its head, its instruction and its line feed whatever the length of `why` and of the kept
    /// panic, which are cut to what [`LINE`] leaves beside them.
    ///
    /// THE RESET STANDS IN THE ACT: the instruction of an end by [`End::Cycle`] is [`RESET`] and behind it
    /// [`LEFT`], and of every other end [`LEFT`] alone. The supervisor starts no child behind status 9, so
    /// the line sets the operator's reset ahead of what the next start does, and `why` leaves the sentence
    /// to this act, which no cut reaches.
    pub(crate) fn hold_as(&self, end: End, why: &str) -> ! {
        let Self::Ends(last) = self else { parks(why) };
        let mut room =
            std::mem::take(&mut *last.room.lock().unwrap_or_else(PoisonError::into_inner));
        let _ = last.lines.within(DRAIN);
        if room.capacity() >= LINE {
            let reason = match kept_panic() {
                Some(panicked) => [why, "; ", panicked],
                None => [why, "", ""],
            };
            let act: &[&str] = match end {
                End::Cycle => &["; ", RESET, "; ", LEFT],
                _ => &["; ", LEFT],
            };
            room.resize(LINE, 0);
            let line = last_line(&mut room, "", HEAD, &reason, act).1.len();
            room.truncate(line);
            let _ = last.lines.offer_made(room);
            let _ = last.lines.within(DRAIN);
        }
        leave(end.status())
    }
}

const KEPT: &str =
    "the process keeps its custody: the host's IOMMU contains its devices, so end the process";

/// The longest line a run that keeps its custody writes, in bytes with its line feed: a pipe takes a line of
/// this length whole or not at all.
const LINE: usize = 4096;

/// What a run's own line opens with.
const HEAD: &str = "kestrike-owner: run: ";

/// The park of a run that keeps its custody: one line on standard error that names `why` and the panic the
/// process kept, the same line under the custody tag on standard output, and the calling thread held for good.
///
/// NOTHING IS ALLOCATED ON THE WAY TO THE PARK: the line is made in an array of this frame and written from
/// it, one write a stream, and the park asks for nothing. The dataplane's supervisor comes here behind a stop
/// that is not shown, where a refused allocation would end the process in the place of its line and its
/// park. This program sends no request to a controller: the line and the park are its whole answer. The
/// line keeps its tag, its instruction ([`KEPT`]) and its line feed whatever the length of `why` and of the
/// kept panic: the two are cut, at a character's boundary, to what [`LINE`] leaves beside them
/// ([`last_line`]). A run that ends in the place of a park has its own rule ([`Unproven::hold_as`]), and an
/// end of the process by another cause can come ahead of either.
fn parks(why: &str) -> ! {
    let mut room = [0_u8; LINE];
    let reason = match kept_panic() {
        Some(panicked) => [why, "; ", panicked],
        None => [why, "", ""],
    };
    let (error, output) = last_line(&mut room, CUSTODY, HEAD, &reason, &["; ", KEPT]);
    let _ = std::io::stderr().lock().write_all(error);
    let _ = std::io::stdout().lock().write_all(output);
    loop {
        std::thread::park();
    }
}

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
