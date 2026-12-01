//! The five phases of a measured run (load, steady, saturation, restart, refill) through the one timed loop.

use std::num::NonZeroUsize;
use std::path::Path;

use super::ops::Local;
use super::owner::{
    CellRig, Cut, OpenRecord, Refused, Shape, Storages, Tenure, clean_stop, open, stop, zero,
};
use super::samples::{Samples, unwritten};
use super::tape::Tape;
use super::timed::{Bounds, Mode, Row, run};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::{Captured, Patience, Rig, RigVolume};
use crate::storage::{BufferArena, ReadEvent, ServingAuthority, Storage};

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

pub(crate) struct Ran {
    pub(crate) samples: Samples,
    pub(crate) opens: Vec<OpenRecord>,
    pub(crate) cut: Option<String>,
}

#[derive(Clone, Copy, Default)]
struct Span {
    cap_us: Option<u64>,
    filling: bool,
}

struct Gated<'r, R, G> {
    rig: &'r mut R,
    gate: G,
}

impl<'a, R: CellRig<'a>, G: FnMut() -> Result<(), Refused>> Rig<'a> for Gated<'_, R, G> {
    type Disk = R::Disk;

    const PATIENCE: Patience = R::PATIENCE;

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.rig.attach(storage, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        self.rig.step(volume, out);
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Captured) {
        self.rig.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.rig.close(volume);
    }
}

impl<'a, R: CellRig<'a>, G: FnMut() -> Result<(), Refused>> CellRig<'a> for Gated<'_, R, G> {
    fn arena(&self) -> &'a BufferArena<TestPlatform> {
        self.rig.arena()
    }

    fn serial(&self) -> &str {
        self.rig.serial()
    }

    fn cap(&self) -> u64 {
        self.rig.cap()
    }

    fn authority(&mut self) -> Result<ServingAuthority, Refused> {
        self.rig.authority()
    }

    fn try_attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        (self.gate)()?;
        self.rig.try_attach(storage, authority)
    }

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        self.rig.driver()
    }

    fn service(&mut self) {
        self.rig.service();
    }

    fn stop_driver(&mut self, disk: Self::Disk) -> Result<(), Cut> {
        self.rig.stop_driver(disk)
    }

    fn contain<T>(&mut self, held: T) {
        self.rig.contain(held);
    }
}

struct Runner<'r, 'a, R: CellRig<'a>, C: FnMut() -> Option<u64>> {
    rig: &'r mut R,
    dir: &'r Path,
    plan: &'r Plan,
    tape: &'r Tape,
    slots: NonZeroUsize,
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

    fn halt(&mut self, tenure: Tenure<'_, 'a, R::Disk>, cut: Cut) -> Cut {
        cut.behind(stop(self.rig, tenure))
    }

    fn live<'s, T>(
        &mut self,
        tenure: Tenure<'s, 'a, R::Disk>,
        read: Result<T, Cut>,
    ) -> Result<(Tenure<'s, 'a, R::Disk>, T), Cut> {
        match read {
            Ok(read) => Ok((tenure, read)),
            Err(cut) => Err(self.halt(tenure, cut)),
        }
    }

    fn open<'s>(
        &mut self,
        storages: &'s Storages,
        opens: &mut Vec<OpenRecord>,
        commanded: Option<(&'static str, u64, &mut Samples)>,
    ) -> Result<(Tenure<'s, 'a, R::Disk>, u64), Cut> {
        let (limit_us, clock) = (self.plan.limit_us, &mut self.clock);
        let (mut command, mut cut, mut commanded) = (None, None, commanded);
        let gate = || {
            let read = match clock() {
                None => Err(Cut::new("clock")),
                Some(at) if at >= limit_us => Err(Cut::new("limit")),
                Some(at) => Ok(at),
            };
            let admitted = read.and_then(|at| {
                if command.is_none()
                    && let Some((phase, begin_us, samples)) = commanded.as_mut()
                {
                    samples.begin(phase, *begin_us, Some(at))?;
                }
                command = command.or(Some(at));
                Ok(())
            });
            admitted.map_err(|refused| {
                let code = refused.what.clone();
                cut = Some(refused);
                Refused::new(code)
            })
        };
        let mut gated = Gated {
            rig: &mut *self.rig,
            gate,
        };
        let (shape, dir) = (&self.plan.shape, self.dir);
        let (record, tenure) = open(&mut gated, dir, shape, storages, &mut || {});
        let refused = format!("open {} {}", record.open.word(), record.reason_code);
        opens.push(record);
        match (tenure, cut, command) {
            (Some(tenure), None, Some(command_us)) => Ok((tenure, command_us)),
            (Some(tenure), cut, _) => {
                Err(self.halt(tenure, cut.unwrap_or_else(|| Cut::new("clock"))))
            }
            (None, Some(cut), _) => Err(cut),
            (None, None, _) => Err(Cut::new(refused)),
        }
    }

    fn begin<'s>(
        &mut self,
        tenure: Tenure<'s, 'a, R::Disk>,
        phase: &'static str,
        samples: &mut Samples,
    ) -> Result<(Tenure<'s, 'a, R::Disk>, u64), Cut> {
        let begun = self.now().and_then(|begin_us| {
            samples.begin(phase, begin_us, None)?;
            Ok(begin_us)
        });
        self.live(tenure, begun)
    }

    fn timed<'s>(
        &mut self,
        mut tenure: Tenure<'s, 'a, R::Disk>,
        rows: &[Row],
        mode: Mode,
        span: Span,
        samples: &mut Samples,
    ) -> Result<Tenure<'s, 'a, R::Disk>, Cut> {
        let shape = &self.plan.shape;
        let seed = self.tape.header.seed;
        let Some(mut ops) = Local::new(self.rig, &mut tenure, seed, &shape.classes) else {
            return Err(self.halt(tenure, Cut::new("reader")));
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
        self.live(tenure, ended).map(|(tenure, ())| tenure)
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

    fn all(&mut self, samples: &mut Samples, opens: &mut Vec<OpenRecord>) -> Result<(), Cut> {
        let after = |from: u64, seconds: u64| {
            (seconds.checked_mul(SECOND_US))
                .and_then(|span| from.checked_add(span))
                .ok_or_else(|| Cut::new("a span past the clock"))
        };
        let (tape, plan) = (self.tape, self.plan);
        if !self.fits() {
            return Err(Cut::new("tape"));
        }
        (plan.shape.storage()).map_err(|refused| Cut::new(format!("shape {refused}")))?;
        let steady = (plan.rate * plan.steady_s) as usize;
        let fill = Span {
            filling: true,
            ..Span::default()
        };
        self.now()?;
        zero(self.rig, self.dir, &plan.shape)?;
        self.now()?;
        let storages = Storages::default();
        let (tenure, _) = self.open(&storages, opens, None)?;
        let (tenure, _) = self.begin(tenure, "load", samples)?;
        let tenure = self.timed(tenure, &tape.load, Mode::Closed, fill, samples)?;

        let (tenure, begin_us) = self.begin(tenure, "steady", samples)?;
        let rows = &tape.open[..steady];
        let open = Mode::Open {
            begin_us,
            until_us: None,
        };
        let tenure = self.timed(tenure, rows, open, Span::default(), samples)?;

        let (tenure, begin_us) = self.begin(tenure, "saturation", samples)?;
        let (tenure, until_us) = self.live(tenure, after(begin_us, plan.saturation_s))?;
        let cycle = Mode::Cycle { until_us };
        let tenure = self.timed(tenure, &tape.saturation, cycle, Span::default(), samples)?;
        clean_stop(self.rig, tenure)?;
        drop(storages);

        let begin_us = self.now()?;
        after(begin_us, plan.restart_span_s)?;
        let storages = Storages::default();
        let restart = Some(("restart", begin_us, &mut *samples));
        let (tenure, command_us) = self.open(&storages, opens, restart)?;
        let (tenure, until) = self.live(tenure, after(command_us, plan.restart_span_s))?;
        let replay = Mode::Open {
            begin_us: command_us,
            until_us: Some(until),
        };
        let tenure = self.timed(tenure, &tape.open, replay, Span::default(), samples)?;
        stop(self.rig, tenure)?;
        drop(storages);

        self.now()?;
        zero(self.rig, self.dir, &plan.shape)?;
        let begin_us = self.now()?;
        after(begin_us, plan.refill_cap_s)?;
        let storages = Storages::default();
        let refill = Some(("refill", begin_us, &mut *samples));
        let (tenure, command_us) = self.open(&storages, opens, refill)?;
        let (tenure, cap) = self.live(tenure, after(command_us, plan.refill_cap_s))?;
        let span = Span {
            cap_us: Some(cap),
            ..fill
        };
        let tenure = self.timed(tenure, &tape.load, Mode::Closed, span, samples)?;
        stop(self.rig, tenure)?;
        self.now().map(|_| ())
    }
}

/// `five_phases` checks `tape` against `plan`, then runs load, steady, saturation, restart and refill in order. `Ran.cut` names the step that ended the run early, and `Ran.opens` holds every open record in order, refusals included.
pub(crate) fn five_phases<'a, R: CellRig<'a>>(
    rig: &mut R,
    dir: &Path,
    plan: &Plan,
    tape: &Tape,
    clock: impl FnMut() -> Option<u64>,
) -> Ran {
    let mut samples = Samples::bounded(plan.samples_limit);
    let mut opens = Vec::new();
    let Some(slots) = NonZeroUsize::new(plan.shape.concurrency as usize) else {
        return Ran {
            samples,
            opens,
            cut: Some("concurrency".to_owned()),
        };
    };
    let mut runner = Runner {
        rig,
        dir,
        plan,
        tape,
        slots,
        clock,
        marker: std::marker::PhantomData,
    };
    let cut = (samples.header(&tape.header, &plan.run))
        .and_then(|()| runner.all(&mut samples, &mut opens))
        .err()
        .map(|cut| cut.what);
    Ran {
        samples,
        opens,
        cut,
    }
}
