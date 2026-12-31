//! The measured run of a journal tenure over a stand: a zeroing, the cold open with its log, a closed-loop load of the tape's load rows, the span "journal", the span "journal-capture", the pass's unpaced end and the shut. The span "journal" plays the tape's steady rows at their intended times with no pass in flight. The span "journal-capture" plays the same rows under one paced capture pass, its hits unshifted and each miss key raised by the first span's count of misses, so that it fills keys no row filled before.
//!
//! - NEW-KEYS-ALONE: the load fills each key of the population once, and each span fills the next new keys in their order, the second span's above the first's. No row fills a filled key, so no fill waits for a replaced slot's record.
//! - FILLS-ARE-RECORDED: a fill that is refused or not acknowledged cuts its stretch. Each acknowledged fill appended its record to the open log by its publication, so the log's count of records rises over a stretch by the fills that stretch acknowledged; the run reads the log at each stretch's two ends.
//! - CAPTURE-HELD: the capture span's lines stand only where the pass held the span by the io2 case's rule ([`Spanned::held`]: in flight for 95 percent of the span or more and released for none of it), ran to its end intact, and the log recorded every fill of the span.
//!
//! The run writes a samples file a span, each with the tape's header and the five phases the judge reads: the first holds the load's fills under `load` and the span "journal" under `steady`, the second the span "journal-capture" under `steady`, and every other phase is opened and closed with no row.
//!
//! The zeroing is the tenure's own ([`zero`]): the cell's zeroing of the shape, with its guards, and behind it the rest of the prefix of the plan that the tenure opens with, so that a run finds no journal block of an earlier run on its medium: neither the roots, the checkpoint slots and the journal blocks inside the cell's prefix, nor a block that an earlier tenure of this plan sealed past it.
//!
//! Both spans run over the paced rig of one pass, whose step moves the tenure's clock by one nanosecond ahead of each poll, so that a stage of the volume's writer that took no block is tried again at the next poll; a block seals in a span as it does in the load, when it is full or at the pass's start. The pass is made ahead of the span "journal", through which it stands unstarted and its step makes no transition, and starts at the opening reading of the span "journal-capture". The load runs on the clock the tenure's storage is built with, which stands still.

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
use super::super::io2::tenure::{Spanned, Stretch, after, reading, thread_cpu_us};
use super::layout::{Planned, blocks};
use super::ops::Journaled;
use super::pass::{Paced, Pass};
use super::tenure::{Logged, Tenure, logged, tenured, zero};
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
    /// The stretch's name, its length, the rows it sampled, the serving thread's processor time between its two readings, and the microseconds a pass stood in flight and released inside it, both 0 for a stretch with no pass: the io2 case's record of a span.
    pub(crate) span: Spanned,
    /// The acknowledged fills among the rows the stretch sampled.
    pub(crate) fills: u64,
    /// The log as it read at the stretch's opening reading and at its close. The capture span's opening reading lies behind its pass's start, which seals the log's open block.
    pub(crate) opened: Logged,
    pub(crate) closed: Logged,
}

impl Closed {
    /// Whether the log recorded each fill the stretch acknowledged, and no other record.
    pub(crate) fn recorded(&self) -> bool {
        self.closed.records.checked_sub(self.opened.records) == Some(self.fills)
    }
}

/// What the run left: a samples file a span, the session its open drew, whether its log read open, each stretch as it closed, its pass, and what ended it early.
pub(crate) struct Measured {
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
    /// What ended the pass early, where the run itself went on to its shut.
    pub(crate) pass_cut: Option<Cut>,
    /// The step that ended the run early.
    pub(crate) cut: Option<Cut>,
}

impl Measured {
    fn span(&self, name: &str) -> Option<&Closed> {
        self.closed.iter().find(|closed| closed.span.phase == name)
    }

    /// Whether the lines of the load and of the span "journal" stand: the run went uncut to its shut, the first samples file is whole, and the log recorded the fills of both stretches.
    pub(crate) fn stands(&self) -> bool {
        let recorded = |name| self.span(name).is_some_and(Closed::recorded);
        self.cut.is_none() && self.journal.whole() && recorded("load") && recorded("journal")
    }

    /// Whether the capture span's lines stand beside the others: the pass held the span, ran intact to its end, and the log recorded the span's fills.
    pub(crate) fn capture_stands(&self) -> bool {
        let span = self.span("journal-capture");
        self.stands()
            && self.intact
            && self.capture.whole()
            && span.is_some_and(|closed| closed.span.held() && closed.recorded())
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
/// `tape` for a tape of another rate, a load of another count than the population or an open section short of the steady rows; `tape: a row fills a filled key` where a load row is not the fill of the next key or a steady row is neither a get of a loaded key nor a get of the next new key; `tape: a row of a class the shape does not hold` for a load row or a steady row of such a class; and `shape` with the reason for a volume past its first 64 GiB, for a tenure the shape's volume does not admit, or for one whose payload does not hold the load and both spans' new keys, so that every key the run fills lies inside the shape's volume.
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
                    self.spans(rig, tenure)
                };
                let ended = tenured(rig, None, &dir, &tenure, &mut admit, served);
                self.left.session = ended.session;
                ended.cut.map_or(Ok(()), Err)
            }
        }
    }

    /// Closes the three phases behind `steady` of a samples file, which no span of the run measures, each opened and closed at `at_us` with no row.
    fn rest(samples: &mut Samples, at_us: u64) -> Result<(), Cut> {
        for phase in ["saturation", "restart", "refill"] {
            samples.begin(phase, at_us, (phase != "saturation").then_some(at_us))?;
            samples.end(at_us)?;
        }
        Ok(())
    }

    /// Runs `rows` through the timed loop over `volume` as the stretch `name`, whose phase of its samples file its caller opened at `begin_us`, samples each row, closes the phase and keeps the stretch as it closed. A fill that is not acknowledged cuts the stretch, as do a hit reported from the draining state and a log that reads not open at the stretch's close; a stretch cut by one of the three writes the rows it staged ahead of its cut. Returns the stretch's end.
    fn timed<'s, 'a, G: Rig<'a>>(
        &mut self,
        rig: &mut G,
        volume: &mut RigVolume<'s, 'a, G::Disk>,
        (rows, mode): (&[Row], Mode),
        (name, begin_us): (&'static str, u64),
    ) -> Result<u64, Cut> {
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
        let samples = match name {
            "journal-capture" => &mut self.left.capture,
            _ => &mut self.left.journal,
        };
        let (mut completed, mut fills) = (0u64, 0u64);
        let mut take = |sample: Sample| {
            completed += 1;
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
        drop(ops);
        let ended = ended.and_then(|end_us| Ok((end_us, logged(storage).ok_or_else(unopened)?)));
        let (end_us, closed) = ended.map_err(|cut| unwritten(cut, samples.rows()))?;
        samples.end(end_us)?;
        self.left.closed.push(Closed {
            span: Spanned {
                phase: name,
                length_us: end_us.saturating_sub(begin_us),
                flight: Flight::default(),
                rows: super::super::io2::tenure::Counted {
                    completed,
                    ..Default::default()
                },
                cpu_us,
            },
            fills,
            opened,
            closed,
        });
        Ok(end_us)
    }

    /// The load, the span "journal" and the span "journal-capture" with its pass, over the open tenure. What the pass left is kept whether or not the capture span was cut.
    fn spans<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        tenure: &mut Tenure<'s, 'a, R::Disk>,
    ) -> Result<(), Cut> {
        let (plan, tape) = (self.plan, self.tape);
        let steady = steady(plan, tape).ok_or_else(|| Cut::new("tape"))?;
        let parts = tenure.pass_parts();
        let (volume, set) = parts.ok_or_else(|| Cut::new("suffix: the tenure holds no set"))?;

        let begin_us = self.now()?;
        self.left.journal.begin("load", begin_us, None)?;
        self.timed(rig, volume, (tape.load(), Mode::Closed), ("load", begin_us))?;

        // Both spans run over the paced rig of the one pass, which starts at the second span's opening reading.
        let outlast_us = after(0, plan.steady_s)?;
        let pass = RefCell::new(Pass::new(volume, set, outlast_us)?);
        let mut paced = Paced {
            rig,
            pass: &pass,
            read_us: self.read_us,
        };
        let begin_us = self.now()?;
        self.left.journal.begin("steady", begin_us, None)?;
        let replay = Mode::Open {
            begin_us,
            until_us: None,
        };
        let journal = ("journal", begin_us);
        let end_us = self.timed(&mut paced, volume, (steady, replay), journal)?;
        Self::rest(&mut self.left.journal, end_us)?;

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
        self.left.capture.begin("load", begin_us, None)?;
        self.left.capture.end(begin_us)?;
        self.left.capture.begin("steady", begin_us, None)?;
        pass.borrow_mut().start(begin_us)?;
        pass.borrow_mut().open(begin_us);
        let replay = Mode::Open {
            begin_us,
            until_us: None,
        };
        let name = ("journal-capture", begin_us);
        let closed = self.timed(&mut paced, volume, (&raised, replay), name);
        let ended = closed.and_then(|end_us| {
            let flight = pass.borrow_mut().close(end_us);
            if let Some(closed) = self.left.closed.last_mut() {
                closed.span.flight = flight;
            }
            self.finished(&mut paced, volume, &pass, end_us)
        });
        let pass = pass.into_inner();
        let left = &mut self.left;
        (left.units, left.pace_us, left.intact) = (pass.units(), pass.pace_us(), pass.intact());
        left.encode_us = pass.encode_us();
        left.pass_cut = pass.ended_early().cloned();
        ended?;
        let at_us = self.now()?;
        Self::rest(&mut self.left.capture, at_us)
    }

    /// Runs the pass to its end with no pace, behind the capture span's close at `closed_us`: each turn reads the clock inside the run's limit and steps the owner's loop once. The pace leaves the stage's last units behind that close, and unpaced they are staged back to back, so a pass that has not ended at the first reading [`GAP_S`] or more behind `closed_us` is cut with its turn, ahead of the run's limit.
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
        Ok(())
    }
}

/// `measured` runs the journal tenure over `stand` in the state directory `dir`: the zeroing, the draw, then the open with its log, the load, the two spans, the pass's end and the shut. `plan` and `tape` are of one workload; a tape the run cannot play as [`fitted`] states cuts it ahead of the stand's admission and the zeroing, with the tape's header in both samples files. `Measured.cut` names the step that ended the run early.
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
        journal: Samples::bounded(plan.samples_limit),
        capture: Samples::bounded(plan.samples_limit),
        session: None,
        logged: false,
        closed: Vec::new(),
        units: 0,
        pace_us: 0,
        encode_us: None,
        intact: false,
        pass_cut: None,
        cut: None,
    };
    let headed = |left: &mut Measured| -> Result<_, Cut> {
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
