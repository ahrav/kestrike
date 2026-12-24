//! A batch's stretches over any `CellRig`: the owner's zeroing, open, clean stop and stop, and the timed loop's closed mode over the cell's operations, each called as the cell gives it.
//!
//! A run is a zeroing, one call of the bench's draw directly behind it and the fill stretch, and for row `hit` the hit stretch behind that. The fill stretch opens cold and sends the fills; row `fill` counts them and ends with the owner's stop, and row `hit` ends with a clean stop. The hit stretch opens warm, sends the counted hits and ends with the owner's stop. Each open takes its session from the rig of its stretch, and a store-backed bench hands out there the sessions its draw brought. Where the bench holds a descriptor on the state directory, the zeroing, each open and the clean stop go by the path of that descriptor, so they act in the directory it holds whatever the directory's name leads to by then. [`Runner`] prints `BATCH` directly ahead of the first counted request. Where the timed loop returns with every counted request ended as the row asks, the runner folds their slots into the digest, 16 bytes a fill and 20 a hit, and prints `WORK`; every other end of the loop is a cut, which leaves `BATCH` the last line. The two lines stand around the counted requests alone: the fills ahead of a row `hit`'s gets end ahead of `BATCH`. An open that reads another word than its stretch asks, and a request that ends otherwise than acknowledged or hit, cuts the run.

use std::io::Write;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use super::super::cell::measure::{inside, tagged};
use super::super::cell::ops::{Local, Op, Outcome, STAGED_LIMIT, overstaged};
use super::super::cell::owner::{
    Attach, CellRig, Cut, OpenRecord, Opened, Refused, Storages, Tenure, Turn, clean_stop, open,
    stop, zero, zero_held,
};
use super::super::cell::timed::{self, Bounds, Ends, Mode, Sample};
use super::requests::{Batch, Row, fills, hits};
use super::sums::{Room, Slotted, Summed};

/// A part of the run that one rig carries from its first step to its last. The bench's draw stands between two stretches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stretch {
    Zero,
    Fill,
    Hit,
}

/// A bench carries a batch's stretches over its device and draws the sessions of its opens, as the cell's bench does for the five phases. An open takes its session through [`CellRig::authority`] of the rig its stretch runs over: a store-backed bench hands out there the sessions its draw brought. The simulated rig as it is made makes a session at each open; one that is given drawn sessions hands those out, one whose store refuses gives none, and one over a reach takes the session its reach draws.
pub(super) trait Bench<'a> {
    /// The directory the runner works in. A store-backed bench refuses `dir` where it resolves to another directory than its session store's.
    fn admits(&mut self, dir: &Path) -> Result<PathBuf, Cut> {
        Ok(dir.to_owned())
    }

    /// `Some` holds the path of a descriptor the bench keeps open on the admitted directory. The zeroing then runs through [`zero_held`] on that path, and each open and the clean stop go by [`held_form`] of it, so every step of the run acts in the directory the descriptor holds, whatever the admitted directory's name leads to by then.
    fn held(&mut self) -> Option<PathBuf> {
        None
    }

    /// Runs `stretch` of `run` over a rig of this bench through [`Runner::stretch`].
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut>;

    /// Draws the sessions that the next `opens` opens can take. The runner calls it once, directly behind the zeroing that ran to its end, when the zeroing's driver has stopped. A cut it returns ends the run ahead of the fills.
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

/// What a run leaves: every open record in order, refusals included, each line that was printed and flushed, and the step that cut the run. `lines` holds `WORK` behind `BATCH` only where every counted request ended as the row asks. It holds `BATCH` alone where the counted loop was cut, by a request, the limit or a failed read step, or where `WORK` could not be printed. It holds no line where the run was cut ahead of `BATCH`: at the zeroing, the draw or an open, and for row `hit` in the fills ahead of its counted gets, which print none. A stop that fails behind `WORK` leaves both lines beside its cut.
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

/// During `open`, admission checks and warm-load wait turns share the deadline `batch.limit_us` on the run's clock.
struct Limited<'c, C> {
    clock: &'c mut C,
    limit_us: u64,
}

impl<C: FnMut() -> Option<u64>> Attach for Limited<'_, C> {
    fn admit(&mut self) -> Result<(), Cut> {
        timely(self.clock, self.limit_us)
    }

    fn turn(&mut self) -> Turn {
        Turn::within((self.clock)(), self.limit_us)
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

/// The cut of an open that gave no tenure, made by the cell's own conversion of a refusal. It reads the text of the admission's cut that refused the open, or else the code `open refused` with the record's reason code and its reason. Where a teardown step failed, it stands behind either, and the cut is unproven where the record or the admission's cut is.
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

/// The held form of a state directory: `held`, the path of a descriptor its bench keeps open on that directory, closed by `.`.
///
/// The path leads through the descriptor and not through the directory's name, so each step that resolves it acts in the directory the descriptor holds, whatever takes that directory's name. The owner's open reads and retires the owner file by the path it is given and hands that path to its tenure, whose clean stop publishes the owner file and its scope by it. The closing `.` makes the directory itself the path's last component, so a check of the entry at the path reads the directory and not the descriptor's link.
pub(super) fn held_form(held: &Path) -> PathBuf {
    held.join(".")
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

    /// Opens a tenure through the owner's [`open`] and keeps its record. The open goes by the path the bench holds, in the [`held_form`], and by the admitted directory's name where the bench holds none; the tenure carries that path into its clean stop. A refused open, and an open that reads another word than `asked`, cuts the run. The owner's stop runs on the tenure of the latter first, and a stop that fails stands behind the cut.
    fn opened<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        storages: &'s Storages,
        asked: Opened,
    ) -> Result<Tenure<'s, 'a, R::Disk>, Cut> {
        let batch = self.batch;
        let held = self.held.as_deref().map(held_form);
        let dir = held.as_deref().unwrap_or(&self.dir);
        let mut limited = Limited {
            clock: &mut self.clock,
            limit_us: batch.limit_us,
        };
        let (record, tenure) = open(rig, dir, &batch.shape, storages, &mut limited);
        let read = record.open;
        let tenure = tenure.ok_or_else(|| refused(&record));
        self.opens.push(record);
        let tenure = tenure?;
        if read == asked {
            return Ok(tenure);
        }
        let (read, asked) = (read.word(), asked.word());
        let other = Cut::new(format!("open {read} where the row asks {asked}"));
        Err(other.behind(stop(rig, tenure)))
    }

    /// Sends `rows`, the requests of row `sent`, through the cell's operations in the timed loop's closed mode at the batch's concurrency. The requests of the batch's own row are the counted ones: the runner prints `BATCH` directly ahead of their loop and, where the loop returns whole, folds their slots into the digest and prints `WORK`. The fills ahead of a row `hit`'s gets are sent the same way and end ahead of `BATCH`. Every row must start and end acknowledged or hit. A request that ended acknowledged or hit and left its place empty cuts the stretch in words that name its cause, `<row>: <operation> of key <key> <cause>`: a hit with no sum of a complete read at its version, a fill in a class the stretch does not hold, or a get of another version than the stretch's first; that cut stands in the place of the loop's own, which reads such an end as an error alone. Behind a loop that returned whole, a stretch with no digest is cut as `<row>: no digest of <count> requests`, with the reason behind it. The slots and the sums stand in `room`, which [`Runner::roomed`] reserved for `rows` ahead of the tenure's open.
    fn requested<'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        tenure: &mut Tenure<'_, 'a, R::Disk>,
        sent: Row,
        (rows, room): (&[timed::Row], Room),
    ) -> Result<(), Cut> {
        let batch = self.batch;
        let (phase, counted) = (sent.word(), sent == batch.row);
        let (seed, classes) = (batch.pattern.seed, batch.shape.classes.as_slice());
        let Room {
            sums,
            slots,
            flights,
        } = room;
        let mut summed = Summed::over(rig, &sums);
        let Some(local) = Local::new(&mut summed, tenure, seed, classes) else {
            return Err(Cut::new("reader"));
        };
        let mut ops = Slotted::roomed(local, &sums, classes, (slots, flights));
        let bounds = Bounds {
            concurrency: self.slots,
            cut_us: batch.limit_us,
            cut: "limit",
            phase,
            filling: false,
            ends: Ends::AtPoll,
        };
        if counted {
            let (count, slots) = (rows.len(), self.slots);
            let line = format!(
                "{{\"row\": \"{phase}\", \"seed\": {seed}, \"count\": {count}, \"concurrency\": {slots}}}"
            );
            self.said("BATCH", &line)?;
        }
        let mut take = |sample: Sample| served(phase, &sample);
        let rows_of = (rows, classes);
        let looped = timed::run(
            &mut ops,
            &mut self.clock,
            rows_of,
            Mode::Closed,
            bounds,
            &mut take,
        );
        if let Some((request, cause)) = ops.unworked() {
            let (op, key, cause) = (request.op.word(), request.key, cause.words());
            return Err(Cut::new(format!("{phase}: {op} of key {key} {cause}")));
        }
        looped?;
        let Some(digest) = ops.digest(rows.len()) else {
            let count = rows.len();
            let why = match sums.borrow().untaken() {
                true => "a complete read is no request's",
                false => "a place is empty",
            };
            return Err(Cut::new(format!(
                "{phase}: no digest of {count} requests: {why}"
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

    /// The room of a stretch that sends `rows`: their slots, the flights of the batch's concurrency and the sums of those reads. A reservation that is refused is the cut `memory`.
    fn roomed(&self, rows: &[timed::Row]) -> Result<Room, Cut> {
        Room::reserved(rows.len(), self.slots.get())
    }

    /// The cold open and the fills. Row `fill` counts the fills and ends the tenure with the owner's stop; row `hit` ends it with a clean stop, which leaves the owner file for the warm open. The rows are made and their room is reserved ahead of the open, so no reservation is made while the tenure stands, and one that is refused cuts the run with no tenure standing. Beside the requests the tenure holds its open, the two lines of a row `fill` with the pass that folds the digest, and its stop.
    fn filled<'a, R: CellRig<'a>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        let batch = self.batch;
        let storages = Storages::default();
        let rows = fills(&batch.pattern, batch.pattern.keys)?;
        let room = self.roomed(&rows)?;
        let mut tenure = self.opened(rig, &storages, Opened::Cold)?;
        let sent = self.requested(rig, &mut tenure, Row::Fill, (&rows, room));
        match (sent, batch.row) {
            (Err(cut), _) => Err(cut.behind(stop(rig, tenure))),
            (Ok(()), Row::Fill) => stop(rig, tenure),
            (Ok(()), Row::Hit) => {
                let mut admit = || timely(&mut self.clock, batch.limit_us);
                clean_stop(rig, tenure, &mut admit).map(drop)
            }
        }
    }

    /// The warm open and the counted hits of the filled keys, ended with the owner's stop. The rows are made and their room is reserved ahead of the open.
    fn hit<'a, R: CellRig<'a>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        let batch = self.batch;
        let storages = Storages::default();
        let rows = hits(&batch.pattern, batch.pattern.keys, batch.hits)?;
        let room = self.roomed(&rows)?;
        let mut tenure = self.opened(rig, &storages, Opened::Warm)?;
        match self.requested(rig, &mut tenure, Row::Hit, (&rows, room)) {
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

/// The order of a run. The bench's one draw stands directly behind the zeroing that ran to its end, where the cell's store-backed draw asks to be called, since behind a refusal it may remove the session store. It asks for the sessions of every open of the run: one open for row `fill`, and for row `hit` the cold open and the warm open behind the clean stop, whose session stands above the one the owner file names. A cut the draw returns ends the run ahead of the fills.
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

/// The slots of a batch that fits, or the cut that names what does not fit: `concurrency` where the shape's concurrency is 0, `staged` with the counts where that many fills of the shape's largest class in flight would pass the cell's bound on staged bytes, `class <index>: a body of 0 bytes` for the first class of the shape whose body holds no byte, in the words of the cell's five-phase runner, `classes` where the pattern stands over other classes than the shape's, in their order, `counts` where the pattern holds 0 keys, which are the batch's fills, or where the row counts 0 requests, and `guard` where the row is `hit` and the shape has no warm guard or its guard cannot be computed, since that row's second open must read warm. The pattern gives each request its class and the shape that class's lengths. The batch holds its count of fills once, as the pattern's keys, and the check holds that count to 1 or more itself, whatever built the pattern, so a batch that fits sends every row in the class of its pattern and draws each hit below a count of fills of 1 or more.
fn fitted(batch: &Batch) -> Result<NonZeroUsize, Cut> {
    let slots = NonZeroUsize::new(batch.shape.concurrency as usize);
    let slots = slots.ok_or_else(|| Cut::new("concurrency"))?;
    let records = (batch.shape.classes.iter()).map(|class| class.staged());
    if let Some(largest) = overstaged(slots.get(), records) {
        return Err(Cut::new(format!(
            "staged: {slots} fills of {largest} bytes pass {STAGED_LIMIT}"
        )));
    }
    let bodiless = (batch.shape.classes.iter()).position(|class| class.body == 0);
    if let Some(class) = bodiless {
        return Err(Cut::new(format!("class {class}: a body of 0 bytes")));
    }
    if batch.pattern.classes() != batch.shape.classes.as_slice() {
        return Err(Cut::new("classes"));
    }
    if batch.pattern.keys == 0 || batch.count() == 0 {
        return Err(Cut::new("counts"));
    }
    let guarded = || batch.shape.guard().is_ok_and(|guard| guard.is_some());
    if batch.row == Row::Hit && !guarded() {
        return Err(Cut::new("guard"));
    }
    Ok(slots)
}

/// `sent` runs `batch` over `bench`, reads the limit on `clock` and prints the two lines to `out`. `dir` is the state directory the caller names: the run works in the directory the bench admits for it, and by the path the bench holds where it holds one. `Ran.cut` names the step that ended the run early. A batch that does not fit is cut ahead of any act on the bench.
pub(super) fn sent<'a, B: Bench<'a>>(
    bench: &mut B,
    dir: &Path,
    batch: &Batch,
    clock: impl FnMut() -> Option<u64>,
    out: &mut dyn Write,
) -> Ran {
    let slots = match fitted(batch) {
        Ok(slots) => slots,
        Err(cut) => {
            return Ran {
                opens: Vec::new(),
                lines: Vec::new(),
                cut: Some(cut),
            };
        }
    };
    let mut runner = Runner {
        batch,
        dir: dir.to_owned(),
        held: None,
        slots,
        clock: timed::forward(clock),
        out,
        opens: Vec::new(),
        lines: Vec::with_capacity(2),
    };
    let cut = ordered(bench, &mut runner).err();
    Ran {
        opens: runner.opens,
        lines: runner.lines,
        cut,
    }
}
