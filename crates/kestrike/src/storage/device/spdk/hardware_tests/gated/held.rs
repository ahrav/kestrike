//! The two commands that wait for the cycle's hold: the gated `start` of a state whose hold stands in the
//! start itself, and the case `fill`.
//!
//! Invariants:
//!
//! - LINE-BEHIND-TRIP: `HELD <name>` and `INSTANT <name>` are printed only behind the cycle's trip record
//!   ([`hold_of`]), which the recording wrapper replaces in one synced act once its hold stands. A `start`
//!   prints its line only for the hold of the tenure it launched, and a `fill` only for a hold that came
//!   to stand since it began, or, in a cycle held in its start, behind the pattern record it published
//!   itself: each line is printed once in a cycle.
//! - HELD-LEAVES-THE-UNIT: A held `start` runs the cell's own launch over [`Tripping`], which ends the
//!   launch's wait for the open record once the trip record of the launched tenure stands and then keeps
//!   the launch's unwind from stopping the unit and from releasing the device. The start ends 0 behind
//!   its line, with the unit at its hold and no open record written. With no trip record the launch ends as
//!   the cell's does: at the unit's open record, at the unit's end or at the limit.
//! - NO-TRIP-FAILS: A fill whose operations ended beside no trip record ends with the cell fill's status, or
//!   1 for a 0, and a fill of a cycle held in its start that finds no trip record ends 1: each ahead of any
//!   line. Behind its line the fill does not end by itself.
//! - STATED-END: At the state `activation-write` alone, the cycle ends at its second start's refusal. A later
//!   tenure of such a cycle whose open was refused leaves the record `cell-refusal.<ordinal>` with the code
//!   and the reason of its refusal, the owner's own word ([`refusal_noted`]). The start that launched it
//!   prints that refusal as one line, `REFUSED`, and ends 0 where it is the cache's retained refusal of
//!   the fresh sequence, the code `local` with the reason `Retained`, behind the cycle's hold of that state
//!   ([`refused_end`]); every other refusal there keeps the launch's status. At every other state a
//!   refused start prints and ends as the cell's does.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde_json::{Value, json};

use super::super::cell::binding::Host;
use super::super::cell::commands::{self, Var, own_euid, remote, roomed, stated_as, told};
use super::super::cell::exercise::{Exercise, FILL_RESERVE, last_start};
use super::super::cell::inputs::{Base, Launch, Reader};
use super::super::cell::measure::tagged;
use super::super::cell::state;
use super::super::cell::tools::Printed;
use super::super::cell::units::{Live, POLL, Runner, Stopped, Units, Unlaunched};
use super::commands::{named, usage};
use super::hold::{self, Trip};
use super::instant::{self, Instant};
use super::reading;

/// The tag of the line a held `start` prints behind its tenure's trip record.
pub(crate) const HELD_TAG: &str = "HELD";
/// The tag of the line a `fill` prints behind the cycle's trip record.
pub(crate) const INSTANT_TAG: &str = "INSTANT";
/// The name of the cycle's pattern record, which the cell's fill publishes and its check demands of an
/// opened owner. The cell's constant is private to its commands; a case holds the two equal.
pub(crate) const PATTERN: &str = "cell-pattern";
/// Why a held start's wait and unwind end: the reason the units' listing and showing give once the trip
/// record of the launched tenure stands.
pub(crate) const HOLD_STANDS: &str = "the tenure's hold stands: its trip record is written, and its unit \
                                      stays at the hold with no open record";
/// The tag of the line a later start at `activation-write` prints of its owner's refusal.
pub(crate) const REFUSED_TAG: &str = "REFUSED";
/// The name, ahead of the start's ordinal, of the record a later tenure at `activation-write` leaves of its
/// refused open.
pub(crate) const REFUSAL: &str = "cell-refusal";
/// The refusal a cycle at `activation-write` ends at, by its code and its reason: the cache's retained
/// refusal of the fresh sequence, which the next start meets at its local-record step.
pub(crate) const RETAINED: (&str, &str) = ("local", "Retained");

/// A refused open as the owner that met it states it: the code and the reason.
pub(crate) type Refusal = (String, Option<String>);

fn refusal_line(of: (&str, u64, u64, &str), (code, reason): (&str, Option<&str>)) -> String {
    let (run, cycle, ordinal, started) = of;
    let value = json!({
        "record": REFUSAL, "form": 1, "run": run, "cycle": cycle, "ordinal": ordinal,
        "started": started, "code": code, "reason": reason,
    });
    format!("{value}\n")
}

/// `refusal_noted` publishes the record of the refused open of the start `ordinal` of `base`: the run, the
/// cycle, the ordinal, the digest of the start's record, and the code and the reason of `refused`. A
/// record that does not publish is told: the start then prints no line for it and ends as the cell's.
pub(crate) fn refusal_noted(base: &Base, ordinal: u64, refused: (&str, Option<&str>)) {
    let dir = base.state.as_path();
    let name = format!("{REFUSAL}.{ordinal}");
    let published = match reading::launched(dir, ordinal) {
        Some(started) => {
            let line = refusal_line((&base.run, base.cycle, ordinal, &started), refused);
            state::publish(dir, &name, line.as_bytes())
                .map_err(|error| format!("{:?}", error.kind()))
        }
        None => Err("the start's record does not read".to_owned()),
    };
    if let Err(why) = published {
        told(format_args!("{name}: {why}"));
    }
}

/// `refusal` is the refusal that the owner of the start `ordinal` of `(run, cycle)` recorded in `dir`: `None`
/// where no record stands, where it does not read, and where it is not, byte for byte, the line that
/// owner writes for what it states beside the start record that stands for the start.
pub(crate) fn refusal(dir: &Path, (run, cycle): (&str, u64), ordinal: u64) -> Option<Refusal> {
    let text = state::read(dir, &format!("{REFUSAL}.{ordinal}")).ok()??;
    let value: Value = serde_json::from_str(text.strip_suffix('\n')?).ok()?;
    let (code, reason) = (value["code"].as_str()?, value["reason"].as_str());
    let started = reading::launched(dir, ordinal)?;
    let own = refusal_line((run, cycle, ordinal, &started), (code, reason));
    (own == text).then(|| (code.to_owned(), reason.map(str::to_owned)))
}

/// `refused_end` is the stated end of a start under `instant` behind a launch that returned `exit`. At
/// every state but `activation-write`, and behind a launch that returned 0, it is `exit` and prints
/// nothing. At that state, where the cycle's hold stands by an earlier start and the owner of the state
/// directory's last start recorded its refusal, it prints `REFUSED` with that refusal's code and reason as
/// one object to `out`, and returns 0 where they are [`RETAINED`]: the cycle ends at that refusal, and its
/// check judges it. Every other refusal, and a line that does not print, return `exit`.
pub(crate) fn refused_end(
    exit: i32,
    base: &Base,
    instant: Option<Instant>,
    out: &mut impl Write,
) -> i32 {
    if exit == 0 || instant != Some(Instant::ActivationWrite) {
        return exit;
    }
    let (dir, scope) = (base.state.as_path(), (base.run.as_str(), base.cycle));
    let last = last_start(dir).unwrap_or(0);
    let held = hold_of(dir, scope, Instant::ActivationWrite);
    let later = held.is_some_and(|trip| trip.of.ordinal < last);
    let Some((code, reason)) = refusal(dir, scope, last).filter(|_| later) else {
        return exit;
    };
    let line = json!({ "code": code, "reason": reason }).to_string();
    if let Err(error) = tagged(out, REFUSED_TAG, &line) {
        told(format_args!("standard output: {:?}", error.kind()));
        return exit;
    }
    match (code.as_str(), reason.as_deref()) == (RETAINED.0, Some(RETAINED.1)) {
        true => 0,
        false => exit,
    }
}

/// The trip record of `dir` where it is the hold of the tenure the writes record there states: the two
/// records' headers are one. `None` where either is missing or unread, and where they differ.
fn recorded(dir: &Path) -> Option<Trip> {
    let trip = Trip::standing(dir).ok()??;
    (hold::standing(dir).ok()?? == trip.of).then_some(trip)
}

/// `hold_of` is the cycle's trip record in `dir`: the record of a hold of `instant`, of `(run, cycle)`, that
/// is the hold of the tenure the writes record there states. `None` where no such record stands.
pub(crate) fn hold_of(dir: &Path, (run, cycle): (&str, u64), instant: Instant) -> Option<Trip> {
    let own = |trip: &Trip| {
        (trip.of.run.as_str(), trip.of.cycle, trip.of.instant) == (run, cycle, instant)
    };
    recorded(dir).filter(own)
}

/// The units of a gated start, with the hold of the tenure the start launches. Every call passes to the
/// start's own units until the trip record of that tenure stands. From then on the listing of the active
/// units and the showing of the unit's environment refuse with [`HOLD_STANDS`]: the cell's launch asks the
/// first while it waits for the open record, so its wait ends, and the second before it stops the unit
/// and releases the device, so it does neither ("start releases nothing while the unit may run"). A launch
/// that asks for a stop has found no hold: from its stop on the value looks for none, so a hold that comes
/// to stand behind the stop's request is none this start leaves its unit at, and the launch ends as the
/// cell's.
pub(crate) struct Tripping<'u, U> {
    units: &'u mut U,
    dir: PathBuf,
    scope: (String, u64),
    /// The start whose unit this value ran, with the digest of its start record: the state directory's
    /// last start when the unit was submitted, which is this start's, published under the lifecycle lock.
    own: Option<(u64, String)>,
    held: Option<Trip>,
}

impl<'u, U> Tripping<'u, U> {
    /// The units of a start of `base`'s run and cycle over the state directory `base` names.
    pub(crate) fn over(units: &'u mut U, base: &Base) -> Self {
        Self {
            units,
            dir: base.state.clone(),
            scope: (base.run.clone(), base.cycle),
            own: None,
            held: None,
        }
    }

    /// Whether the trip record of the tenure this start launched stands: a trip record of the start's run
    /// and cycle that names the start by its ordinal and its start record's digest, beside the writes
    /// record of the same tenure. It is looked for only behind the unit's submission and ahead of a stop
    /// this start asks for, and stays found.
    fn stands(&mut self) -> bool {
        if self.held.is_none()
            && let Some((ordinal, started)) = &self.own
        {
            let own = |trip: &Trip| {
                let (of, scope) = (&trip.of, &self.scope);
                (of.run.as_str(), of.cycle) == (scope.0.as_str(), scope.1)
                    && (of.ordinal, of.started.as_str()) == (*ordinal, started.as_str())
            };
            self.held = recorded(&self.dir).filter(own);
        }
        self.held.is_some()
    }

    /// `ended` is the start's exit behind the cell's launch, which returned `exit`. Where the launch's wait
    /// ended at the hold it prints `HELD` and the state's name to `out` and returns 0: the unit stays at its
    /// hold, and the launch stopped and released nothing. A line that does not print returns 1, with the
    /// reason told. A launch that met no hold returns `exit`.
    pub(crate) fn ended(self, exit: i32, out: &mut impl Write) -> i32 {
        let Some(trip) = self.held else {
            return exit;
        };
        match tagged(out, HELD_TAG, trip.of.instant.name()) {
            Ok(()) => 0,
            Err(error) => {
                let kind = error.kind();
                told(format_args!(
                    "standard output: {kind:?}: the unit stays at its hold"
                ));
                1
            }
        }
    }
}

impl<U: Units> Units for Tripping<'_, U> {
    fn active(&mut self, prefix: &str, limit_us: u64) -> Result<Vec<Live>, String> {
        match self.stands() {
            true => Err(HOLD_STANDS.to_owned()),
            false => self.units.active(prefix, limit_us),
        }
    }

    fn stop(&mut self, unit: &str, limit_us: u64) -> Result<Stopped, String> {
        self.own = None;
        self.units.stop(unit, limit_us)
    }

    fn launched_over(
        &mut self,
        unit: &str,
        state: (u64, u64),
        limit_us: u64,
    ) -> Result<(), String> {
        self.units.launched_over(unit, state, limit_us)
    }
}

impl<U: Runner> Runner for Tripping<'_, U> {
    fn run(&mut self, words: &[String]) -> Result<(), Unlaunched> {
        let last = last_start(&self.dir).ok().filter(|ordinal| *ordinal > 0);
        self.own = last.and_then(|last| Some((last, reading::launched(&self.dir, last)?)));
        self.units.run(words)
    }

    fn deadline(&self) -> Result<u64, String> {
        self.units.deadline()
    }

    fn shows(
        &mut self,
        unit: &str,
        state: &Path,
        ordinal: u64,
        launch: Option<&Launch>,
    ) -> Result<bool, String> {
        match self.stands() {
            true => Err(HOLD_STANDS.to_owned()),
            false => self.units.shows(unit, state, ordinal, launch),
        }
    }
}

/// The gated fill's command: [`fill_under`] over the cell's own fill, with the park of a command that runs
/// as a process: it returns only with the process's end.
pub(crate) fn fill_command(var: Var<'_>) -> i32 {
    let host = Host::system();
    let caller = (0, (own_euid(), &host));
    let cell = |var: Var<'_>| commands::fill_as(var, caller, remote);
    let stated = |var: Var<'_>| stated_as(var, caller);
    fill_under(var, stated, cell, &mut Printed, &mut || {
        loop {
            std::thread::park();
        }
    })
}

/// What a fill's line has come to: the watcher prints it and the fill's end decides whether it may still
/// be printed, each under the one lock, so a fill that ended prints no line and a line that is out keeps
/// the fill from ending. A line that does not print leaves the fill waiting: it ends as one with no line.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    Waiting,
    Printed,
    Ended,
}

/// Ends the wait for a fill's line where the cell's fill ends, by its return or by an unwind, so the
/// watcher beside it ends too.
struct Ending<'l>(&'l Mutex<Line>);

impl Drop for Ending<'_> {
    fn drop(&mut self) {
        let mut line = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if *line == Line::Waiting {
            *line = Line::Ended;
        }
    }
}

/// `fill_under` is the one composition the command and its cases run: the cycle's fill for the words of
/// `var`, over the cell's fill `cell`, with `park` called behind a printed line. `stated` reads and rules the
/// exercise of those words, as the cell's commands do for their caller. It observes the arm's word
/// once, for the cell's reader and its own. Under `control`, and with no instant, it is the cell's fill and
/// prints no line.
///
/// With a state of a fill it refuses, with 1, a cycle whose trip record stands already: the hold came to
/// stand under no fill of this command's. It then runs `cell` on its own thread beside a watcher, which
/// prints `INSTANT` and the state's name to `out` once the cycle's trip record stands ([`hold_of`]). The
/// fill's operations end, by their own limit, behind an owner that parked at its hold. Behind a printed
/// line the command calls `park`, which does not return in a process, and returns 0 behind one that does.
/// With no line it returns the status of `cell`, or 1 where that is 0.
///
/// With a state whose hold stands in the cycle's first start it runs no fill: the owner is at its hold
/// and answers no request. It publishes the cycle's pattern record as the cell's fill would, since the
/// cell's check refuses an opened owner beside none, and prints the line behind the trip record. It
/// returns 1 beside a pattern record that stands already, since the cycle's fill then ran, and beside no
/// trip record.
pub(crate) fn fill_under(
    var: Var<'_>,
    stated: impl FnOnce(Var<'_>) -> Result<Exercise, String>,
    cell: impl FnOnce(Var<'_>) -> i32,
    out: &mut (impl Write + Send),
    park: &mut dyn FnMut(),
) -> i32 {
    let var: Var<'_> = &instant::once(var, Reader::name(instant::ARM));
    let instant = match named(var) {
        Ok(Some(instant)) => instant,
        Ok(None) => return cell(var),
        Err(why) => return usage(&why),
    };
    let exercise = match stated(var) {
        Ok(exercise) => exercise,
        Err(why) => return usage(&why),
    };
    let (dir, scope) = (exercise.base.state.clone(), exercise.base.run.clone());
    let scope = (scope.as_str(), exercise.base.cycle);
    let stands = || hold_of(&dir, scope, instant).is_some();
    let failed = |why: &str| {
        told(format_args!("{why}"));
        1
    };
    let lined = |out: &mut dyn Write| {
        let printed = tagged(&mut &mut *out, INSTANT_TAG, instant.name());
        printed.map_err(|error| format!("standard output: {:?}", error.kind()))
    };
    if instant.opens() {
        let printed = match stands() {
            true => patterned(&exercise).and_then(|()| lined(out)),
            false => Err("no trip record of the cycle stands: its start held nothing".to_owned()),
        };
        return match printed {
            Ok(()) => {
                park();
                0
            }
            Err(why) => failed(&why),
        };
    }
    if stands() {
        return failed(
            "the cycle's trip record stands ahead of this fill: its line is another fill's",
        );
    }
    let line = Mutex::new(Line::Waiting);
    let locked = || line.lock().unwrap_or_else(PoisonError::into_inner);
    let exit = std::thread::scope(|threads| {
        threads.spawn(|| {
            loop {
                let mut line = locked();
                if *line == Line::Ended {
                    return;
                }
                if stands() {
                    match lined(out) {
                        Ok(()) => *line = Line::Printed,
                        Err(why) => told(format_args!("{why}")),
                    }
                    return;
                }
                drop(line);
                std::thread::sleep(POLL);
            }
        });
        let _ended = Ending(&line);
        cell(var)
    });
    let printed = *locked() == Line::Printed;
    match (printed, exit) {
        (true, _) => {
            park();
            0
        }
        (false, 0) => {
            failed("the fill's operations ended and no hold stood: the instant was not reached")
        }
        (false, exit) => exit,
    }
}

/// `patterned` publishes the cycle's pattern record of `exercise` as the cell's fill publishes it: the
/// cell's own text of the record, under the lifecycle lock and the fill's reserve, beside no record.
///
/// # Errors
///
/// The reason, as the cell's reading of the workload and of a standing record give it, for a pattern record
/// that stands already, for a lifecycle lock another command holds, and for a publish that fails.
fn patterned(exercise: &Exercise) -> Result<(), String> {
    let workload = commands::admitted_workload(exercise)?;
    let admitted = roomed(&exercise.base, "fill", FILL_RESERVE).map_err(|(_, why)| why)?;
    let (record, standing) = commands::patterned(exercise, &workload)?;
    if standing {
        return Err(format!(
            "{PATTERN} stands: the cycle's fill ran, and its line is printed once in a cycle"
        ));
    }
    let published = state::publish(&exercise.base.state, PATTERN, record.as_bytes());
    drop(admitted);
    published.map_err(|error| format!("the pattern record: {:?}", error.kind()))
}
