//! The fencer's steps of a trial, over any driver that runs reservation commands: the issuer's fence, the scans
//! behind a completed fence, the issuer's word to the holder on a trial it recorded, and the closing scans. The
//! cases on hardware and the cases without it run these same steps.

use serde_json::{Value, json};

use super::handoff::Handoff;
use super::reading::{Trial, Word};
use super::record::Handed;
use super::scan::{Scans, View};
use super::session::{Inputs, Side, clocks, control, label, realtime};
use super::stamp::UNIT;
use crate::failover::evidence::{Holding, Pair};
use crate::host::fencer::Release;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, CommandTable, Disk, EngineBudget, Fenced, ReservationCommand};

/// The nanoseconds between two Reports of an issuer that waits for the holder's pair to hold.
const REPORT_GAP: u64 = 10_000_000;

/// The count of an issuer's waiting Reports. A wait takes a Report every [`REPORT_GAP`], and the widest wait
/// the inputs admit, a window and a word's margin of 63 bits of nanoseconds each, takes more of them than 32
/// bits count: [`reports_in`] states how many, and this type holds that count whole.
pub(super) type Reports = u64;

/// The most Reports an issuer's wait of `wait` nanoseconds takes: one at its start, one every [`REPORT_GAP`]
/// while it lasts, and the one that ends it.
pub(super) const fn reports_in(wait: u64) -> Reports {
    wait / REPORT_GAP + 2
}

/// The count's width as an inequality: the longest wait a clock of 64 bits of nanoseconds holds takes more
/// Reports than 32 bits count.
const _: () = assert!(reports_in(u64::MAX) > u32::MAX as Reports);

/// The fence a side sent: the times around the Preempt-and-Abort on the side's clock, how the command ended, and
/// what the confirming Report showed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Fence {
    pub(super) start: u64,
    pub(super) end: u64,
    /// `Err` holds the status the command ended with, or the step that kept it from ending, in words.
    pub(super) ended: Result<(), String>,
    /// `None` where the confirming Report did not show the issuer as the one holder; else whether it showed the
    /// issuer as the sole registrant too.
    pub(super) sole_registrant: Option<bool>,
}

impl Fence {
    /// Whether the fence is none a trial counts behind: the command did not end with success, or no confirming
    /// Report showed its sender as the one holder.
    pub(super) fn failed(&self) -> bool {
        self.ended.is_err() || self.sole_registrant.is_none()
    }

    /// The fence's part of its trial's record line.
    pub(super) fn json(&self) -> Value {
        json!({
            "start": self.start,
            "end": self.end,
            "status": self.ended.as_ref().err().map_or("success", String::as_str),
            "issuer_is_the_one_holder": self.sole_registrant.is_some(),
            "sole_registrant": self.sole_registrant,
        })
    }
}

impl Inputs {
    /// The seeded wait of `trial`, 1.0 to 3.0 seconds: from the first Report that shows the holder holding to
    /// the issuer's Register, from the earlier incarnation's first completed write to its disable, and from the
    /// own key's first completed write to the closing of its writer ahead of its fence.
    pub(super) fn wait(&self, trial: u32) -> u64 {
        let mut seeded = crate::storage::seeded::SplitMix64::new(self.seed ^ u64::from(trial));
        1_000_000_000 + seeded.below(2_000_000_001)
    }

    /// Where and when the issuer plants its write in the control `number`: the unit of the control's region,
    /// counted from the region's first, and the nanoseconds behind the fence's end at which the plant is due,
    /// below the time of the window's last planned slot, so that a planned scan stands behind it. Both come
    /// from the control's seeded generator, behind the draw of its [`wait`](Self::wait). The unit is one
    /// behind the region's first: a holder writes the first unit whatever count of writes it keeps in flight,
    /// so a stamp of the holder's stands beside the plant, and the issuer's word on the control can name the
    /// holder's run by it. A run with a control holds a region of two units or more.
    pub(super) fn planting(&self, number: u32) -> (u64, u64) {
        let mut seeded = crate::storage::seeded::SplitMix64::new(self.seed ^ u64::from(number));
        seeded.below(2_000_000_001);
        let last = self.window / self.interval * self.interval;
        let due = seeded.below(last.max(1));
        let behind = (self.region_bytes / u64::from(UNIT))
            .saturating_sub(1)
            .max(1);
        (1 + seeded.below(behind), due)
    }

    /// The nanoseconds an issuer waits ahead of `trial` for the holder's pair to hold: the window and a minute,
    /// and behind the plan's first entry the margin of its word longer, since the holder takes the reservation
    /// back only behind that word and may look for it through that margin.
    pub(super) fn holder_wait(&self, trial: u32) -> u64 {
        let first = self.plan().first() == Some(&trial);
        let margin = if first { 0 } else { self.word };
        self.patience().saturating_add(margin)
    }
}

/// What the scans of trial `number`'s region are taken with.
fn view<'p>(side: &Side<'p>, number: u32) -> View<'p> {
    // A control's view holds its plant: the unit and the time the inputs give it, and the side's nonce.
    let plant = control(number).map(|_| {
        let (unit, due) = side.inputs.planting(number);
        (unit, due, side.nonce)
    });
    View {
        pace: side.steps.pace,
        images: side.record.images(),
        trial: number,
        region: side.inputs.region_of(number),
        region_bytes: side.inputs.region_bytes,
        window: side.inputs.window,
        interval: side.inputs.interval,
        plant,
    }
}

/// The issuer's steps up to its confirming Report. It takes Reports until one shows `holder` as the one holder
/// with its own row absent, waits the trial's seeded time from that Report, registers, and sends the fence: the
/// Preempt-and-Abort of the holder's key, resolved from that Report and timed at its start and its end. Returns
/// the gate value of the issuer's pair where the confirming Report shows it as the one holder. The wait for the
/// holder lasts the window and a minute, and behind the first trial the margin of the issuer's word longer, since
/// the holder takes the reservation back only behind that word and may look for it through that margin: behind
/// that bound the last Report is kept and the trial fails.
///
/// A waiting Report that shows two holding pairs, or a count its entries do not bear, is a table no step of a
/// trial leaves under a reservation one pair holds. The wait ends there: the Report is kept whole and the trial
/// fails, whatever a later Report would show.
fn preempt<D: Disk>(
    side: &mut Side<'_>,
    table: &mut CommandTable<'_, D>,
    trial: &mut Trial,
    holder: Pair,
) -> Result<Fenced, String> {
    let (own, bounds, pace) = (side.steps.own, side.steps.bounds, side.steps.pace);
    let patience = side.inputs.holder_wait(trial.number);
    let deadline = pace.now().saturating_add(patience);
    let mut waited: Reports = 0;
    let seen = loop {
        let seen = side.steps.report(table)?;
        match seen.holding(&bounds) {
            Holding::One(holding) if holding == holder && !seen.lists(own) => break seen,
            contradiction @ (Holding::Several | Holding::Inconclusive) => {
                trial.reports.push(("contradicts", pace.now(), seen));
                return Err(format!(
                    "a waiting Report shows a table no step leaves: {contradiction:?}"
                ));
            }
            Holding::Nobody | Holding::One(_) => {}
        }
        waited += 1;
        if pace.now() > deadline {
            trial.reports.push(("waited", pace.now(), seen));
            let fault = "no Report showed the holder's pair holding with the issuer's row absent";
            return Err(fault.to_owned());
        }
        pace.until(pace.now() + REPORT_GAP);
    };
    let shown = pace.now();
    let note = format!("{waited} Reports ahead of this one showed another table and are not kept");
    trial.notes.push((shown, note));
    let fence = seen.preempt_of(holder, own, &bounds);
    trial.reports.push(("holder-holds", shown, seen));
    let fence = fence?;
    pace.until(shown + side.inputs.wait(trial.number));
    let register = ReservationCommand::Register { new: own.key };
    side.steps.change(table, register)?;
    let start = pace.now();
    let ended = side.steps.change(table, fence);
    trial.fence = Some(Fence {
        start,
        end: pace.now(),
        ended: ended.clone(),
        sole_registrant: None,
    });
    ended?;
    confirmed(side, table, trial, "the issuer")
}

/// The confirming Report behind a fence that ended with success: taken on `table` and kept in `trial`. Where
/// it shows the side's own pair as the one holder, the trial's fence takes whether it shows that pair as the
/// sole registrant too. `who` names the side's pair in the refusal's words.
///
/// Returns the gate value of the side's own pair.
///
/// # Errors
///
/// In words: the Report that failed, or that it does not show `who` as the one holder.
pub(super) fn confirmed<D: Disk>(
    side: &mut Side<'_>,
    table: &mut CommandTable<'_, D>,
    trial: &mut Trial,
    who: &str,
) -> Result<Fenced, String> {
    let (own, bounds) = (side.steps.own, side.steps.bounds);
    let confirming = side.report(table, trial, "confirming")?;
    let fenced = confirming.fenced(own, &bounds);
    if let (Some(fence), Some(_)) = (&mut trial.fence, &fenced) {
        fence.sole_registrant = Some(confirming.others(own).is_empty());
    }
    fenced.ok_or_else(|| format!("the confirming Report does not show {who} as the one holder"))
}

/// The end of a trial's steps on `table`, whose side `whose` names. Behind a fence that `fenced` holds as
/// confirmed and the idle table's release, the scans of the trial's region run through the driver. A trial
/// whose steps failed takes their fault and no scan. A table that still owns a command is closed and handed
/// back with no scan, and a trial whose steps left no fault then takes one that names the table.
///
/// Returns the driver, or the table where it still owns a command, for the caller's proven stop.
///
/// # Safety
///
/// As for [`watch`].
pub(super) unsafe fn released<'a, D: Disk>(
    side: &Side<'_>,
    table: CommandTable<'a, D>,
    arena: &'a BufferArena<TestPlatform>,
    trial: &mut Trial,
    (fenced, whose): (Result<Fenced, String>, &str),
) -> Release<'a, D> {
    match (table.release_idle(), fenced) {
        (Ok(mut disk), Ok(fenced)) => {
            // SAFETY: the caller's contract is this function's; the released table left the driver no command.
            unsafe { watch(side, &mut disk, arena, trial, &fenced) };
            Release::Driver(disk)
        }
        (Ok(disk), Err(fault)) => {
            trial.fault = Some(fault);
            Release::Driver(disk)
        }
        (Err(mut table), fenced) => {
            table.close();
            let owned = || format!("{whose} table still owns a command");
            trial.fault = Some(fenced.err().unwrap_or_else(owned));
            Release::Outstanding(table)
        }
    }
}

/// One trial of the issuer over `disk`: its fence through a table of its own, then, behind a completed fence and
/// the idle table's release, the scans of the trial's region through the driver. A run whose regions do not lie
/// whole on the volume takes no step: its trial reads `failure` with neither the reservation nor the medium
/// touched, where a scan's refused read behind the preempt would else be the first thing to meet such a region.
/// Returns the driver, or the table where it still owns a command, for the caller's proven stop.
///
/// # Safety
///
/// As for [`watch`].
pub(super) unsafe fn fence<'a, D: Disk>(
    side: &mut Side<'_>,
    disk: D,
    arena: &'a BufferArena<TestPlatform>,
    number: u32,
    holder: Pair,
) -> (Release<'a, D>, Trial) {
    let mut trial = Trial::new(number, side.inputs.region_of(number));
    // The table holds the side's reservation commands and one more: the sum is made in 64 bits and narrowed
    // once, so a count that does not fit fails the trial by value with the driver handed back.
    let Ok(depth) = u16::try_from(u64::from(side.steps.limits.commands()) + 1) else {
        trial.fault = Some("the issuer's table would pass a depth of 16 bits".to_owned());
        return (Release::Driver(disk), trial);
    };
    let mut budget = EngineBudget::new(usize::MAX);
    let mut table = match CommandTable::new(disk, arena, depth, &mut budget) {
        Ok(table) => table,
        Err((refusal, disk)) => {
            trial.fault = Some(format!("the issuer's table was refused: {refusal:?}"));
            return (Release::Driver(disk), trial);
        }
    };
    let fenced = if side.inputs.fits(number, table.geometry().capacity()) {
        preempt(side, &mut table, &mut trial, holder)
    } else {
        Err("the trials' regions do not lie whole on the volume".to_owned())
    };
    // SAFETY: the caller's contract is this function's.
    let released = unsafe { released(side, table, arena, &mut trial, (fenced, "the issuer's")) };
    (released, trial)
}

/// Opens `disk`'s medium with `fenced` and scans the trial's region through the window behind the trial's
/// fence. A trial that holds no fence is faulted and not scanned, and a trial whose window left no saved last
/// image is faulted behind its scans: its closing scan has nothing to compare with, so the side starts no
/// further trial.
///
/// # Safety
///
/// `disk` holds no outstanding command, and where a read of the trial's scans failed, which their `halted`
/// holds, the caller submits nothing more through `disk`. The caller keeps the two duties of the scans' reader
/// for every driver, a simulated device's among them. On an unwind out of this call it aborts the process, or,
/// for a simulated device alone, never again lets a call of the driver or of a control of that device run a
/// command of it, neither before the arena is dropped nor behind it. Behind a failed read it ends `disk` through
/// a proven stop before the arena unmaps, or, for a simulated device, never again calls the driver or a control
/// of it.
pub(super) unsafe fn watch<D: Disk>(
    side: &Side<'_>,
    disk: &mut D,
    arena: &BufferArena<TestPlatform>,
    trial: &mut Trial,
    fenced: &Fenced,
) {
    let Some(fence) = &trial.fence else {
        let fault = "the trial holds no fence for its scans to stand behind".to_owned();
        trial.fault.get_or_insert(fault);
        return;
    };
    disk.admit_medium(fenced);
    let (view, fence) = (view(side, trial.number), fence.start..fence.end);
    // SAFETY: the caller's contract is this function's.
    let scans = unsafe { Scans::watch(disk, arena, &view, fence) };
    if let Some((_, Err(unsaved))) = &scans.last {
        let fault = format!("the window's last image was not saved: {unsaved}");
        trial.fault.get_or_insert(fault);
    }
    trial.scans = Some(scans);
}

/// Records the issuer's `trial` and, where it read neither a landing nor a failure and both of the record's
/// sinks took its lines, hands the holder the issuer's word on it: the holder starts its next trial only behind
/// that word. The word lists the nonces of the stamps of this trial that the trial's last image holds, read
/// from the image's file as the closing scan reads it, so it names the holder's run by what the issuer read
/// from the region. A trial that read a landing or a failure, and a record that refused a line, hand no word
/// and write no line of a hand-off. A trial whose last image holds no stamp of the trial, or does not read
/// back, is recorded with the word withheld and why. The word's file takes its name, where the holder's side
/// looks for it, only behind the record's synced `handoff` line; a hand-off that fails at that line or behind
/// it, with no word under the name, fails the trial. Returns the trial's word as it stands behind the
/// hand-off, and whether the issuer's word on the trial stands where the holder's side finds it.
pub(super) fn recorded(side: &mut Side<'_>, trial: &Trial) -> (Word, bool) {
    let word = side.record.trial(trial);
    if word.stops() || side.record.refused().is_some() {
        return (word, false);
    }
    let scanned = trial.scans.as_ref().ok_or("the trial took no scans");
    let stamped = scanned
        .map_err(str::to_owned)
        .and_then(|scans| scans.stamped(&view(side, trial.number)));
    let said = stamped.map(|holders| {
        let said = Handoff {
            trial: trial.number,
            seed: side.inputs.seed,
            holders,
            issuer: side.nonce,
            read: word,
            // The word on a control states the issuer's plan, which the holder compares with its own.
            plan: control(trial.number).map(|_| side.inputs.stated()),
        };
        said.line()
    });
    let pace = side.steps.pace;
    let handed = side
        .record
        .handoff(trial.number, said, || clocks(pace, realtime()));
    match handed {
        Handed::Stands => (word, true),
        Handed::Withheld => (word, false),
        Handed::Failed => (Word::Failure, false),
    }
}

/// The issuer's trials over `disk`, one behind the other in the order of the run's plan, and then its closing
/// scans. The plan's first entry is a control, and each further control stands ahead of a trial of its own: a
/// control is fenced, scanned and recorded as a trial is, with the issuer's plant in its window, and no entry
/// follows a control that did not read `seen`. Each trial is fenced,
/// scanned and recorded, with the issuer's word handed behind it. No trial follows a landing, a failure, a line
/// the record refused, or a table that still owns a command: at the first block that differs behind a completed
/// fence the issuer starts no further trial and sends no further reservation command. No trial follows a word
/// the issuer did not hand either: the holder takes the reservation back only behind that word, so the issuer's
/// wait for it would end as a failure that the withheld word made. Behind such a word on a trial that is not
/// the last, the record takes an `unadmitted` line with the trial the issuer does not fence and why, and the
/// side ends at a status other than 0. The closing scans of
/// every trial's region follow where the driver was released and the last trial took its scans: a last trial
/// that took none left the reservation with the holder, whose hold refuses the issuer's reads. A control takes
/// no closing scan: the trial behind it writes the control's region, and that trial's closing scan closes it.
/// Returns the
/// driver, or the table where it still owns a command, for the caller's proven stop.
///
/// # Safety
///
/// As for [`watch`], over every trial and the closing scans: `disk` holds no outstanding command, on an unwind
/// out of this call the caller aborts the process or, for a simulated device alone, never again lets a call of
/// the driver or of a control of that device run a command of it, and it ends the returned driver through a
/// proven stop before the arena unmaps or, for a simulated device, never again calls the driver or a control
/// of it behind a failed read.
pub(super) unsafe fn issuing<'a, D: Disk>(
    side: &mut Side<'_>,
    disk: D,
    arena: &'a BufferArena<TestPlatform>,
    holder: Pair,
) -> Release<'a, D> {
    // The driver between trials, each trial's scans for the closing scans, and whether the last trial took scans.
    let (mut held, mut watched, mut holds) = (Release::Driver(disk), Vec::new(), false);
    for number in side.inputs.plan() {
        let Release::Driver(disk) = held else {
            unreachable!("a trial starts only over a released driver")
        };
        // SAFETY: the caller's contract is this function's; the driver comes from the caller or from the idle table of the trial before, so it holds no command; a failed scan reads `failure`, which ends the trials.
        let (released, mut trial) = unsafe { fence(side, disk, arena, number, holder) };
        held = released;
        let (word, handed) = recorded(side, &trial);
        holds = trial.scans.is_some();
        // A control's scans are kept for no closing scan: the trial behind it writes the control's region, and
        // that trial's closing scan closes it.
        let closes = control(number).is_none();
        watched.extend(
            trial
                .scans
                .take()
                .filter(|_| closes)
                .map(|scans| (number, scans)),
        );
        if word.stops() || side.record.refused().is_some() || !matches!(held, Release::Driver(_)) {
            break;
        }
        if let (false, Some(next)) = (handed, side.inputs.behind(number)) {
            let why = format!(
                "the issuer handed no word on trial {}, and the holder starts no trial without one",
                label(number)
            );
            let at = clocks(side.steps.pace, realtime());
            side.record.unadmitted(next, &why, &at);
            break;
        }
    }
    if let (Release::Driver(disk), true) = (&mut held, holds) {
        // SAFETY: as for the trials; `close` scans nothing once a read of a scan of the case failed.
        unsafe { close(side, disk, arena, &watched) };
    }
    held
}

/// A case's last act: one more scan of every trial's region against the trial's last image, each written into
/// the record. No region is scanned once a read of a scan of the case failed, since its driver then awaits its
/// proven stop. A trial whose last image does not read back has its closing line with that failure and no scan,
/// and the trials behind it are scanned: no read is outstanding at the driver.
///
/// # Safety
///
/// As for [`watch`]; `disk` may hold the reads of a failed scan only where that scan is among `trials`.
pub(super) unsafe fn close<D: Disk>(
    side: &mut Side<'_>,
    disk: &mut D,
    arena: &BufferArena<TestPlatform>,
    trials: &[(u32, Scans)],
) {
    if trials.iter().any(|(_, scans)| scans.halted) {
        return;
    }
    for (number, scans) in trials {
        // SAFETY: the caller's contract is this function's, and no read of a scan of the case has failed up to here.
        let closing = unsafe { scans.again(disk, arena, &view(side, *number)) };
        side.record.closing(*number, &closing);
        if closing.halted {
            return;
        }
    }
}
