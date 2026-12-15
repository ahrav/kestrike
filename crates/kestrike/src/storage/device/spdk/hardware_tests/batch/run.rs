//! A batch's stretches over any `CellRig`: the owner's zeroing, open, clean stop and stop, and the timed loop's closed mode over the cell's operations, each called as the cell gives it.
//!
//! A run is a zeroing, one session draw directly behind it and the fill stretch, and for row `hit` the hit stretch behind that. The fill stretch opens cold and sends the fills; row `fill` counts them and ends with the owner's stop, and row `hit` ends with a clean stop. The hit stretch opens warm on the next session of the same draw, sends the counted hits and ends with the owner's stop. [`Runner`] prints `BATCH` directly ahead of the first counted request and `WORK` directly behind the end of the last, and the fills ahead of a row `hit`'s gets print neither. An open that reads another word than its stretch asks, and a request that ends otherwise than acknowledged or hit, cuts the run.

use std::cell::RefCell;
use std::io::Write;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use super::super::cell::measure::{inside, tagged};
use super::super::cell::ops::{Local, Op, Outcome};
use super::super::cell::owner::{
    CellRig, Cut, OpenRecord, Opened, Refused, Storages, Tenure, clean_stop, open, stop, zero,
    zero_held,
};
use super::super::cell::timed::{self, Bounds, Ends, Mode, Sample};
use super::requests::{Batch, Row, fills, hits, work};
use super::sums::{Slotted, Summed, Sums};

/// A part of the run that one rig carries from its first step to its last. No session is drawn inside a stretch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stretch {
    Zero,
    Fill,
    Hit,
}

/// A bench carries a batch's stretches over its device and draws the sessions of its opens, as the cell's bench does for the five phases. An open takes its session from the draw through [`CellRig::authority`].
pub(super) trait Bench<'a> {
    /// The directory the runner zeroes and opens in. A store-backed bench refuses `dir` where it resolves to another directory than its session store's.
    fn admits(&mut self, dir: &Path) -> Result<PathBuf, Cut> {
        Ok(dir.to_owned())
    }

    /// `Some` holds the path of a descriptor the bench keeps open on the admitted directory. The zeroing then runs through [`zero_held`] on that path.
    fn held(&mut self) -> Option<PathBuf> {
        None
    }

    /// Runs `stretch` of `run` over a rig of this bench through [`Runner::stretch`].
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut>;

    /// Draws the sessions that the next `opens` opens can take. The runner calls it directly behind the zeroing that ran to its end, with no driver of the bench standing.
    fn draw(&mut self, opens: usize) -> Result<(), Cut>;
}

/// What a run holds across its stretches: the clock, the output, the open records and the two lines as printed.
pub(super) struct Runner<'r, C> {
    batch: &'r Batch,
    dir: PathBuf,
    held: Option<PathBuf>,
    slots: NonZeroUsize,
    clock: C,
    out: &'r mut dyn Write,
    opens: Vec<OpenRecord>,
    lines: Vec<String>,
}

/// What a run leaves: every open record in order, refusals included, the `BATCH` and the `WORK` line as printed, and the step that cut the run. `lines` holds both lines exactly where the counted requests all ended as the row asks.
pub(super) struct Ran {
    pub(super) opens: Vec<OpenRecord>,
    pub(super) lines: Vec<String>,
    pub(super) cut: Option<Cut>,
}

fn timely(clock: &mut impl FnMut() -> Option<u64>, limit_us: u64) -> Result<(), Cut> {
    match inside(clock(), limit_us) {
        true => Ok(()),
        false => Err(Cut::new("limit")),
    }
}

/// A sample of a batch ends acknowledged, for a fill, or hit, for a get.
pub(super) fn served(phase: &str, sample: &Sample) -> Result<(), Cut> {
    match (sample.op, sample.outcome) {
        (Op::Fill, Outcome::Acked) | (Op::Get, Outcome::Hit) => Ok(()),
        (op, outcome) => Err(Cut::new(format!(
            "{phase}: {} of key {} {}",
            op.word(),
            sample.key,
            outcome.word()
        ))),
    }
}

/// The cut of an open that gave no tenure, made by the cell's own conversion of a refusal. It reads the text of the admission's cut that refused the open, or else the code `open refused` with the record's reason code and its reason. Behind either stands the teardown step that failed, and the cut is unproven where the record or the admission's cut is.
pub(super) fn refused(record: &OpenRecord) -> Cut {
    let (code, reason, unproven) = match &record.cut {
        Some(cut) => (cut.what.clone(), None, cut.unproven),
        None => (
            format!("open refused {}", record.reason_code),
            record.reason.clone(),
            false,
        ),
    };
    Cut::from(Refused {
        code,
        reason,
        stop: record.stop.clone(),
        unproven: record.unproven || unproven,
    })
}

impl<C: FnMut() -> Option<u64>> Runner<'_, C> {
    /// Prints `tag` and `text` as one flushed line through the cell's [`tagged`] and keeps the line as printed.
    fn said(&mut self, tag: &str, text: &str) -> Result<(), Cut> {
        let failed = |error: std::io::Error| {
            let kind = error.kind();
            Cut::new(format!("standard output: {kind:?}"))
        };
        tagged(&mut self.out, tag, text).map_err(failed)?;
        self.lines.push(format!("{tag} {text}"));
        Ok(())
    }

    /// Opens a tenure through the owner's [`open`] and keeps its record. A refused open, and an open that reads another word than `asked`, cuts the run; the tenure of the latter is stopped first.
    fn opened<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        storages: &'s Storages,
        asked: Opened,
    ) -> Result<Tenure<'s, 'a, R::Disk>, Cut> {
        let batch = self.batch;
        let mut admit = || timely(&mut self.clock, batch.limit_us);
        let (record, tenure) = open(rig, &self.dir, &batch.shape, storages, &mut admit);
        let (read, refusal) = (record.open, refused(&record));
        self.opens.push(record);
        let Some(tenure) = tenure else {
            return Err(refusal);
        };
        if read == asked {
            return Ok(tenure);
        }
        let (read, asked) = (read.word(), asked.word());
        let other = Cut::new(format!("open {read} where the row asks {asked}"));
        Err(other.behind(stop(rig, tenure)))
    }

    /// Sends `rows` through the cell's operations in the timed loop's closed mode at the batch's concurrency. A `counted` batch prints `BATCH` directly ahead of the loop and `WORK` directly behind it. Every row must start and end acknowledged or hit.
    fn requested<'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        tenure: &mut Tenure<'_, 'a, R::Disk>,
        (phase, rows): (&'static str, &[timed::Row]),
        counted: bool,
    ) -> Result<(), Cut> {
        let batch = self.batch;
        let (seed, classes) = (batch.pattern.seed, batch.shape.classes.as_slice());
        let sums = RefCell::new(Sums::new());
        let mut summed = Summed::over(rig, &sums);
        let Some(local) = Local::new(&mut summed, tenure, seed, classes) else {
            return Err(Cut::new("reader"));
        };
        let mut ops = Slotted::over(local, &sums, classes);
        let bounds = Bounds {
            concurrency: self.slots,
            cut_us: batch.limit_us,
            cut: "limit",
            phase,
            filling: false,
            ends: Ends::AtPoll,
        };
        if counted {
            let (row, count, slots) = (batch.row.word(), rows.len(), self.slots);
            let line = format!(
                "{{\"row\": \"{row}\", \"seed\": {seed}, \"count\": {count}, \"concurrency\": {slots}}}"
            );
            self.said("BATCH", &line)?;
        }
        let mut take = |sample: Sample| served(phase, &sample);
        let rows_of = (rows, classes);
        timed::run(
            &mut ops,
            &mut self.clock,
            rows_of,
            Mode::Closed,
            bounds,
            &mut take,
        )?;
        let digest = Some(ops.slots())
            .filter(|slots| slots.len() == rows.len())
            .and_then(work);
        let Some(digest) = digest else {
            let count = rows.len();
            return Err(Cut::new(format!(
                "{phase}: fewer than {count} requests ended as the row asks"
            )));
        };
        match counted {
            true => self.said("WORK", &format!("{digest:08x}")),
            false => Ok(()),
        }
    }

    fn zeroed<'a, R: CellRig<'a>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        let batch = self.batch;
        timely(&mut self.clock, batch.limit_us)?;
        let mut admit = || timely(&mut self.clock, batch.limit_us);
        match &self.held {
            Some(held) => zero_held(rig, held, &batch.shape, &mut admit),
            None => zero(rig, &self.dir, &batch.shape, &mut admit),
        }
    }

    /// The cold open and the fills. Row `fill` counts the fills and ends the tenure with the owner's stop; row `hit` ends it with a clean stop, which leaves the owner file for the warm open.
    fn filled<'a, R: CellRig<'a>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        let batch = self.batch;
        let storages = Storages::default();
        let mut tenure = self.opened(rig, &storages, Opened::Cold)?;
        let rows = fills(&batch.pattern, batch.fills);
        let counted = batch.row == Row::Fill;
        let sent = self.requested(rig, &mut tenure, ("fill", &rows), counted);
        match (sent, batch.row) {
            (Err(cut), _) => Err(cut.behind(stop(rig, tenure))),
            (Ok(()), Row::Fill) => stop(rig, tenure),
            (Ok(()), Row::Hit) => {
                let mut admit = || timely(&mut self.clock, batch.limit_us);
                clean_stop(rig, tenure, &mut admit).map(drop)
            }
        }
    }

    /// The warm open and the counted hits of the filled keys, ended with the owner's stop.
    fn hit<'a, R: CellRig<'a>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        let batch = self.batch;
        let storages = Storages::default();
        let mut tenure = self.opened(rig, &storages, Opened::Warm)?;
        let rows = hits(&batch.pattern, batch.fills, batch.hits);
        match self.requested(rig, &mut tenure, ("hit", &rows), true) {
            Ok(()) => stop(rig, tenure),
            Err(cut) => Err(cut.behind(stop(rig, tenure))),
        }
    }

    /// Runs `stretch` over `rig`. A bench calls it from [`Bench::over`].
    pub(super) fn stretch<'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        match stretch {
            Stretch::Zero => self.zeroed(rig),
            Stretch::Fill => self.filled(rig),
            Stretch::Hit => self.hit(rig),
        }
    }
}

/// The order of a run. The one draw stands directly behind the zeroing that ran to its end, the place the cell's sessions state for a draw, and brings the sessions of every open of the run: one open for row `fill`, and for row `hit` the cold open and the warm open behind the clean stop, which takes the next session of the draw, above the one the owner file names. A draw that does not bring them cuts the run ahead of the fills.
fn ordered<'a, B: Bench<'a>, C: FnMut() -> Option<u64>>(
    bench: &mut B,
    run: &mut Runner<'_, C>,
) -> Result<(), Cut> {
    run.dir = bench.admits(&run.dir)?;
    run.held = bench.held();
    let row = run.batch.row;
    bench.over(run, Stretch::Zero)?;
    bench.draw(match row {
        Row::Fill => 1,
        Row::Hit => 2,
    })?;
    bench.over(run, Stretch::Fill)?;
    match row {
        Row::Fill => Ok(()),
        Row::Hit => bench.over(run, Stretch::Hit),
    }
}

/// `sent` runs `batch` over `bench` in the state directory `dir`, reads the limit on `clock` and prints the two lines to `out`. `Ran.cut` names the step that ended the run early.
pub(super) fn sent<'a, B: Bench<'a>>(
    bench: &mut B,
    dir: &Path,
    batch: &Batch,
    clock: impl FnMut() -> Option<u64>,
    out: &mut dyn Write,
) -> Ran {
    let Some(slots) = NonZeroUsize::new(batch.shape.concurrency as usize) else {
        return Ran {
            opens: Vec::new(),
            lines: Vec::new(),
            cut: Some(Cut::new("concurrency")),
        };
    };
    let mut runner = Runner {
        batch,
        dir: dir.to_owned(),
        held: None,
        slots,
        clock: timed::forward(clock),
        out,
        opens: Vec::new(),
        lines: Vec::new(),
    };
    let cut = ordered(bench, &mut runner).err();
    Ran {
        opens: runner.opens,
        lines: runner.lines,
        cut,
    }
}
