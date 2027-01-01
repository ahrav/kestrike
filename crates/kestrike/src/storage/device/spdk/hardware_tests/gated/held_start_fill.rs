//! The two commands that wait for the cycle's hold: the gated `start` of a state whose hold stands in the
//! start itself, and the case `fill`.
//!
//! Invariants:
//!
//! - LINE-BEHIND-TRIP: `HELD <name>` and `INSTANT <name>` are printed only behind the cycle's trip record
//!   ([`hold_of`]), which the recording wrapper replaces once its hold stands and a reader takes only
//!   as a record whose publish is confirmed ([`Trip::standing`]). A `start`
//!   prints its line only for the hold of the tenure it launched, and a `fill` only for a hold that came
//!   to stand since it began, or, in a cycle held in its start, behind the pattern record it published
//!   itself: each line is printed once in a cycle.
//! - HELD-LEAVES-THE-UNIT: A held `start` runs the cell's own launch over [`Tripping`], which ends the
//!   launch's wait for the open record once the trip record of the launched tenure stands and a listing of
//!   the units made behind that look shows the start's unit active, and then keeps the launch's unwind
//!   from stopping the unit and from releasing the device. The start ends 0 behind its line, with no open
//!   record written: its unit was listed as active behind its trip record, and its line tells nothing of
//!   a unit that ends behind that listing. A hold that no listing of the start's wait saw beside the active
//!   unit is none the start leaves its unit at, and with no trip record the launch ends as the cell's
//!   does: at the unit's open record, at the unit's end or at the limit.
//! - WORD-ARMS-THE-START: Only a start that hands its owner's unit a state of the write path by the
//!   instant's variable looks for a hold ([`launched`]), and only for a hold of that state. A start that
//!   names no instant, a crash's instant or a point runs the cell's launch over its own units, unchanged.
//! - REACHED-AHEAD-OF-LAUNCH: A start that hands its unit a segment state launches nothing where its
//!   workload cannot reach that state ([`reached`]): it ends 2 ahead of the cell's launch.
//! - NO-TRIP-FAILS: A fill whose operations ended beside no trip record ends with the cell fill's status, or
//!   1 for a 0, behind the `FILLED` line the cell's fill printed with that 0, and a fill of a cycle held in
//!   its start that finds no trip record ends 1: each with no `INSTANT` line. Behind its `INSTANT` line the
//!   fill does not end by itself.

use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use super::super::cell::binding::{Host, Manifest};
use super::super::cell::commands::{
    self, Owner, PATTERN, Var, own_euid, remote, roomed, stated_as, told,
};
use super::super::cell::exercise::{Exercise, FILL_RESERVE, last_start};
use super::super::cell::inputs::{Base, Launch, Reader};
use super::super::cell::measure::{clock_us, tagged};
use super::super::cell::state;
use super::super::cell::tools::{Printed, PrintedWithin, sha256_of};
use super::super::cell::units::{Live, POLL, Runner, Stopped, Units, Unlaunched, unit_name};
use super::commands::{named, usage};
use super::hold::{self, Trip};
use super::instant::{self, Instant};
use super::reading;

/// The tag of the line a held `start` prints behind its tenure's trip record.
pub(crate) const HELD_TAG: &str = "HELD";
/// The tag of the line a `fill` prints behind the cycle's trip record.
pub(crate) const INSTANT_TAG: &str = "INSTANT";
/// Why a held start's wait and unwind end: the reason the units' listing gives once the trip record of the
/// launched tenure stands and that listing shows the start's unit, and the showing behind such a listing.
pub(crate) const HOLD_STANDS: &str = "the tenure's hold stands: its trip record is written, and its unit \
                                      stays at the hold with no open record";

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

/// The units of a gated start, with the hold of the tenure the start launches. While the launch waits, each
/// listing of the active units first looks for the trip record of that tenure, for a hold of the state the
/// start handed its unit, and then lists the start's own units. Where the record stood and the listing made
/// behind that look holds a row that may be the start's unit ([`Live::may_be`]), the listing refuses with
/// [`HOLD_STANDS`], and the showing of the unit's environment refuses with it behind such a listing: the
/// cell's launch asks the first while it waits for the open record, so its wait ends, and the second before
/// it stops the unit and releases the device, so it does neither ("start releases nothing while the unit
/// may run"). The look comes ahead of the listing because a unit can publish its trip record and end: a
/// unit that was listed ahead of the look tells nothing of the unit behind it. Every other call passes to
/// the start's own units, a listing as they gave it, so the launch stops for a unit that ended behind its
/// trip record and releases its device. A launch that asks whose unit it is behind no such listing, or
/// for a stop, has found no hold: from then on the value looks for none, so a hold that no listing of the
/// launch's wait saw beside the active unit, as one that comes to stand at the start's limit, at a unit
/// that ended or behind the stop's request, is none this start leaves its unit at, and the launch ends as
/// the cell's.
pub(crate) struct Tripping<'u, U> {
    units: &'u mut U,
    /// The start's run and cycle, which name its unit, and its state directory.
    base: &'u Base,
    /// The state of the write path the start handed its unit, or none: a start that handed none looks
    /// for no hold.
    state: Option<Instant>,
    /// The start whose unit this value ran, with the digest of its start record: the state directory's
    /// last start when the unit was submitted, which is this start's, published under the lifecycle lock.
    /// None ahead of the unit's submission, and once the launch asks whose unit it is or for a stop.
    own: Option<(u64, String)>,
    /// The trip record a listing behind its look showed the start's unit beside: the hold this start
    /// leaves its unit at.
    held: Option<Trip>,
}

impl<'u, U> Tripping<'u, U> {
    /// The units of a start of `base`'s run and cycle over the state directory `base` names, whose unit is
    /// handed `state`.
    pub(crate) fn over(units: &'u mut U, base: &'u Base, state: Option<Instant>) -> Self {
        Self {
            units,
            base,
            state,
            own: None,
            held: None,
        }
    }

    /// The trip record of the tenure this start launched, where it stands, with the name of the start's
    /// unit: a trip record of the start's run and cycle and of the state its unit was handed that names the
    /// start by its ordinal and its start record's digest, beside the writes record of the same tenure. It
    /// is looked for only while the launch waits: behind the unit's submission, and ahead of the launch's
    /// question whose unit it is and of a stop this start asks for.
    fn tripped(&self) -> Option<(Trip, String)> {
        let ((ordinal, started), state) = (self.own.as_ref()?, self.state?);
        let own = |trip: &Trip| {
            let (of, base) = (&trip.of, self.base);
            (of.run.as_str(), of.cycle, of.instant) == (base.run.as_str(), base.cycle, state)
                && (of.ordinal, of.started.as_str()) == (*ordinal, started.as_str())
        };
        let trip = recorded(&self.base.state).filter(own)?;
        Some((trip, unit_name(self.base, *ordinal)))
    }

    /// `ended` is the start's exit behind the cell's launch, which returned `exit`. Where the launch's wait
    /// ended at the hold it prints `HELD` and the state's name to `out` and returns 0: a listing behind the
    /// trip record showed the unit, and the launch stopped and released nothing. A line that does not print
    /// returns 1, with the reason told. A launch that met no hold returns `exit`.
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
        let tripped = self.tripped();
        let live = self.units.active(prefix, limit_us)?;
        match tripped {
            Some((trip, unit)) if live.iter().any(|live| live.may_be(&unit)) => {
                self.held = Some(trip);
                Err(HOLD_STANDS.to_owned())
            }
            _ => Ok(live),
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
        let dir = &self.base.state;
        let last = last_start(dir).ok().filter(|ordinal| *ordinal > 0);
        self.own = last.and_then(|last| Some((last, reading::launched(dir, last)?)));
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
        if self.held.is_some() {
            return Err(HOLD_STANDS.to_owned());
        }
        self.own = None;
        self.units.shows(unit, state, ordinal, launch)
    }
}

/// The state of the write path that `binder`, the start's owner object, hands its unit by the instant's
/// variable: the one value the start observed and routed. `None` for a start that hands the unit no word
/// there, a crash's instant or a point.
fn handed(binder: &dyn Owner) -> Option<Instant> {
    let name = Reader::name(instant::INSTANT);
    let (_, word) = (binder.passed().into_iter()).find(|(set, _)| *set == name)?;
    Instant::parse(&word).filter(|state| Instant::ALL.contains(state))
}

/// The clock readings a start took ahead of its launch and whether it runs in the host's time namespace,
/// as the cell's launch takes them.
type Clocks = ((Option<u64>, Option<u64>, Option<u64>), bool);

/// `reached` refuses, for a start that hands its unit `state`, a state its workload cannot reach. The two
/// segment states hold the tenure's first payload write as a later segment of a fill's record, so they
/// need a fill of more than one write command in one extent: a fill of one write command would have its
/// header's write held as a later segment. The rule refuses a class whose metadata and body are together
/// no longer than the shape's buffer or longer than one extent's payload. It leaves out the record's
/// header, so it also refuses a class whose payload alone fits the buffer and whose record does not,
/// though that fill is more than one write command; every class that it passes is a fill of more than
/// one. Every other state passes, and so does a start that hands its unit none.
///
/// # Errors
///
/// As the cell's reading of the workload, for a workload that is no longer the bytes of
/// `workload_sha256`, which the start read first, and [`instant::refused`] with the bytes of the class's
/// metadata and body, which its text names a record, and the bound.
pub(crate) fn reached(
    state: Option<Instant>,
    exercise: &Exercise,
    workload_sha256: &str,
) -> Result<(), String> {
    let Some(Instant::SegmentWrite | Instant::SegmentLanded) = state else {
        return Ok(());
    };
    let workload = commands::admitted_workload(exercise)?;
    if sha256_of(&workload) != workload_sha256 {
        let name = Reader::name("WORKLOAD");
        return Err(format!(
            "{name}: the workload changed behind its first read"
        ));
    }
    let (_, shape) = exercise.shaped(&workload, None)?;
    let (buffer, extent) = (
        shape.values().buffer_bytes as usize,
        crate::storage::EXTENT_PAYLOAD as usize,
    );
    let mut records = shape.classes.iter().map(|class| class.staged());
    match records.find(|record| *record <= buffer || *record > extent) {
        None => Ok(()),
        Some(record) => Err(instant::refused(&format!(
            "a class of the workload gives a record of {record} bytes, and a segment state needs each \
             class's record above the buffer's {buffer} bytes and at most {extent}: a fill of more than one \
             write command in one extent"
        ))),
    }
}

/// The launch of the network-disk kind's gated start. It refuses with 2, ahead of the cell's launch, a
/// segment state the workload cannot reach ([`reached`]). It then runs the cell's own launch
/// ([`commands::launched`]) over
/// the units with the hold of the tenure it launches ([`Tripping`]), in the state directory the start
/// holds open, which the exercise's state path names. Where that tenure's hold comes to stand and a listing
/// behind it shows the start's unit, the start prints its line and ends 0 and leaves the unit; every other
/// launch ends as the cell's.
pub(crate) fn launched<U: Runner>(
    var: Var<'_>,
    held: &std::fs::File,
    binder: &dyn Owner,
    given: (&Exercise, &Manifest, &str),
    units: &mut U,
    clocks: Clocks,
    caller: (u32, &Host),
) -> i32 {
    let (exercise, _, workload_sha256) = given;
    let state = handed(binder);
    if let Err(why) = reached(state, exercise, workload_sha256) {
        return usage(&why);
    }
    let base = &exercise.base;
    let mut units = Tripping::over(units, base, state);
    let exit = commands::launched(var, held, binder, given, &mut units, clocks, caller);
    let (clock, limit_s) = (&mut clock_us, base.limit_s);
    units.ended(exit, &mut PrintedWithin { clock, limit_s })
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
/// once, for the cell's reader and its own. Under `control`, and with no instant, it is the cell's fill: it
/// prints that fill's `FILLED` line and no `INSTANT` line.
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
