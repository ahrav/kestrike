//! The command beside an owner that was armed at an instant of the capture pass: `capture` orders the pass and shows
//! its hold.
//!
//! Invariant:
//!
//! - HOLD-SHOWN: `capture` prints the instant's line only behind a record of the owner that states the pass there.

use std::io::Write;

use super::super::cell::binding::Host;
use super::super::cell::commands::{self, Var, last_open, own_euid, stated_as};
use super::super::cell::exercise::{Exercise, reserved};
use super::super::cell::inputs::Reader;
use super::super::cell::measure::{clock_us, inside, tagged};
use super::super::cell::tools::Printed;
use super::commands::usage;
use super::crash::{At, StateDir, Timing, WATCH, failed, window};
use super::instants::{self, Armed, INSTANT, Record, line};
use super::pass::{Order, Stage, unshown};

/// `capture` reserves 2 state-directory entries: its ask and the ask's staging name.
const RESERVE: usize = 2;

/// The cycle's last start as a command of this module takes it: an accepted open that was armed at `stage` and stands
/// behind no earlier start. `exercise` names the state directory by the hold that the command took of it.
struct Tenure {
    exercise: Exercise,
    _hold: std::fs::File,
    stage: Stage,
    ordinal: u64,
    session: u64,
}

impl Tenure {
    /// # Errors
    ///
    /// The refusal of the state directory, of the workload and of a record it reads, and an error for a last start
    /// whose open names no session, that was armed at no instant of the pass or that stands behind an earlier one.
    fn of(exercise: &Exercise, state: StateDir, command: &str) -> Result<Self, String> {
        let hold = state.held(
            &exercise.base.state,
            &[("WORKLOAD", exercise.workload.as_path())],
        )?;
        let mut exercise = exercise.clone();
        exercise.base.state = commands::pinned(&hold);
        let (base, dir) = (&exercise.base, exercise.base.state.as_path());
        reserved(dir, command, RESERVE)?;
        let workload = exercise.snapshot()?;
        let (ordinal, opening) = last_open(&exercise, &workload)?;
        let armed = Armed::read(dir, base, ordinal)?.and_then(|armed| armed.instant.pass());
        let stage = armed.ok_or_else(|| {
            let name = Reader::name(INSTANT);
            format!("{name}: start {ordinal} was armed at no instant of the capture pass")
        })?;
        if let Some((before, _)) = instants::earlier(dir, base, ordinal)? {
            return Err(format!(
                "start {ordinal} stands behind start {before} of the cycle and arms no hold"
            ));
        }
        let session = opening.session;
        let session = session
            .ok_or_else(|| format!("the open record of start {ordinal} names no session"))?;
        Ok(Self {
            _hold: hold,
            stage,
            ordinal,
            session,
            exercise,
        })
    }

    fn at(&self) -> At<'_> {
        let base = &self.exercise.base;
        (&base.state, base, self.ordinal)
    }

    /// # Errors
    ///
    /// For a record that does not state the pass at the armed instant.
    fn held(&self, record: Record) -> Result<Record, String> {
        match &record.pass {
            Some(pass) if pass.stands_at(self.stage) => Ok(record),
            pass => Err(unshown(self.ordinal, self.stage, pass.as_ref())),
        }
    }
}

fn commanded(var: Var<'_>, command: impl FnOnce(&Exercise, Timing<'_>) -> i32) -> i32 {
    match stated_as(var, (0, (own_euid(), &Host::system()))) {
        Ok(exercise) => {
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            command(&exercise, timing)
        }
        Err(why) => usage(&why),
    }
}

pub(super) fn capture_command(var: Var<'_>) -> i32 {
    commanded(var, |exercise, timing| {
        capturing(exercise, StateDir::Of(0), timing, &mut Printed)
    })
}

/// `capturing` orders the one pass of the armed tenure and waits for a record that states it at the armed instant. It
/// prints `HELD` with that record and then `INSTANT` with the instant's word on a line of its own, each flushed, and
/// waits until it is ended or its limit passes. The hold does not rest on the command: it stands until a release or
/// the tenure's end.
///
/// It exits 2 for what [`Tenure::of`] refuses, 1 where the order cannot be published, where no record states the hold
/// inside the limit, as behind a pass that passed the instant by, and where a line cannot be written, and 0 at its
/// limit behind its two lines.
pub(super) fn capturing(
    exercise: &Exercise,
    state: impl Into<StateDir>,
    (clock, pause): Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let tenure = match Tenure::of(exercise, state.into(), "capture") {
        Ok(tenure) => tenure,
        Err(why) => return usage(&why),
    };
    let (dir, base, ordinal) = tenure.at();
    let word = tenure.stage.word();
    let held = window(clock, base.limit_s).and_then(|limit_us| {
        instants::ordering(dir, base, ordinal, Some(Order::Start))?;
        loop {
            let record = Record::read(dir, base, ordinal)?;
            if !inside(clock(), limit_us) {
                return Err(format!(
                    "no record of start {ordinal} states the pass at {word} inside the limit"
                ));
            }
            let own = record.filter(|record| record.session == tenure.session);
            if let Some(Ok(record)) = own.map(|record| tenure.held(record)) {
                return Ok((record, limit_us));
            }
            pause(WATCH);
        }
    });
    let (record, limit_us) = match held {
        Ok(held) => held,
        Err(why) => return failed(&why),
    };
    let lines =
        tagged(out, "HELD", line(&record).trim_end()).and_then(|()| tagged(out, "INSTANT", word));
    if let Err(error) = lines {
        return failed(&format!("standard output: {:?}", error.kind()));
    }
    while inside(clock(), limit_us) {
        pause(WATCH);
    }
    0
}
