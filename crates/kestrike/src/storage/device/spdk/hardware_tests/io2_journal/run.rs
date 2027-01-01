//! The measured run of a journal tenure over a stand: a zeroing, the cold open with its log, a closed-loop load of the tape's load rows, the span "journal", the span "journal-capture", the pass's unpaced end and the shut. The span "journal" plays the tape's steady rows at their intended times with no pass in flight. The span "journal-capture" plays the same rows under one paced capture pass, its hits unshifted and each miss key raised by the first span's count of misses, so that it fills keys no row filled before.
//!
//! - NEW-KEYS-ALONE: the load fills each key of the population once, and each span fills the next new keys in their order, the second span's above the first's. No row fills a filled key, so no fill waits for a replaced slot's record.
//! - FILLS-ARE-RECORDED: a fill that is refused or not acknowledged cuts its stretch. Each acknowledged fill appended its record to the open log by its publication, so the log's count of records rises over a stretch by the fills that stretch acknowledged; the run reads the log at each stretch's two ends.
//! - ROWS-BY-THEIR-STRETCH: the lines of a stretch stand on that stretch's own conditions ([`Measured::withheld`]), whatever a later stretch met. The rate line stands where the load ran whole with the log open and no fill refused. The lines of the span "journal" stand where no poll of the span read a pass in flight or released and the log recorded every fill of the span. The lines of the span "journal-capture" stand where the pass held the span by the io2 case's rule ([`Spanned::held`]: in flight for 95 percent of the span or more and released for none of it), ran to its end intact, and the log recorded every fill of the span. A cut of the tenure outside its stretches, at its open, at the check behind the run or at its shut, stands every line down.
//!
//! The run writes a samples file a stretch, each with the tape's header and the five phases the judge reads: the first holds the load's fills under `load`, the second the span "journal" under `steady`, the third the span "journal-capture" under `steady`, and every other phase of a file is opened and closed with no row. A stretch that is cut leaves its own file as the cut found it, with its phase open behind the rows it wrote, and touches no other stretch's file: the load's file is whole wherever the load closed, whatever a span behind it met, and the rate line is judged from it.
//!
//! The zeroing is the tenure's own ([`zero`]): the cell's zeroing of the shape, with its guards, and behind it the rest of the prefix of the plan that the tenure opens with, so that a run finds no journal block of an earlier run on its medium: neither the roots, the checkpoint slots and the journal blocks inside the cell's prefix, nor a block that an earlier tenure of this plan sealed past it.
//!
//! Both spans run over the paced rig of one pass, whose step counts itself in the tenure's clock ahead of each poll, which moves that clock by one nanosecond for each `POLLS_A_NS` polls of the tenure's one count, so that a stage of the volume's writer that took no block is tried again at a later poll; a block seals in a span as it does in the load, when it is full or at the pass's start, and a journal write covers as many fills as the volume's writer gathers. The pass is made ahead of the span "journal", through which it stands unstarted and its step makes no transition, and starts at the opening reading of the span "journal-capture". Each step of either span reads the storage's word once: through the span "journal-capture" its word for the run's pass, and through the span "journal", where that pass has not started, its word for whatever pass the storage holds. So the span "journal" states the microseconds in which a poll read a pass in flight or released as the capture span does, and both spans run the same step of the harness. The load runs on the clock the tenure's storage is built with, which stands still. The frame's check behind the run goes on by the same count ([`Tenure::whole`]): the run keeps the count as it stands at the end of its own steps, ahead of that check, and keeps it at every end behind the pass's making, a cut of either span among them.
//!
//! The run reads the log's unwritten blocks, those sealed and not yet written, at each stretch's two ends and at each settle that ended published fills, in that settle's own take of the capture mutex, and at no poll beside them: a reading at each poll would take the capture mutex inside the timed loop and be measured with it. What stood between two of those readings is not read.

use std::cell::{Cell, RefCell};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use super::super::cell::ops::{Op, Ops, Outcome};
use super::super::cell::owner::{CellRig, Cut, Shape};
use super::super::cell::phases::Plan;
use super::super::cell::samples::{Samples, unwritten};
use super::super::cell::tape::Tape;
use super::super::cell::timed::{Bounds, Ends, Mode, Row, Sample, forward, run};
use super::super::io2::pass::{Flight, GAP_S};
use super::super::io2::tenure::{Counted, Spanned, Stretch, after, reading, thread_cpu_us};
use super::layout::{Planned, blocks};
use super::ops::Journaled;
use super::pass::{Paced, Pass, Polled};
use super::tenure::{CheckPolls, Logged, Opening, Tenure, logged, tenured, zero};
use crate::storage::warm_cycle::{Rig, RigVolume};

/// The bytes of the kind's volume that the run's tenure may lie in: its first 64 GiB.
const VOLUME_BYTES: u64 = 64 << 30;

/// What the run is over: a rig for each stretch and the draw of the open's session between the two.
pub(crate) trait Stand<'a> {
    /// The directory the run zeroes and opens in, for the state directory `dir`: a stand that holds the state directory's owner lock returns the held form of that lock, and a stand with no lock a name that leads to one directory through both stretches.
    fn admits(&self, dir: &Path) -> Result<PathBuf, Cut>;

    /// Runs `stretch` of `arm` over a rig of this stand through [`Arm::stretch`].
    fn over(&mut self, arm: &mut Arm<'_>, stretch: Stretch) -> Result<(), Cut>;

    /// Draws the session the run's one open takes, directly behind the zeroing.
    fn draw(&mut self) -> Result<(), Cut>;
}

/// One stretch of requests as the run closed it: the load or a span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Closed {
    /// The stretch's name, its length, the rows it sampled, each counted by its outcome as the io2 case counts a span's rows, the serving thread's processor time between its two readings, and the microseconds a pass stood in flight and released inside it, both 0 for a stretch with no pass: the io2 case's record of a span.
    pub(crate) span: Spanned,
    /// The acknowledged fills among the rows the stretch sampled.
    pub(crate) fills: u64,
    /// The log as it read at the stretch's opening reading and at its close. The capture span's opening reading lies behind its pass's start, which seals the log's open block.
    pub(crate) opened: Logged,
    pub(crate) closed: Logged,
    /// The polls of the paced rig inside the stretch, each counted in the tenure's clock: none in the load, which runs over the rig itself.
    pub(crate) polls: u64,
    /// The reads of the storage's word inside the stretch by the word each gave: one for each poll of a span and one at its close. The load reads no word.
    pub(crate) seen: Polled,
    /// The blocks that the log sealed at the stretch's boundary, between a reading ahead of the pass's start and the stretch's opening reading, which the stretch's own two readings do not count: the open block that the start seals where it holds a record.
    pub(crate) boundary_sealed: Boundary,
    /// The most blocks the log read sealed and not yet written at the stretch's two ends and at each settle of the stretch that ended published fills: a sample of the sealed blocks at those readings. A record in the log's open block, which no reading counts as sealed, is none of them.
    pub(crate) unwritten: u64,
}

/// What the log sealed at a stretch's boundary, where a pass's start stands between a reading of the log ahead of it and the stretch's opening reading behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Boundary {
    /// No pass's start stands at the stretch's boundary: the load and the span "journal".
    Unstarted,
    /// A pass's start stands there, and a reading of the log on one side of it failed: the blocks that the start sealed are not known, which is another thing than a stretch with no boundary.
    Unread,
    /// The blocks that the log sealed between the two readings.
    Sealed(u64),
}

impl Boundary {
    /// The boundary of a stretch whose pass's start stands between `ahead` and `behind`, two readings of the log, each `None` where the reading failed.
    pub(crate) fn across(ahead: Option<Logged>, behind: Option<Logged>) -> Self {
        match ahead.zip(behind) {
            Some((ahead, behind)) => Self::Sealed(behind.sealed.saturating_sub(ahead.sealed)),
            None => Self::Unread,
        }
    }
}

/// The lines of a run, by the stretch that carries them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rows {
    /// The fills' rate, from the load.
    Rate,
    /// A fill's and a hit's time in the span "journal".
    Journal,
    /// A fill's and a hit's time in the span "journal-capture".
    Capture,
}

impl Rows {
    /// The name of the stretch that carries the lines.
    pub(crate) fn stretch(self) -> &'static str {
        match self {
            Self::Rate => "load",
            Self::Journal => "journal",
            Self::Capture => "journal-capture",
        }
    }
}

impl Closed {
    /// Whether the log recorded each fill the stretch acknowledged, and no other record.
    pub(crate) fn recorded(&self) -> bool {
        self.closed.records.checked_sub(self.opened.records) == Some(self.fills)
    }
}

/// What the run left: a samples file a stretch, the session its open drew, whether its log read open, each stretch as it closed, its pass, and what ended it early.
pub(crate) struct Measured {
    pub(crate) load: Samples,
    pub(crate) journal: Samples,
    pub(crate) capture: Samples,
    pub(crate) session: Option<u64>,
    /// The tenure opened with its log open, and the run over it was called.
    pub(crate) logged: bool,
    pub(crate) closed: Vec<Closed>,
    pub(crate) units: u32,
    pub(crate) pace_us: u64,
    /// The microseconds from the step that encoded the pass's cut to the step behind it.
    pub(crate) encode_us: Option<u64>,
    /// The pass ran to its end with its cut proven intact.
    pub(crate) intact: bool,
    /// The storage gave the pass the proof that its cut may publish, and the pass reached its ended stage: two of the three things that `intact` holds, which the record states beside what ended the pass early.
    pub(crate) proven: bool,
    pub(crate) pass_ended: bool,
    /// What ended the pass early, where the run itself went on to its shut.
    pub(crate) pass_cut: Option<Cut>,
    /// The polls counted in the tenure's clock at the end of the run's own steps, ahead of the frame's check behind it: each step of the two spans and of the pass's unpaced end, also where one of them cut the run. 0 for a run that made no pass.
    pub(crate) polls: u64,
    /// The polls that the frame's check behind the run counted in the tenure's clock, behind the run's own: those of its drain and those of its one read.
    pub(crate) checked: CheckPolls,
    /// What the wait of the tenure's opening took, from the attach to the volume's reading live: `None` for a run whose tenure did not open with its log.
    pub(crate) opening: Option<Opening>,
    /// The stretch whose own step cut the run: the load, a span, or the capture span with its pass's start and unpaced end. `None` for a run that no step cut and for one cut outside its stretches.
    pub(crate) cut_in: Option<&'static str>,
    /// The step that ended the run early.
    pub(crate) cut: Option<Cut>,
    /// The first span's count of misses, by which the key of each miss of the second span stands above the tape's: the shift that the second samples file's judge is told. 0 for a run whose tape was refused.
    pub(crate) misses: u64,
}

impl Measured {
    fn span(&self, name: &str) -> Option<&Closed> {
        self.closed.iter().find(|closed| closed.span.phase == name)
    }

    /// The samples file of the stretch that carries the lines of `rows`.
    pub(crate) fn file(&self, rows: Rows) -> &Samples {
        match rows {
            Rows::Rate => &self.load,
            Rows::Journal => &self.journal,
            Rows::Capture => &self.capture,
        }
    }

    /// The samples file of the stretch `name`, for its writer.
    fn file_of(&mut self, name: &str) -> &mut Samples {
        match name {
            "load" => &mut self.load,
            "journal-capture" => &mut self.capture,
            _ => &mut self.journal,
        }
    }

    /// What withholds the lines of `rows`, as one word, or `None` where the run's own conditions let them stand; the case that prints them holds the run's end and its judge beside this.
    ///
    /// - `cut`: the tenure was cut outside its stretches, or the stretch of `rows` was the one a step cut.
    /// - `unrun`: the stretch did not close, behind a cut of an earlier one.
    /// - `samples`: the samples file of the stretch has a phase open.
    /// - `flight`, of the span "journal": a poll of the span read a pass in flight or released, whatever time the span's reads sum under either word: two reads at one reading of the clock sum none.
    /// - `unread`, of the span "journal": a poll of the span could not read the storage's word, so the span holds a poll that shows no pass absent.
    /// - `released` and `share`, of the span "journal-capture": a poll read the pass released, and the pass stood in flight for less than 95 percent of the span, which a span of no length does. The share is the time in flight over the whole span: the stretch from the span's begin to a reading behind the pass's start counts as not in flight, and so does the time up to a poll that could not read the word.
    /// - `records`, of either span: the log's count of records rose by another number than the span's acknowledged fills.
    /// - `pass`, of the span "journal-capture": the pass did not run intact to its end.
    pub(crate) fn withheld(&self, rows: Rows) -> Option<&'static str> {
        let name = rows.stretch();
        if self.cut_in == Some(name) || (self.cut.is_some() && self.cut_in.is_none()) {
            return Some("cut");
        }
        let Some(closed) = self.span(name) else {
            return Some("unrun");
        };
        let file = self.file(rows);
        let Flight {
            in_flight_us,
            released_us,
        } = closed.span.flight;
        let Polled {
            in_flight,
            released,
            unread,
        } = closed.seen;
        let flown = in_flight_us > 0 || in_flight > 0;
        let freed = released_us > 0 || released > 0;
        match rows {
            _ if !file.whole() => Some("samples"),
            Rows::Rate => None,
            Rows::Journal if flown || freed => Some("flight"),
            Rows::Journal if unread > 0 => Some("unread"),
            Rows::Capture if freed => Some("released"),
            Rows::Capture if !closed.span.held() => Some("share"),
            _ if !closed.recorded() => Some("records"),
            Rows::Capture if !self.intact => Some("pass"),
            _ => None,
        }
    }
}

/// What the run holds across its stretches: the clock, whose every reading `read_us` keeps for the pass's next step, the plan of its tenure, and what it leaves.
pub(crate) struct Arm<'r> {
    dir: PathBuf,
    plan: &'r Plan,
    tape: &'r Tape,
    tenure: Planned,
    misses: u64,
    slots: NonZeroUsize,
    now: &'r dyn Fn() -> Option<u64>,
    read_us: &'r Cell<u64>,
    left: Measured,
}

/// The tape's steady rows as both spans play them: the rows of the open section that the plan's rate and `steady_s` take.
fn steady<'t>(plan: &Plan, tape: &'t Tape) -> Option<&'t [Row]> {
    let count = usize::try_from(plan.rate.checked_mul(plan.steady_s)?).ok()?;
    tape.open().get(..count)
}

/// The payload units the objects of `rows` take, by the units `charges` gives for each row's class; `None` for a row of a class `charges` does not hold.
fn charged<'r>(charges: &[u64], mut rows: impl Iterator<Item = &'r Row>) -> Option<u128> {
    rows.try_fold(0u128, |sum, row| {
        let units = charges.get(row.request.class)?;
        sum.checked_add(u128::from(*units))
    })
}

/// The plan of the run's tenure and the first span's count of misses, for a `tape` of `plan`'s workload: a pool for the population and both spans' new keys, and journal blocks for a record of each of them and one block more for the pass, whose start seals the log's open block short.
///
/// # Errors
///
/// `tape` for a tape of another rate, a load of another count than the population or an open section short of the steady rows; `tape: a row fills a filled key` where a load row is not the fill of the next key or a steady row is neither a get of a loaded key nor a get of the next new key; `tape: a row of a class the shape does not hold` for a load row or a steady row of such a class; `tape: a row reads a key under another class than its fill's` for a steady row of a loaded key whose class is not the class of that key's load row, which would read the key's object as other bytes than its pattern's; and `shape` with the reason for a volume past its first 64 GiB, for a tenure the shape's volume does not admit, or for one whose payload does not hold the load and both spans' new keys, so that every key the run fills lies inside the shape's volume.
fn fitted(plan: &Plan, tape: &Tape) -> Result<(Planned, u64), Cut> {
    let same = tape.rate() == plan.rate && tape.load().len() as u64 == plan.population;
    let steady = steady(plan, tape).filter(|_| same);
    let steady = steady.ok_or_else(|| Cut::new("tape"))?;
    let fills = |(row, key): (&Row, u64)| row.request.op == Op::Fill && row.request.key == key;
    let mut next = plan.population;
    let new_or_loaded = |row: &Row| {
        let new = row.request.key == next;
        next += u64::from(new);
        row.request.op == Op::Get && (new || row.request.key < plan.population)
    };
    if !tape.load().iter().zip(0..).all(fills) || !steady.iter().all(new_or_loaded) {
        return Err(Cut::new("tape: a row fills a filled key"));
    }
    let misses = next - plan.population;
    let shaped = |why: String| Cut::new(format!("shape {why}"));
    if plan.shape.bytes > VOLUME_BYTES {
        return Err(shaped("bytes: past the volume's first 64 GiB".to_owned()));
    }
    let keys = (misses.checked_mul(2)).and_then(|both| plan.population.checked_add(both));
    let keys = keys.ok_or_else(|| shaped("keys: past u64".to_owned()))?;
    let shape = Shape {
        keys,
        ..plan.shape.clone()
    };
    let planned = blocks(&shape, keys).and_then(|blocks| Planned::new(&shape, blocks + 1));
    let planned = planned.map_err(shaped)?;
    let (offered, charges) = planned.room().map_err(shaped)?;
    let classed = |row: &Row| row.request.class < charges.len();
    if !tape.load().iter().chain(steady).all(classed) {
        return Err(Cut::new("tape: a row of a class the shape does not hold"));
    }
    let filled = |key: u64| {
        usize::try_from(key)
            .ok()
            .and_then(|key| tape.load().get(key))
    };
    let as_filled = |row: &Row| {
        let filled = filled(row.request.key);
        filled.is_none_or(|filled| filled.request.class == row.request.class)
    };
    if !steady.iter().all(as_filled) {
        let other = "tape: a row reads a key under another class than its fill's";
        return Err(Cut::new(other));
    }
    let new = steady
        .iter()
        .filter(|row| row.request.key >= plan.population);
    let need = (charged(&charges, tape.load().iter()).zip(charged(&charges, new)))
        .and_then(|(load, new)| load.checked_add(new.checked_mul(2)?));
    let need = need.ok_or_else(|| shaped("payload: the charge past u128".to_owned()))?;
    if need > u128::from(offered) {
        return Err(shaped(format!(
            "payload: the load and both spans' new keys charge {need} units of {offered}"
        )));
    }
    Ok((planned, misses))
}

/// Holds what the timed loop sampled of `rows`, the rows of the stretch `name`, to the mix that those rows state for a tenure of `population` loaded keys: `counted` by outcome and `fills` acknowledged fills. A row that fills is acknowledged, a get of a loaded key is answered with a hit, and a get of a key at or above the population misses and queues one fill, which is sampled as a row of its own and acknowledged. So the rows sampled are the tape's rows and one more for each such get, the hits are the gets of loaded keys, the acknowledged fills are the fill rows and one for each get of a new key, and no get is refused or failed and no fill refused or failed. A span that sampled another mix measured other requests than the tape's: a get that the cache refused, one that ended in an error or read other bytes than the pattern's, or a miss that queued no fill.
///
/// # Errors
///
/// The stretch's name with the counts it sampled and the counts its rows state.
pub(super) fn mixed(
    name: &str,
    rows: &[Row],
    population: u64,
    (counted, fills): (Counted, u64),
) -> Result<(), Cut> {
    let of = |op: Op, loaded: bool| {
        let stated = |row: &&Row| row.request.op == op && (row.request.key < population) == loaded;
        rows.iter().filter(stated).count() as u64
    };
    let (hits, misses) = (of(Op::Get, true), of(Op::Get, false));
    let filled = of(Op::Fill, true) + of(Op::Fill, false) + misses;
    let stated = Counted {
        completed: rows.len() as u64 + misses,
        hits,
        ..Counted::default()
    };
    match counted == stated && fills == filled {
        true => Ok(()),
        false => Err(Cut::new(format!(
            "{name}: its rows ended as {counted:?} with {fills} fills acknowledged, and its tape states {stated:?} with {filled}"
        ))),
    }
}

impl Arm<'_> {
    fn now(&self) -> Result<u64, Cut> {
        reading(&mut || (self.now)(), self.plan.limit_us)
    }

    /// Runs `stretch` over `rig`. A stand calls it from [`Stand::over`].
    pub(crate) fn stretch<'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        self.now()?;
        let (now, limit_us) = (self.now, self.plan.limit_us);
        let mut admit = || reading(&mut || now(), limit_us).map(|_| ());
        match stretch {
            Stretch::Zero => zero(rig, &self.dir, &self.tenure, &mut admit),
            Stretch::Serve => {
                // The frame holds its gate for its whole length, so the gate reads the clock through the shared reference and the spans read it through the arm.
                let (dir, tenure) = (self.dir.clone(), self.tenure.clone());
                let served = |rig: &mut R, tenure: &mut Tenure<'_, 'a, R::Disk>| {
                    self.left.logged = true;
                    self.left.opening = Some(tenure.opening());
                    self.spans(rig, tenure)
                };
                let ended = tenured(rig, None, &dir, &tenure, &mut admit, served);
                self.left.session = ended.session;
                self.left.checked = ended.checked;
                ended.cut.map_or(Ok(()), Err)
            }
        }
    }

    /// Closes the phases of a samples file that stand around the one its stretch writes, each opened and closed at `at_us` with no row: with no `behind` the phase `load` of a span's file, ahead of the span's own phase, and with `behind`, the stretch's own phase, each phase behind it, which no stretch of that file measures.
    fn rest(samples: &mut Samples, at_us: u64, behind: Option<&str>) -> Result<(), Cut> {
        let phases = ["load", "steady", "saturation", "restart", "refill"];
        let from = behind.map_or(0, |own| {
            1 + phases.iter().position(|phase| *phase == own).unwrap_or(0)
        });
        let until = behind.map_or(1, |_| phases.len());
        for phase in &phases[from..until] {
            let commanded = matches!(*phase, "restart" | "refill");
            samples.begin(*phase, at_us, commanded.then_some(at_us))?;
            samples.end(at_us)?;
        }
        Ok(())
    }

    /// Runs `rows` through the timed loop over `volume` as the stretch `name`, whose phase of its samples file its caller opened at `begin_us`, and samples each row. Returns the stretch as its loop left it, with the loop's end: its rows are counted by their outcomes and stay staged in the samples file, which [`filed`](Self::filed) writes and closes, and the log is read at the loop's return. A fill that is not acknowledged cuts the stretch, as do a hit reported from the draining state, a log that reads not open at the loop's return and rows that ended as another mix than the tape states ([`mixed`]); a stretch cut by one of the four writes the rows it staged ahead of its cut.
    fn timed<'s, 'a, G: Rig<'a>>(
        &mut self,
        rig: &mut G,
        volume: &mut RigVolume<'s, 'a, G::Disk>,
        (rows, mode): (&[Row], Mode),
        (name, begin_us): (&'static str, u64),
    ) -> Result<(Closed, u64), Cut> {
        let (plan, now, storage) = (self.plan, self.now, volume.storage());
        let unopened = || Cut::new(format!("{name}: the log reads not open"));
        let opened = logged(storage).ok_or_else(unopened)?;
        let classes = plan.shape.classes.as_slice();
        let seed = self.tape.header().seed;
        let mut ops =
            Journaled::over(rig, volume, seed, classes).ok_or_else(|| Cut::new("reader"))?;
        let bounds = Bounds {
            concurrency: self.slots,
            cut_us: plan.limit_us,
            cut: "limit",
            phase: name,
            filling: true,
            ends: Ends::AtPoll,
        };
        let samples = self.left.file_of(name);
        let (mut counted, mut fills) = (Counted::default(), 0u64);
        let mut take = |sample: Sample| {
            counted.row(sample.op, sample.outcome);
            fills += u64::from((sample.op, sample.outcome) == (Op::Fill, Outcome::Acked));
            samples.take(sample)
        };
        let cpu_begin = thread_cpu_us();
        let ran = run(
            &mut ops,
            &mut || now(),
            (rows, classes),
            mode,
            bounds,
            &mut take,
        );
        let cpu_us = (cpu_begin.zip(thread_cpu_us())).map(|(begin, end)| end.saturating_sub(begin));
        let ended = ran.and_then(|end_us| match ops.drained().hit {
            0 => Ok(end_us),
            hits => Err(Cut::new(format!(
                "{name}: {hits} of its hits reported from the draining state"
            ))),
        });
        let settled = ops.unwritten();
        drop(ops);
        let behind = |log: Logged| log.sealed.saturating_sub(log.written);
        let ended = ended.and_then(|end_us| Ok((end_us, logged(storage).ok_or_else(unopened)?)));
        let sampled = (counted, fills);
        let ended =
            ended.and_then(|read| mixed(name, rows, plan.population, sampled).map(|()| read));
        let (end_us, closed) = ended.map_err(|cut| unwritten(cut, samples.rows()))?;
        let span = Spanned {
            phase: name,
            length_us: end_us.saturating_sub(begin_us),
            flight: Flight::default(),
            rows: counted,
            cpu_us,
        };
        let closed = Closed {
            span,
            fills,
            opened,
            closed,
            polls: 0,
            seen: Polled::default(),
            boundary_sealed: Boundary::Unstarted,
            unwritten: settled.max(behind(opened)).max(behind(closed)),
        };
        Ok((closed, end_us))
    }

    /// `ended` as it was returned, with `name` kept as the stretch whose own step cut the run where it holds a cut.
    fn within<T>(&mut self, name: &'static str, ended: Result<T, Cut>) -> Result<T, Cut> {
        if ended.is_err() {
            self.left.cut_in = Some(name);
        }
        ended
    }

    /// Writes the rows that the loop of `closed` left staged into the stretch's samples file, closes the stretch's phase at `end_us`, the loop's end, and keeps the stretch. The rows' formatting takes time that no span measures: it stands behind each stretch's end and, for the capture span, behind the pass's unpaced end.
    fn filed(&mut self, closed: Closed, end_us: u64) -> Result<u64, Cut> {
        self.left.file_of(closed.span.phase).end(end_us)?;
        self.left.closed.push(closed);
        Ok(end_us)
    }

    /// The stretches over the open tenure: the load over the rig itself, and then the two spans over the paced rig of one pass ([`paced`](Self::paced)). What the pass left and the tenure's count of polls are kept whatever ended the spans, and a stretch whose own step cut the run is kept by its name.
    fn spans<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        tenure: &mut Tenure<'s, 'a, R::Disk>,
    ) -> Result<(), Cut> {
        let (plan, tape) = (self.plan, self.tape);
        let steady = steady(plan, tape).ok_or_else(|| Cut::new("tape"))?;
        let parts = tenure.pass_parts();
        let (volume, set, clock) =
            parts.ok_or_else(|| Cut::new("suffix: the tenure holds no set"))?;

        let begin_us = self.now()?;
        self.left.load.begin("load", begin_us, None)?;
        let load = ("load", begin_us);
        let looped = self.timed(rig, volume, (tape.load(), Mode::Closed), load);
        let (load, end_us) = self.within("load", looped)?;
        self.filed(load, end_us)?;
        Self::rest(&mut self.left.load, end_us, Some("load"))?;

        // Both spans run over the paced rig of the one pass, which starts at the second span's opening reading.
        let outlast_us = after(0, plan.steady_s)?;
        let pass = RefCell::new(Pass::new(volume, set, clock, outlast_us)?);
        let mut paced = Paced {
            rig,
            pass: &pass,
            read_us: self.read_us,
        };
        let ended = self.paced(&mut paced, volume, &pass, steady);
        let pass = pass.into_inner();
        let left = &mut self.left;
        (left.units, left.pace_us, left.intact) = (pass.units(), pass.pace_us(), pass.intact());
        (left.proven, left.pass_ended) = (pass.proven(), pass.ended());
        left.encode_us = pass.encode_us();
        left.pass_cut = pass.ended_early().cloned();
        left.polls = pass.polls();
        ended
    }

    /// The span "journal" and the span "journal-capture" with the pass's start and end, over `paced`, the paced rig of `pass`. The pass stands unstarted through the first span, and each poll of that span reads the storage's word for whatever pass it holds; a first span that is cut leaves its samples file as the cut found it. Each span keeps the polls that the paced rig took inside it.
    fn paced<'s, 'a, G: Rig<'a>>(
        &mut self,
        paced: &mut G,
        volume: &mut RigVolume<'s, 'a, G::Disk>,
        pass: &RefCell<Pass<'s, '_>>,
        steady: &[Row],
    ) -> Result<(), Cut> {
        let plan = self.plan;
        let begin_us = self.now()?;
        Self::rest(&mut self.left.journal, begin_us, None)?;
        self.left.journal.begin("steady", begin_us, None)?;
        let polled = pass.borrow().polls();
        pass.borrow_mut().open(begin_us);
        let replay = Mode::Open {
            begin_us,
            until_us: None,
        };
        let journal = ("journal", begin_us);
        let looped = self.timed(paced, volume, (steady, replay), journal);
        let closed_us = looped.as_ref().map_or(begin_us, |(_, end_us)| *end_us);
        let (flight, seen) = pass.borrow_mut().closed(closed_us);
        // A span that is cut leaves its file with its phase open behind the rows it wrote: the load's file closed ahead of the span and holds none of them.
        let (mut journal, end_us) = self.within("journal", looped)?;
        journal.span.flight = flight;
        journal.seen = seen;
        journal.polls = pass.borrow().polls() - polled;
        self.filed(journal, end_us)?;
        Self::rest(&mut self.left.journal, end_us, Some("steady"))?;

        // Every step from here to the close of the second file is the capture stretch's own.
        self.left.cut_in = Some("journal-capture");
        let mut raised: Vec<Row> = Vec::new();
        raised
            .try_reserve_exact(steady.len())
            .map_err(|_| Cut::new("journal-capture: no memory for the span's rows"))?;
        raised.extend(steady.iter().map(|row| {
            let mut row = *row;
            if row.request.key >= plan.population {
                row.request.key += self.misses;
            }
            row
        }));
        let begin_us = self.now()?;
        Self::rest(&mut self.left.capture, begin_us, None)?;
        self.left.capture.begin("steady", begin_us, None)?;
        let polled = pass.borrow().polls();
        // The pass's start seals the log's open block where that block holds a record, behind the span's begin and ahead of the span's opening reading of the log: the log is read on both sides of the start, so that seal is stated as the boundary's.
        let ahead = logged(volume.storage());
        pass.borrow_mut().open(begin_us);
        pass.borrow_mut().start(begin_us)?;
        // The span's share counts the pass in flight from a reading behind its start: what stood between the span's begin and that reading counts as not in flight.
        let started_us = self.now()?;
        pass.borrow_mut().resume(started_us);
        let behind = logged(volume.storage());
        let boundary = Boundary::across(ahead, behind);
        let replay = Mode::Open {
            begin_us,
            until_us: None,
        };
        let name = ("journal-capture", begin_us);
        let (mut closed, end_us) = self.timed(paced, volume, (&raised, replay), name)?;
        // The log, the flight and the end of the span are taken ahead of the pass's end, and the span's rows are written behind it: their formatting takes time, which would count against the bound of the pass's end.
        (closed.span.flight, closed.seen) = pass.borrow_mut().closed(end_us);
        closed.boundary_sealed = boundary;
        closed.polls = pass.borrow().polls() - polled;
        let ended = self.finished(paced, volume, pass, end_us);
        let filed = self.filed(closed, end_us);
        ended.and(filed.map(drop))?;
        let at_us = self.now()?;
        Self::rest(&mut self.left.capture, at_us, Some("steady"))?;
        self.left.cut_in = None;
        Ok(())
    }

    /// Runs the pass to its end with no pace, behind the capture span's close at `closed_us`: each turn reads the clock inside the run's limit and steps the owner's loop once. The pace leaves the stage's last units behind that close, and unpaced they are staged back to back, so a pass that has not ended at the first reading [`GAP_S`] or more behind `closed_us` is cut with its turn, ahead of the run's limit. The step that ends the pass is taken behind a reading inside the bound and can itself end past it, so the first reading behind the pass's end is held to the bound as well: a pass that ended at or past it is cut with the microseconds its end stands behind the span.
    fn finished<'s, 'a, G: Rig<'a>>(
        &self,
        paced: &mut G,
        volume: &mut RigVolume<'s, 'a, G::Disk>,
        pass: &RefCell<Pass<'s, '_>>,
        closed_us: u64,
    ) -> Result<(), Cut> {
        pass.borrow_mut().unpace();
        let until_us = after(closed_us, GAP_S)?;
        let (classes, seed) = (&self.plan.shape.classes, self.tape.header().seed);
        let ops = Journaled::over(paced, volume, seed, classes);
        let mut ops = ops.ok_or_else(|| Cut::new("reader"))?;
        let mut ended = Vec::new();
        while !pass.borrow().ended() {
            if self.now()? >= until_us {
                let turn = pass.borrow().turn();
                return Err(Cut::new(format!(
                    "capture-end: the pass stood at {turn:?} {GAP_S} s behind the capture span"
                )));
            }
            ops.step(&mut ended);
            if let Some(failure) = ops.failed() {
                return Err(Cut::new(format!("read-step {failure}")));
            }
            ended.clear();
        }
        let ended_us = self.now()?;
        match ended_us < until_us {
            true => Ok(()),
            false => Err(Cut::new(format!(
                "capture-end: the pass ended {} us behind the capture span, past {GAP_S} s",
                ended_us.saturating_sub(closed_us)
            ))),
        }
    }
}

/// `measured` runs the journal tenure over `stand` in the state directory `dir`: the zeroing, the draw, then the open with its log, the load, the two spans, the pass's end and the shut. `plan` and `tape` are of one workload; a tape the run cannot play as [`fitted`] states cuts it ahead of the stand's admission and the zeroing, with the tape's header in each samples file. `Measured.cut` names the step that ended the run early.
pub(crate) fn measured<'a, S: Stand<'a>>(
    stand: &mut S,
    dir: &Path,
    plan: &Plan,
    tape: &Tape,
    clock: impl FnMut() -> Option<u64>,
) -> Measured {
    let (read_us, clock) = (Cell::new(0), RefCell::new(forward(clock)));
    let now = || (clock.borrow_mut())().inspect(|&at| read_us.set(at));
    let mut left = Measured {
        load: Samples::bounded(plan.samples_limit),
        journal: Samples::bounded(plan.samples_limit),
        capture: Samples::bounded(plan.samples_limit),
        session: None,
        logged: false,
        closed: Vec::new(),
        units: 0,
        pace_us: 0,
        encode_us: None,
        intact: false,
        proven: false,
        pass_ended: false,
        pass_cut: None,
        polls: 0,
        checked: CheckPolls::default(),
        opening: None,
        cut_in: None,
        cut: None,
        misses: 0,
    };
    let headed = |left: &mut Measured| -> Result<_, Cut> {
        left.load.header(tape.header(), &plan.run)?;
        left.journal.header(tape.header(), &plan.run)?;
        left.capture.header(tape.header(), &plan.run)?;
        let slots = NonZeroUsize::new(plan.shape.concurrency as usize);
        let slots = slots.ok_or_else(|| Cut::new("concurrency"))?;
        Ok((slots, fitted(plan, tape)?))
    };
    let (slots, (tenure, misses)) = match headed(&mut left) {
        Ok(fitted) => fitted,
        Err(cut) => {
            left.cut = Some(cut);
            return left;
        }
    };
    left.misses = misses;
    let mut arm = Arm {
        dir: dir.to_owned(),
        plan,
        tape,
        tenure,
        misses,
        slots,
        now: &now,
        read_us: &read_us,
        left,
    };
    let mut ordered = |arm: &mut Arm<'_>| {
        arm.dir = stand.admits(&arm.dir)?;
        stand.over(arm, Stretch::Zero)?;
        stand.draw()?;
        stand.over(arm, Stretch::Serve)
    };
    let cut = ordered(&mut arm).err();
    Measured { cut, ..arm.left }
}
