//! The steps of the own key's form, over any driver that runs reservation commands: one side keeps stamped
//! writes in flight, sends the Preempt-and-Abort of its own key over the table that holds them, with no
//! controller disable ahead, and scans the trial's region behind it through the same driver. The case on
//! hardware and the cases without it run these same steps.
//!
//! The steps hold three orders on the side's one thread and one clock. Every write of a trial is set up ahead
//! of the reading that is the fence's start, and none behind it. No poll stands between the last poll ahead of
//! the fence and the fence's submit, so a write with no terminal at the start is one that no poll had returned.
//! The terminals of the poll that returns the fence's terminal are taken at one reading, the fence's end, so a
//! success of that poll or of a later one never reads ahead of the end.

use super::issue::{Fence, close, watch};
use super::reading::{Trial, Word};
use super::reserve::STEP;
use super::session::{Side, held, write_until};
use super::writer::Writer;
use crate::host::fencer::Release;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    BufferArena, Classification, CommandTable, CommandToken, DeviceStatus, Disk, EngineBudget,
    Fenced, ReservationCommand, Terminal,
};

/// The writing of one trial up to its meeting. The side opens its medium behind a Report that shows its own
/// pair as the one holder, resolves its fence from that Report, and keeps stamped writes in flight until the
/// trial's seeded time behind its first completed write has passed or a refused completion met the writer.
/// It then closes the writer and takes one more round, whose poll hands the device every write the table took
/// and sets up none, and records the meeting at a reading taken behind that round: the fence's start. The
/// reading behind the closing round goes into a note, so the trial's line holds a time behind the hand-over
/// of its last write and ahead of the fence's start.
///
/// Returns the fence's command and its start.
///
/// # Errors
///
/// In words, with no fence sent: regions that do not lie whole on the volume, with neither the reservation
/// nor the medium touched; a first Report that fails or shows another table; a fault of the writing; or a
/// refused completion that met the writer ahead of its fence, which is no meeting of this form.
fn met<'a, D: Disk>(
    side: &mut Side<'_>,
    (table, arena): (&mut CommandTable<'a, D>, &'a BufferArena<TestPlatform>),
    trial: &mut Trial,
    writer: &mut Writer,
) -> Result<(ReservationCommand, u64), String> {
    let (own, bounds, pace) = (side.steps.own, side.steps.bounds, side.steps.pace);
    if !side.inputs.fits(trial.number, table.geometry().capacity()) {
        return Err("the trials' regions do not lie whole on the volume".to_owned());
    }
    held(side, table, trial)?;
    let (_, _, shown) = trial.reports.last().expect("the Report that `held` kept");
    let fence = shown.own_fence(own, &bounds)?;
    let wait = side.inputs.wait(trial.number);
    writer.start(table, arena, pace);
    let due = |writer: &Writer| {
        writer.met.is_some() || writer.ready.is_some_and(|at| pace.now() >= at + wait)
    };
    write_until(side, writer, (&mut *table, arena), due, pace.now() + STEP)?;
    writer.close();
    writer.round(table, arena, pace)?;
    let rung = pace.now();
    let note = "the writer closed, and the poll ahead of this reading handed the device every write the table took";
    trial.notes.push((rung, note.to_owned()));
    let start = pace.now();
    writer.fence(start)?;
    Ok((fence, start))
}

/// Sends `fence` over the table that holds the trial's writes and polls until its terminal, a turn between
/// two polls. Each poll's terminals are taken at the one reading behind that poll: the fence's own gives the
/// fence's end and its status, and every other goes to the writer. The trial keeps the fence with its start,
/// its end and how it ended.
///
/// Returns how the fence ended and, where it passed its deadline, its token: the command then still stands
/// in the table, and [`collected`] takes its terminal apart from the writes'.
///
/// # Errors
///
/// In words: a submit the table refused, with no fence in the trial; a terminal that is no write's of the
/// trial, behind the fence's own; a fence that ended with a status other than success; or no terminal of the
/// fence within [`STEP`], which closes the table's admission with the command outstanding. [`STEP`] bounds
/// how long the side polls for the fence and not the result: a terminal that a poll returns is taken.
fn sent<D: Disk>(
    side: &mut Side<'_>,
    table: &mut CommandTable<'_, D>,
    trial: &mut Trial,
    writer: &mut Writer,
    (fence, start): (ReservationCommand, u64),
) -> (Result<(), String>, Option<CommandToken>) {
    let (limits, pace) = (side.steps.limits, side.steps.pace);
    let token = match side.steps.send(table, fence) {
        Ok(token) => token,
        Err(refusal) => return (Err(refusal), None),
    };
    let mut out = Vec::with_capacity(usize::from(table.report().depth));
    let (mut stray, mut overdue) = (None, None);
    // A live table's terminal of a reservation command holds its status; a stopped table's holds none.
    let read = |status: Option<DeviceStatus>| match status {
        Some(status) if status.classify(fence.len(limits)) == Classification::Success => Ok(()),
        Some(status) => Err(format!("{fence:?} ended {status:?}")),
        None => Err(format!("{fence:?} ended with no status")),
    };
    let (end, ended) = loop {
        table.poll(&mut out);
        writer.polled();
        let seen = pace.now();
        let mut ended = None;
        for terminal in out.drain(..) {
            match terminal {
                Terminal::Reservation {
                    token: of, status, ..
                } if of == token => ended = Some(read(status)),
                other => {
                    // Every terminal of the poll is taken, behind a stray one as well.
                    let taken = writer.take(other, seen);
                    stray = stray.or(taken.err());
                }
            }
        }
        match ended {
            Some(ended) => break (seen, ended),
            None if seen - start > STEP => {
                table.close();
                overdue = Some(token);
                break (seen, Err(format!("{fence:?} passed its deadline")));
            }
            None => pace.turn(),
        }
    };
    trial.fence = Some(Fence {
        start,
        end,
        ended: ended.clone(),
        sole_registrant: None,
    });
    (ended.and(stray.map_or(Ok(()), Err)), overdue)
}

/// Collects the terminals the trial's writes still owe, until `deadline`, and sets up no write. `deadline` is
/// the collection's one bound, a reading of the side's clock that [`fenced`] forms ahead of the turn it takes
/// ahead of this call. `overdue` is the token of a fence that passed its deadline and so still stands in the
/// table. A poll of the collection that returns that fence's terminal puts its status into a note of the
/// trial, at the poll's reading, and the collection goes on: the trial holds the end of every write whose
/// terminal a poll admitted by the bound returns, whatever became of the fence. The deadline stays the fence's
/// end and the trial's fault, so the late terminal ends no wait and confirms nothing. The bound is the side's
/// patience at its polls and no cutoff of a result: the clock is read behind each wait and ahead of the poll
/// that follows it, no poll is admitted behind `deadline`, and every terminal of an admitted poll is taken,
/// also where the poll returns behind it.
///
/// # Errors
///
/// In words: the errors of [`write_until`]; a terminal that is neither a write's of the trial nor the overdue
/// fence's, behind every terminal of its poll; or a write still owed its terminal at a reading behind the
/// bound.
fn collected<'a, D: Disk>(
    side: &mut Side<'_>,
    (table, arena): (&mut CommandTable<'a, D>, &'a BufferArena<TestPlatform>),
    trial: &mut Trial,
    writer: &mut Writer,
    (overdue, deadline): (Option<CommandToken>, u64),
) -> Result<(), String> {
    let idle = |writer: &Writer| writer.tokens().is_empty();
    let Some(overdue) = overdue else {
        return write_until(side, writer, (table, arena), idle, deadline);
    };
    let pace = side.steps.pace;
    let mut out = Vec::with_capacity(usize::from(table.report().depth));
    // As `write_until` does, the device moves only behind a poll that returned no terminal, and the clock is
    // read behind that wait and ahead of the poll.
    let mut took = 1;
    while !idle(writer) {
        if took == 0 {
            pace.turn();
        }
        if pace.now() > deadline {
            return Err("the writer passed its deadline".to_owned());
        }
        table.poll(&mut out);
        writer.polled();
        let (seen, mut stray) = (pace.now(), None);
        took = out.len();
        for terminal in out.drain(..) {
            match terminal {
                Terminal::Reservation {
                    token: of, status, ..
                } if of == overdue => {
                    let note = format!("the fence ended behind its deadline: {status:?}");
                    trial.notes.push((seen, note));
                }
                other => {
                    let taken = writer.take(other, seen);
                    stray = stray.or(taken.err());
                }
            }
        }
        if let Some(stray) = stray {
            return Err(stray);
        }
    }
    Ok(())
}

/// One trial's steps on `table`: the writing up to the meeting, the fence, the collection of every terminal
/// still owed, and the confirming Report. Whatever became of the writing or of the fence, the side sets up no
/// further write and collects the terminals its writes still owe, by one bound: [`STEP`] behind the fence's
/// end where the trial holds a fence, one that passed its deadline among them, and behind the reading at
/// which the collection starts where it holds none. The bound is the side's patience at its polls and no
/// cutoff of a result: no poll is admitted behind it, every terminal of an admitted poll is taken, and a write
/// whose terminal no admitted poll returned fails the trial. One turn stands ahead of the collection, so the
/// device moves and the collection's polls read later than the fence's end; the bound is formed ahead of that
/// turn, which so lies inside it. Behind a fence that ended with success the
/// writer takes its veto, by the fence's end, behind the last terminal collected. The confirming Report
/// follows on the idle table: the fence counts as confirmed where it shows the own pair as the one holder,
/// with its host identifier on one row.
///
/// Returns the gate value of the own pair from the confirming Report.
///
/// # Errors
///
/// In words, the first of: the errors of the writing or of the fence, a write still owed its terminal at a
/// reading behind the collection's bound, a confirming Report that failed, and one that does not show the own
/// pair as the one holder.
fn fenced<'a, D: Disk>(
    side: &mut Side<'_>,
    (table, arena): (&mut CommandTable<'a, D>, &'a BufferArena<TestPlatform>),
    trial: &mut Trial,
    writer: &mut Writer,
) -> Result<Fenced, String> {
    let (own, bounds, pace) = (side.steps.own, side.steps.bounds, side.steps.pace);
    let (ended, overdue) = match met(side, (&mut *table, arena), trial, writer) {
        Ok(fence) => sent(side, table, trial, writer, fence),
        Err(fault) => (Err(fault), None),
    };
    writer.close();
    // The collection's one bound, formed ahead of its first turn: the fence's end where the trial holds a
    // fence, and this reading where it holds none, and thirty seconds.
    let from = trial
        .fence
        .as_ref()
        .map_or_else(|| pace.now(), |fence| fence.end);
    let bound = (overdue, from + STEP);
    pace.turn();
    let collected = collected(side, (&mut *table, arena), trial, writer, bound);
    if let Some(Fence {
        end, ended: Ok(()), ..
    }) = &trial.fence
    {
        writer.fenced(*end);
    }
    ended.and(collected)?;
    let confirming = side.report(table, trial, "confirming")?;
    let fenced = confirming.fenced(own, &bounds);
    if let (Some(fence), Some(_)) = (&mut trial.fence, &fenced) {
        fence.sole_registrant = Some(confirming.others(own).is_empty());
    }
    fenced.ok_or_else(|| {
        "the confirming Report does not show the own pair as the one holder".to_owned()
    })
}

/// One trial of the own key's form over `disk`: its writes and its fence through a table of its own, `writes`
/// writes deep beside the reservation commands, then, behind a confirmed fence and the idle table's release,
/// the scans of the trial's region through the driver. Returns the driver, or the table where it still owns
/// a command, for the caller's proven stop. A trial whose table still owns a command took no scan: the trial
/// holds the step that left it so.
///
/// # Safety
///
/// As for [`watch`].
pub(super) unsafe fn trial<'a, D: Disk>(
    side: &mut Side<'_>,
    disk: D,
    arena: &'a BufferArena<TestPlatform>,
    (number, writes): (u32, usize),
) -> (Release<'a, D>, Trial) {
    let mut trial = Trial::new(number, side.inputs.region_of(number));
    // The sum saturates in 64 bits and is narrowed once, so a count that does not fit fails the trial by value
    // with the driver handed back, whatever the count.
    let depth = (writes as u64).saturating_add(u64::from(side.steps.limits.commands()));
    let Ok(depth) = u16::try_from(depth) else {
        trial.fault = Some("the own key's table would pass a depth of 16 bits".to_owned());
        return (Release::Driver(disk), trial);
    };
    let mut budget = EngineBudget::new(usize::MAX);
    let mut table = match CommandTable::new(disk, arena, depth, &mut budget) {
        Ok(table) => table,
        Err((refusal, disk)) => {
            trial.fault = Some(format!("the own key's table was refused: {refusal:?}"));
            return (Release::Driver(disk), trial);
        }
    };
    let mut writer = side.writer(number, writes);
    let fenced = fenced(side, (&mut table, arena), &mut trial, &mut writer);
    trial.writes = Some(writer);
    let released = match (table.release_idle(), fenced) {
        (Ok(mut disk), Ok(fenced)) => {
            // SAFETY: the caller's contract is this function's; the released table left the driver no command.
            unsafe { watch(side, &mut disk, arena, &mut trial, &fenced) };
            Release::Driver(disk)
        }
        (Ok(disk), Err(fault)) => {
            trial.fault = Some(fault);
            Release::Driver(disk)
        }
        (Err(mut table), fenced) => {
            table.close();
            let owned = || "the own key's table still owns a command".to_owned();
            trial.fault = Some(fenced.err().unwrap_or_else(owned));
            Release::Outstanding(table)
        }
    };
    (released, trial)
}

/// Records a trial of the own key's form and returns its word. A trial of this form counts only behind its
/// scans, and the reading of a trial takes a writer's trial without scans by its writes and its fence alone:
/// so a trial that took no scans and holds no fault is given one here, and reads `failure`.
pub(super) fn recorded(side: &mut Side<'_>, trial: &mut Trial) -> Word {
    if trial.scans.is_none() {
        let unscanned = || "the trial took no scans".to_owned();
        trial.fault.get_or_insert_with(unscanned);
    }
    side.record.trial(trial)
}

/// The trials of the own key's form over `disk`, one behind the other on the one attach, and then the closing
/// scans. Each trial writes, fences and scans, and is recorded at its end; the next takes a new table over
/// the driver the trial before released, behind that trial's window. No trial follows a landing, a failure,
/// a line the record refused, or a table that still owns a command. The closing scans of every trial's region
/// follow where the driver was released and the last trial took its scans. Returns the driver, or the table
/// where it still owns a command, for the caller's proven stop, which is the run's one controller disable.
///
/// # Safety
///
/// As for [`watch`], over every trial and the closing scans: `disk` holds no outstanding command, on an unwind
/// out of this call the caller aborts the process or, for a simulated device alone, never again lets a call of
/// the driver or of a control of that device run a command of it, and it ends the returned driver through a
/// proven stop before the arena unmaps or, for a simulated device, never again calls the driver or a control
/// of it behind a failed read.
pub(super) unsafe fn fencing<'a, D: Disk>(
    side: &mut Side<'_>,
    disk: D,
    arena: &'a BufferArena<TestPlatform>,
    writes: usize,
) -> Release<'a, D> {
    // The driver between trials, each trial's scans for the closing scans, and whether the last trial took scans.
    let (mut held, mut watched, mut holds) = (Release::Driver(disk), Vec::new(), false);
    for number in 0..side.inputs.trials {
        let Release::Driver(disk) = held else {
            unreachable!("a trial starts only over a released driver")
        };
        // SAFETY: the caller's contract is this function's; the driver comes from the caller or from the idle table of the trial before, so it holds no command; a failed scan reads `failure`, which ends the trials.
        let (released, mut tried) = unsafe { trial(side, disk, arena, (number, writes)) };
        held = released;
        let word = recorded(side, &mut tried);
        holds = tried.scans.is_some();
        watched.extend(tried.scans.take().map(|scans| (number, scans)));
        if word.stops() || side.record.refused().is_some() || !matches!(held, Release::Driver(_)) {
            break;
        }
    }
    if let (Release::Driver(disk), true) = (&mut held, holds) {
        // SAFETY: as for the trials; `close` scans nothing once a read of a scan of the case failed.
        unsafe { close(side, disk, arena, &watched) };
    }
    held
}
