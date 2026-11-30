//! The five phases of a measured run (load, steady, saturation, restart, refill) through the one timed loop.

use std::path::Path;

use super::ops::Local;
use super::owner::{
    CellRig, Cut, OpenRecord, Shape, Storages, Tenure, clean_stop, open, stop, zero,
};
use super::samples::Samples;
use super::tape::Tape;
use super::timed::{Bounds, Mode, Row, run};

const SECOND_US: u64 = 1_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) shape: Shape,
    pub(crate) run: String,
    pub(crate) steady_s: u64,
    pub(crate) saturation_s: u64,
    pub(crate) restart_span_s: u64,
    pub(crate) refill_cap_s: u64,
    pub(crate) limit_us: u64,
}

pub(crate) struct Ran {
    pub(crate) samples: Samples,
    pub(crate) opens: Vec<OpenRecord>,
    pub(crate) cut: Option<String>,
}

#[derive(Clone, Copy, Default)]
struct Span {
    until_us: Option<u64>,
    cap_us: Option<u64>,
}

struct Runner<'r, 'a, R: CellRig<'a>, C: FnMut() -> Option<u64>> {
    rig: &'r mut R,
    dir: &'r Path,
    plan: &'r Plan,
    tape: &'r Tape,
    clock: C,
    marker: std::marker::PhantomData<&'a ()>,
}

impl<'a, R: CellRig<'a>, C: FnMut() -> Option<u64>> Runner<'_, 'a, R, C> {
    fn now(&mut self) -> Result<u64, Cut> {
        let at = (self.clock)().ok_or_else(|| Cut::new("clock"))?;
        if at >= self.plan.limit_us {
            return Err(Cut::new("limit"));
        }
        Ok(at)
    }

    fn open<'s>(
        &mut self,
        storages: &'s Storages,
        opens: &mut Vec<OpenRecord>,
    ) -> Result<Tenure<'s, 'a, R::Disk>, Cut> {
        let (record, tenure) = open(self.rig, self.dir, &self.plan.shape, storages);
        let refused = format!("open {} {}", record.open.word(), record.reason_code);
        opens.push(record);
        tenure.ok_or_else(|| Cut::new(refused))
    }

    fn live<'s, T>(
        &mut self,
        tenure: Tenure<'s, 'a, R::Disk>,
        read: Result<T, Cut>,
    ) -> Result<(Tenure<'s, 'a, R::Disk>, T), Cut> {
        match read {
            Ok(read) => Ok((tenure, read)),
            Err(cut) => Err(match stop(self.rig, tenure) {
                Ok(()) => cut,
                Err(stop) => Cut::new(format!("{}; stop {}", cut.what, stop.what)),
            }),
        }
    }

    fn timed<'s>(
        &mut self,
        mut tenure: Tenure<'s, 'a, R::Disk>,
        rows: &[Row],
        mode: Mode,
        Span { until_us, cap_us }: Span,
        samples: &mut Samples,
    ) -> Result<(Tenure<'s, 'a, R::Disk>, u64), Cut> {
        let shape = &self.plan.shape;
        let seed = self.tape.header.seed;
        let Some(mut ops) = Local::new(self.rig, self.dir, &mut tenure, seed, &shape.classes)
        else {
            let _ = stop(self.rig, tenure);
            return Err(Cut::new("reader"));
        };
        let capped = cap_us.is_some_and(|cap| cap < self.plan.limit_us);
        let bounds = Bounds {
            concurrency: shape.concurrency as usize,
            until_us,
            cut_us: cap_us.map_or(self.plan.limit_us, |cap| cap.min(self.plan.limit_us)),
            cut: if capped { "refill-cap" } else { "limit" },
        };
        let mut taken = Vec::new();
        let ran = run(
            &mut ops,
            &mut self.clock,
            (rows, &shape.classes),
            mode,
            bounds,
            &mut taken,
        );
        let ran = ran.and_then(|()| self.now()).and_then(|end_us| {
            if end_us >= bounds.cut_us {
                return Err(Cut::new(bounds.cut));
            }
            Ok(end_us)
        });
        samples.rows(&taken);
        self.live(tenure, ran)
    }

    fn all(&mut self, samples: &mut Samples, opens: &mut Vec<OpenRecord>) -> Result<(), Cut> {
        let after = |from: u64, seconds: u64| {
            (seconds.checked_mul(SECOND_US))
                .and_then(|span| from.checked_add(span))
                .ok_or_else(|| Cut::new("a span past the clock"))
        };
        let (tape, plan) = (self.tape, self.plan);
        let closed = Mode::Closed { cycle: false };
        let spans = plan.steady_s.max(plan.restart_span_s);
        let steady = tape.rate.checked_mul(plan.steady_s);
        let enough = (tape.rate.checked_mul(spans))
            .is_some_and(|rows| rows <= tape.open.len() as u64)
            && !tape.load.is_empty()
            && !tape.saturation.is_empty();
        let classed = (tape.load.iter().chain(&tape.open).chain(&tape.saturation))
            .all(|row| row.request.class < plan.shape.classes.len());
        let Some(steady) = steady.filter(|_| enough && classed) else {
            return Err(Cut::new("tape"));
        };
        zero(self.rig, self.dir, &plan.shape)?;
        let storages = Storages::default();
        let tenure = self.open(&storages, opens)?;
        let begin = self.now();
        let (tenure, begin_us) = self.live(tenure, begin)?;
        samples.begin("load", begin_us, None);
        let (tenure, end_us) = self.timed(tenure, &tape.load, closed, Span::default(), samples)?;
        samples.end(end_us);

        let begin = self.now();
        let (tenure, begin_us) = self.live(tenure, begin)?;
        samples.begin("steady", begin_us, None);
        let rows = &tape.open[..steady as usize];
        let (tenure, end_us) = self.timed(
            tenure,
            rows,
            Mode::Open { begin_us },
            Span::default(),
            samples,
        )?;
        samples.end(end_us);

        let begin = self.now();
        let (tenure, begin_us) = self.live(tenure, begin)?;
        samples.begin("saturation", begin_us, None);
        let (tenure, until) = self.live(tenure, after(begin_us, plan.saturation_s))?;
        let cycle = Mode::Closed { cycle: true };
        let (tenure, end_us) = self.timed(
            tenure,
            &tape.saturation,
            cycle,
            Span {
                until_us: Some(until),
                cap_us: None,
            },
            samples,
        )?;
        samples.end(end_us);
        clean_stop(self.rig, self.dir, &plan.shape, tenure)?;
        drop(storages);

        let begin_us = self.now()?;
        let command_us = self.now()?;
        samples.begin("restart", begin_us, Some(command_us));
        let until = Some(after(command_us, plan.restart_span_s)?);
        let storages = Storages::default();
        let tenure = self.open(&storages, opens)?;
        let replay = Mode::Open {
            begin_us: command_us,
        };
        let (tenure, end_us) = self.timed(
            tenure,
            &tape.open,
            replay,
            Span {
                until_us: until,
                cap_us: None,
            },
            samples,
        )?;
        samples.end(end_us);
        stop(self.rig, tenure)?;
        drop(storages);

        zero(self.rig, self.dir, &plan.shape)?;
        let begin_us = self.now()?;
        let command_us = self.now()?;
        samples.begin("refill", begin_us, Some(command_us));
        let cap = Some(after(command_us, plan.refill_cap_s)?);
        let storages = Storages::default();
        let tenure = self.open(&storages, opens)?;
        let (tenure, end_us) = self.timed(
            tenure,
            &tape.load,
            closed,
            Span {
                until_us: None,
                cap_us: cap,
            },
            samples,
        )?;
        samples.end(end_us);
        stop(self.rig, tenure)?;
        self.now().map(|_| ())
    }
}

/// The run requires nonempty load and saturation tapes, at least `tape.rate * max(plan.steady_s, plan.restart_span_s)` open rows, and a valid `plan.shape.classes` index in every row. A cut leaves a sample phase open exactly when the cut occurs between `samples.begin` and `samples.end`. `opens` records every open attempt in order, including refusals.
pub(crate) fn five_phases<'a, R: CellRig<'a>>(
    rig: &mut R,
    dir: &Path,
    plan: &Plan,
    tape: &Tape,
    clock: impl FnMut() -> Option<u64>,
) -> Ran {
    let mut samples = Samples::new(&tape.header, &plan.run);
    let mut opens = Vec::new();
    let mut runner = Runner {
        rig,
        dir,
        plan,
        tape,
        clock,
        marker: std::marker::PhantomData,
    };
    let cut = runner
        .all(&mut samples, &mut opens)
        .err()
        .map(|cut| cut.what);
    Ran {
        samples,
        opens,
        cut,
    }
}
