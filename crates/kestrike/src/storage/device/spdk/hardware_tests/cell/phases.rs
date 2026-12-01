//! The five phases of a measured run (load, steady, saturation, restart, refill) through the one timed loop. A run is four stretches over a bench's rig with a session draw directly behind each zeroing, so every open takes a session that the store has recorded since the device was last zeroed.

use std::num::NonZeroUsize;
use std::path::Path;

use super::ops::Local;
use super::owner::{
    CellRig, Cut, OpenRecord, Shape, Storages, Tenure, clean_stop, open, stop, zero,
};
use super::samples::{Samples, unwritten};
use super::tape::Tape;
use super::timed::{Bounds, Mode, Row, run};

const SECOND_US: u64 = 1_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) shape: Shape,
    pub(crate) run: String,
    pub(crate) population: u64,
    pub(crate) rate: u64,
    pub(crate) steady_s: u64,
    pub(crate) saturation_s: u64,
    pub(crate) restart_span_s: u64,
    pub(crate) refill_cap_s: u64,
    pub(crate) limit_us: u64,
    pub(crate) samples_limit: u64,
}

/// A `cut` of `None` means no step ended the run early; a row in `samples` can still read `refused` or `error`.
pub(crate) struct Ran {
    pub(crate) samples: Samples,
    pub(crate) opens: Vec<OpenRecord>,
    pub(crate) cut: Option<String>,
}

#[derive(Clone, Copy, Default)]
struct Span {
    cap_us: Option<u64>,
    filling: Option<&'static str>,
}

/// The opens that take a session of the draw behind the first zeroing: the load's and the restart's.
pub(crate) const SERVE_OPENS: usize = 2;
/// The opens that take a session of the draw behind the second zeroing: the refill's.
pub(crate) const REFILL_OPENS: usize = 1;

/// A part of the run that one rig carries from its first step to its last: a zeroing, the tenures from the load's open to the restart's stop, or the refill's tenure. No session is drawn inside a stretch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stretch {
    Zero,
    Serve,
    Refill,
}

/// A bench carries a run's stretches over its device and draws the sessions of its opens between them. An open takes its sessions from the last draw through [`CellRig::authority`].
pub(crate) trait Bench<'a> {
    /// Runs `stretch` of `run` over a rig of this bench through [`Runner::stretch`].
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut>;

    /// Draws the sessions that the next `opens` opens can take, in place of any session left of an earlier draw. The phases call it directly behind a zeroing that ran to its end, with no driver of the bench standing.
    fn draw(&mut self, opens: usize) -> Result<(), Cut>;
}

/// What a run holds across its stretches: the clock, the samples and the open records.
pub(crate) struct Runner<'r, C: FnMut() -> Option<u64>> {
    dir: &'r Path,
    plan: &'r Plan,
    tape: &'r Tape,
    slots: NonZeroUsize,
    clock: C,
    samples: Samples,
    opens: Vec<OpenRecord>,
}

fn reading(clock: &mut impl FnMut() -> Option<u64>, limit_us: u64) -> Result<u64, Cut> {
    match clock() {
        None => Err(Cut::new("clock")),
        Some(at) if at >= limit_us => Err(Cut::new("limit")),
        Some(at) => Ok(at),
    }
}

fn admitting<'c>(
    clock: &'c mut impl FnMut() -> Option<u64>,
    limit_us: u64,
) -> impl FnMut() -> Result<(), Cut> + 'c {
    move || reading(clock, limit_us).map(|_| ())
}

fn halt<'a, R: CellRig<'a>>(rig: &mut R, tenure: Tenure<'_, 'a, R::Disk>, cut: Cut) -> Cut {
    cut.behind(stop(rig, tenure))
}

fn live<'s, 'a, R: CellRig<'a>, T>(
    rig: &mut R,
    tenure: Tenure<'s, 'a, R::Disk>,
    read: Result<T, Cut>,
) -> Result<(Tenure<'s, 'a, R::Disk>, T), Cut> {
    match read {
        Ok(read) => Ok((tenure, read)),
        Err(cut) => Err(halt(rig, tenure, cut)),
    }
}

impl<C: FnMut() -> Option<u64>> Runner<'_, C> {
    fn now(&mut self) -> Result<u64, Cut> {
        reading(&mut self.clock, self.plan.limit_us)
    }

    fn open<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        storages: &'s Storages,
        commanded: Option<(&'static str, u64)>,
    ) -> Result<(Tenure<'s, 'a, R::Disk>, u64), Cut> {
        let (limit_us, clock) = (self.plan.limit_us, &mut self.clock);
        let samples = &mut self.samples;
        let mut command = None;
        let mut gate = || {
            let at = reading(clock, limit_us)?;
            if command.is_none()
                && let Some((phase, begin_us)) = commanded
            {
                samples.begin(phase, begin_us, Some(at))?;
            }
            command = command.or(Some(at));
            Ok(())
        };
        let (shape, dir) = (&self.plan.shape, self.dir);
        let (record, tenure) = open(rig, dir, shape, storages, &mut gate);
        let refused = format!("open {} {}", record.open.word(), record.reason_code);
        let cut = record.cut.clone();
        self.opens.push(record);
        match (tenure, cut, command) {
            (Some(tenure), None, Some(command_us)) => Ok((tenure, command_us)),
            (Some(tenure), cut, _) => {
                Err(halt(rig, tenure, cut.unwrap_or_else(|| Cut::new("clock"))))
            }
            (None, Some(cut), _) => Err(cut),
            (None, None, _) => Err(Cut::new(refused)),
        }
    }

    fn begin<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        tenure: Tenure<'s, 'a, R::Disk>,
        phase: &'static str,
    ) -> Result<(Tenure<'s, 'a, R::Disk>, u64), Cut> {
        let begun = self.now().and_then(|begin_us| {
            self.samples.begin(phase, begin_us, None)?;
            Ok(begin_us)
        });
        live(rig, tenure, begun)
    }

    fn timed<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        mut tenure: Tenure<'s, 'a, R::Disk>,
        rows: &[Row],
        mode: Mode,
        span: Span,
    ) -> Result<Tenure<'s, 'a, R::Disk>, Cut> {
        let shape = &self.plan.shape;
        let seed = self.tape.header.seed;
        let Some(mut ops) = Local::new(rig, &mut tenure, seed, &shape.classes) else {
            return Err(halt(rig, tenure, Cut::new("reader")));
        };
        let limit_us = self.plan.limit_us;
        let (cut_us, cut) = match span.cap_us {
            Some(cap_us) if cap_us < limit_us => (cap_us, "refill-cap"),
            _ => (limit_us, "limit"),
        };
        let bounds = Bounds {
            concurrency: self.slots,
            cut_us,
            cut,
            filling: span.filling,
        };
        let samples = &mut self.samples;
        let ran = run(
            &mut ops,
            &mut self.clock,
            (rows, &shape.classes),
            mode,
            bounds,
            &mut |sample| samples.take(sample),
        );
        drop(ops);
        let ended = ran.and_then(|end_us| samples.end(end_us));
        let ended = match (ended, samples.rows()) {
            (Err(cut), written) => Err(unwritten(cut, written)),
            (Ok(()), written) => written,
        };
        live(rig, tenure, ended).map(|(tenure, ())| tenure)
    }

    fn fits(&self) -> bool {
        let (tape, plan) = (self.tape, self.plan);
        let spans = plan.steady_s.max(plan.restart_span_s);
        let sized = |rows: &[Row]| rows.len() as u64 == plan.population;
        let classed = (tape.load.iter().chain(&tape.open).chain(&tape.saturation))
            .all(|row| row.request.class < plan.shape.classes.len());
        let ordered = (tape.load.iter().enumerate()).all(|(at, row)| row.request.key == at as u64);
        let loaded = |row: &Row| {
            let load = usize::try_from(row.request.key)
                .ok()
                .and_then(|key| tape.load.get(key));
            load.is_some_and(|load| load.request.class == row.request.class)
        };
        let mut misses = 0u64;
        let keyed = tape.open.iter().all(|row| {
            if row.request.key < plan.population {
                return loaded(row);
            }
            let next = plan.population.checked_add(misses) == Some(row.request.key);
            misses += 1;
            next
        });
        plan.population > 0
            && tape.rate == plan.rate
            && plan.rate.checked_mul(spans) == Some(tape.open.len() as u64)
            && sized(&tape.load)
            && sized(&tape.saturation)
            && classed
            && ordered
            && keyed
            && tape.saturation.iter().all(loaded)
    }

    fn fitted(&self) -> Result<(), Cut> {
        if !self.fits() {
            return Err(Cut::new("tape"));
        }
        let prefix = self.plan.shape.prefix();
        prefix.map_err(|refused| Cut::new(format!("shape {refused}")))?;
        Ok(())
    }

    fn zeroed<'a, R: CellRig<'a>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        self.now()?;
        let limit_us = self.plan.limit_us;
        let mut admit = admitting(&mut self.clock, limit_us);
        zero(rig, self.dir, &self.plan.shape, &mut admit)
    }

    fn served<'a, R: CellRig<'a>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        let (tape, plan) = (self.tape, self.plan);
        let steady = (plan.rate * plan.steady_s) as usize;
        let whole = Span {
            filling: Some("load"),
            ..Span::default()
        };
        self.now()?;
        let storages = Storages::default();
        let (tenure, _) = self.open(rig, &storages, None)?;
        let (tenure, _) = self.begin(rig, tenure, "load")?;
        let tenure = self.timed(rig, tenure, &tape.load, Mode::Closed, whole)?;

        let (tenure, begin_us) = self.begin(rig, tenure, "steady")?;
        let rows = &tape.open[..steady];
        let open = Mode::Open {
            begin_us,
            until_us: None,
        };
        let tenure = self.timed(rig, tenure, rows, open, Span::default())?;

        let (tenure, begin_us) = self.begin(rig, tenure, "saturation")?;
        let (tenure, until_us) = live(rig, tenure, after(begin_us, plan.saturation_s))?;
        let cycle = Mode::Cycle { until_us };
        let tenure = self.timed(rig, tenure, &tape.saturation, cycle, Span::default())?;
        clean_stop(rig, tenure, &mut admitting(&mut self.clock, plan.limit_us))?;
        drop(storages);

        let begin_us = self.now()?;
        after(begin_us, plan.restart_span_s)?;
        let storages = Storages::default();
        let restart = Some(("restart", begin_us));
        let (tenure, command_us) = self.open(rig, &storages, restart)?;
        let (tenure, until) = live(rig, tenure, after(command_us, plan.restart_span_s))?;
        let replay = Mode::Open {
            begin_us: command_us,
            until_us: Some(until),
        };
        let tenure = self.timed(rig, tenure, &tape.open, replay, Span::default())?;
        stop(rig, tenure)
    }

    fn refilled<'a, R: CellRig<'a>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        let (tape, plan) = (self.tape, self.plan);
        let begin_us = self.now()?;
        after(begin_us, plan.refill_cap_s)?;
        let storages = Storages::default();
        let refill = Some(("refill", begin_us));
        let (tenure, command_us) = self.open(rig, &storages, refill)?;
        let (tenure, cap) = live(rig, tenure, after(command_us, plan.refill_cap_s))?;
        let span = Span {
            cap_us: Some(cap),
            ..Span::default()
        };
        let tenure = self.timed(rig, tenure, &tape.load, Mode::Closed, span)?;
        stop(rig, tenure)?;
        self.now().map(|_| ())
    }

    /// Runs `stretch` over `rig`. A bench calls it from [`Bench::over`].
    pub(crate) fn stretch<'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        match stretch {
            Stretch::Zero => self.zeroed(rig),
            Stretch::Serve => self.served(rig),
            Stretch::Refill => self.refilled(rig),
        }
    }
}

fn after(from: u64, seconds: u64) -> Result<u64, Cut> {
    (seconds.checked_mul(SECOND_US))
        .and_then(|span| from.checked_add(span))
        .ok_or_else(|| Cut::new("a span past the clock"))
}

/// The order of a run: each draw stands directly behind a zeroing that ran to its end and ahead of every open that takes one of its sessions, so no session is drawn from a store that a later zeroing of the run removes.
fn ordered<'a, B: Bench<'a>, C: FnMut() -> Option<u64>>(
    bench: &mut B,
    run: &mut Runner<'_, C>,
) -> Result<(), Cut> {
    run.fitted()?;
    bench.over(run, Stretch::Zero)?;
    bench.draw(SERVE_OPENS)?;
    bench.over(run, Stretch::Serve)?;
    bench.over(run, Stretch::Zero)?;
    bench.draw(REFILL_OPENS)?;
    bench.over(run, Stretch::Refill)
}

/// `five_phases` checks `tape` against `plan`, then runs load, steady, saturation, restart and refill in order over `bench`, with a zeroing and a session draw ahead of the load and ahead of the refill. `Ran.cut` names the step that ended the run early, and `Ran.opens` holds every open record in order, refusals included.
pub(crate) fn five_phases<'a, B: Bench<'a>>(
    bench: &mut B,
    dir: &Path,
    plan: &Plan,
    tape: &Tape,
    clock: impl FnMut() -> Option<u64>,
) -> Ran {
    let samples = Samples::bounded(plan.samples_limit);
    let opens = Vec::new();
    let Some(slots) = NonZeroUsize::new(plan.shape.concurrency as usize) else {
        return Ran {
            samples,
            opens,
            cut: Some("concurrency".to_owned()),
        };
    };
    let mut runner = Runner {
        dir,
        plan,
        tape,
        slots,
        clock,
        samples,
        opens,
    };
    let cut = (runner.samples.header(&tape.header, &plan.run))
        .and_then(|()| ordered(bench, &mut runner))
        .err()
        .map(|cut| cut.what);
    Ran {
        samples: runner.samples,
        opens: runner.opens,
        cut,
    }
}
