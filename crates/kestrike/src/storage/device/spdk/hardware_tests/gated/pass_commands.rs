//! The three commands of a cycle whose first tenure holds its capture pass. `capture` orders the pass and relays its
//! hold, `mutate` sends the pattern's next acts while the pass is held, and `settle` leaves the hold or releases it,
//! by the form of the cycle.
//!
//! Invariants:
//!
//! - ORDER-NAMES-ITS-LAUNCH: a command takes the launch and the session of the last start from one read of that start's
//!   open record ahead of its order, and the order names the launch. The owner lets an order of another launch have no
//!   effect.
//! - ACTS-AT-A-HOLD: `mutate` sends no act and `settle` no release where the owner's record does not show the pass at
//!   the armed instant.
//! - ROW-BEHIND-ACK: a ledger row stands behind the owner's acknowledgment alone, so the invalidation that `mutate`
//!   leaves taken at `publish-submitted` has none until `settle` sends it again.
//! - ONE-LIMIT: one limit, read as the command begins its work with the owner, bounds each of its waits for a record.
//!   The connection bounds an act's wait for its reply.

use std::io::Write;
use std::os::unix::fs::MetadataExt;

use serde_json::Value;

use super::super::cell::binding::Host;
use super::super::cell::channel::{Call, Replied};
use super::super::cell::commands::{self, Var, last_open, own_euid, stated_as};
use super::super::cell::exercise::{Exercise, acted, opening as opened, record_name, reserved};
use super::super::cell::inputs::{Launch, Reader};
use super::super::cell::ledger::{Book, Ledger};
use super::super::cell::measure::{clock_us, inside, tagged};
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Act, Fate, Pattern};
use super::super::cell::rules::{Opening, unwritten};
use super::super::cell::tools::Printed;
use super::commands::usage;
use super::crash::{
    At, StateDir, Timing, WATCH, answered, asked_until, failed, settled_by, unarmed_behind, window,
};
use super::instants::{self, Armed, Given, INSTANT, LEAVE, MUTATION, Record, admits, ordering};
use super::late_completion::SETTLE;
use super::pass::{Order, Stage};
use super::pass_rules::{unanswered, unshown};

/// Each command reserves 4 state-directory entries: its ask, the owner's answer and a staging name for each.
const RESERVE: usize = 4;

/// A command's exit above 0 and its reason: 2 for what it refuses ahead of its first act, and 1 for what it met.
type Refusal = (i32, String);

fn refused(why: String) -> Refusal {
    (2, why)
}

fn met(why: String) -> Refusal {
    (1, why)
}

fn exited(ran: Result<(), Refusal>) -> i32 {
    match ran {
        Ok(()) => 0,
        Err((2, why)) => usage(&why),
        Err((_, why)) => failed(&why),
    }
}

/// The form of a cycle whose pass is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    /// The kill lands at the hold.
    Held,
    /// The hold is released and the Publish commits.
    Published,
}

impl Form {
    /// Reads the form's word from the variable that [`SETTLE`] names.
    ///
    /// # Errors
    ///
    /// The variable's name, where it is unset or holds another word than the two.
    pub(super) fn read(var: Var<'_>) -> Result<Self, String> {
        match Reader(var).text(SETTLE)?.as_str() {
            "held" => Ok(Self::Held),
            "published" => Ok(Self::Published),
            _ => Err(admits(SETTLE, "held or published")),
        }
    }
}

/// The last start of a cycle, which is armed at `stage` and stands behind no earlier accepted open. The state path of
/// `exercise` names the held directory, and its base states the start's launch.
struct Holding {
    exercise: Exercise,
    _hold: std::fs::File,
    pattern: Pattern,
    opening: Opening,
    last: u64,
    session: u64,
    stage: Stage,
}

impl Holding {
    /// # Errors
    ///
    /// 2 for a state directory that cannot be held and a refused input or record, for a last start that was armed at
    /// no instant of the pass and for one that arms no hold; 1 for a last start whose open was refused.
    fn of(exercise: &Exercise, state: StateDir, command: &str) -> Result<Self, Refusal> {
        let input = [("WORKLOAD", exercise.workload.as_path())];
        let hold = (state.held(&exercise.base.state, &input)).map_err(refused)?;
        let mut exercise = exercise.clone();
        exercise.base.state = commands::pinned(&hold);
        let (base, dir) = (&exercise.base, exercise.base.state.as_path());
        let read = reserved(dir, command, RESERVE).and_then(|()| {
            let workload = exercise.snapshot()?;
            let (pattern, _) = exercise.shaped(&workload, None)?;
            let (last, opening) = last_open(&exercise, &workload)?;
            let armed = Armed::read(dir, base, last)?;
            let stage = armed.as_ref().and_then(|armed| armed.instant.pass());
            let Some(stage) = stage else {
                let of = format!("an instant of the capture pass alone beside {command}");
                return Err(admits(INSTANT, &of));
            };
            if instants::earlier(dir, base, last)?.is_some() {
                return Err(unarmed_behind(&Given::default(), armed.as_ref(), last));
            }
            let (opened, line) = opened(dir, last, base)?
                .filter(|(opened, _)| opened.session == opening.session)
                .ok_or_else(|| format!("{} changed as it was read", record_name("open", last)))?;
            let open: Value = serde_json::from_str(&line).map_err(|error| error.to_string())?;
            let held = hold.metadata();
            let held = held.map_err(|error| format!("the state directory: {:?}", error.kind()))?;
            let launch = open["launch"].as_str().map(|id| Launch {
                id: id.to_owned(),
                state: (held.dev(), held.ino()),
            });
            Ok((pattern, (last, opening), stage, (opened.session, launch)))
        });
        let (pattern, (last, opening), stage, (session, launch)) = read.map_err(refused)?;
        let session = session.filter(|_| opening.open != Opened::Refused);
        let session = session.ok_or_else(|| met("the last start's open was refused".to_owned()))?;
        exercise.base.launch = launch;
        Ok(Self {
            exercise,
            _hold: hold,
            pattern,
            opening,
            last,
            session,
            stage,
        })
    }

    fn at(&self) -> At<'_> {
        let base = &self.exercise.base;
        (&base.state, base, self.last)
    }

    /// The owner's record as it stands, where it stands under the session of the start's open.
    fn record(&self) -> Result<Option<Record>, String> {
        let (dir, base, last) = self.at();
        let own = |record: &Record| record.session == self.session;
        Ok(Record::read(dir, base, last)?.filter(own))
    }

    /// Requires the record to show the pass at the armed instant.
    fn stands(&self) -> Result<(), String> {
        let last = self.last;
        let record = self.record()?;
        let record = record.ok_or_else(|| format!("the owner of start {last} left no record"))?;
        unshown(last, self.stage, &record).map_or(Ok(()), Err)
    }

    fn book(&self) -> Result<(Ledger, Book), String> {
        let base = &self.exercise.base;
        let held = Book::open(&base.state, &self.exercise.header())?;
        held.ok_or_else(|| "the cycle holds no ledger".to_owned())
    }
}

fn commanded(var: Var<'_>, run: impl FnOnce(&Exercise, Timing<'_>) -> i32) -> i32 {
    match stated_as(var, (0, (own_euid(), &Host::system()))) {
        Ok(exercise) => run(
            &exercise,
            (&mut clock_us, &mut |pace| std::thread::sleep(pace)),
        ),
        Err(why) => usage(&why),
    }
}

pub(super) fn capture_command(var: Var<'_>) -> i32 {
    commanded(var, |exercise, timing| {
        capturing(exercise, StateDir::Of(0), timing, &mut Printed)
    })
}

pub(super) fn mutate_command(var: Var<'_>) -> i32 {
    commanded(var, |exercise, timing| {
        let state = StateDir::Of(0);
        mutating(exercise, state, commands::remote, timing, &mut Printed)
    })
}

/// The form `held` does nothing: it reads its word and no other variable.
pub(super) fn settle_command(var: Var<'_>) -> i32 {
    match Form::read(var) {
        Ok(Form::Held) => 0,
        Ok(Form::Published) => commanded(var, |exercise, timing| {
            settling(exercise, StateDir::Of(0), commands::remote, timing)
        }),
        Err(why) => usage(&why),
    }
}

/// `capturing` runs `capture`: it orders the armed tenure's one pass, waits for the record of its hold, prints `HELD`
/// with that record and then `INSTANT` with the stage's word on a line of its own, and waits on until its limit passes
/// or it is ended.
///
/// It exits 2 as [`Holding::of`] refuses, 1 where the order cannot be published, where a hold stands ahead of it, where
/// the owner's record is refused or states a hold at another word than the armed one, where no record of the hold stands
/// inside the limit and where a line cannot be written, and 0 at its limit behind
/// the two lines. A pass that passes its instant by, as one of a single unit does at `unit-written`, leaves no such
/// record.
pub(super) fn capturing(
    exercise: &Exercise,
    state: impl Into<StateDir>,
    (clock, pause): Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let held = match Holding::of(exercise, state.into(), "capture") {
        Ok(held) => held,
        Err(refusal) => return exited(Err(refusal)),
    };
    let ((dir, base, last), word) = (held.at(), held.stage.word());
    let relayed = window(clock, base.limit_s).and_then(|limit_us| {
        let holds = |record: &Record| record.ask.is_none();
        // A tenure has one hold, so one that stands ahead of the order is none of its effects.
        if held.record()?.is_some_and(|record| holds(&record)) {
            return Err(format!(
                "the owner of start {last} stated a hold ahead of the order"
            ));
        }
        ordering(dir, base, last, Some(Order::Start))?;
        let record = loop {
            let hold = held.record()?.filter(holds);
            if !inside(clock(), limit_us) {
                return Err(format!(
                    "the owner of start {last} stated no hold at {word} inside the limit"
                ));
            }
            match hold {
                Some(hold) if hold.instant == word => break hold,
                Some(hold) => {
                    return Err(format!(
                        "the owner of start {last} stated a hold at {}, and the start was armed with {word}",
                        hold.instant
                    ));
                }
                None => pause(WATCH),
            }
        };
        tagged(out, "HELD", instants::line(&record).trim_end())
            .and_then(|()| tagged(out, "INSTANT", word))
            .map_err(|error| format!("standard output: {:?}", error.kind()))?;
        while inside(clock(), limit_us) {
            pause(WATCH);
        }
        Ok(())
    });
    exited(relayed.map_err(met))
}

/// The acts that `mutate` sends at `stage` behind `ledger`, which holds the rows that a fill leaves under the leave
/// word: the pattern's acts under `session` up to the fill of the last key. That fill is the first act. At
/// `publish-submitted` the next one, an invalidation, follows it. At `walk-done` and `units-verified` the pattern's acts
/// follow through the first refill and the first invalidation of a key that takes no refill, whichever comes later.
///
/// # Errors
///
/// For other rows, for another stage and where the pattern holds none of the acts a stage asks for.
pub(super) fn mutation(
    pattern: &Pattern,
    (ledger, session): (&Ledger, u64),
    stage: Stage,
) -> Result<Vec<Act>, String> {
    let mut acts: Vec<Act> = pattern.steps().skip(ledger.lines.len()).collect();
    let last_key = |act: &&Act| (act.op, act.key + 1) == (Op::Fill, pattern.keys);
    let left = acts.first().filter(last_key).copied();
    let own = ledger.lines.iter().all(|line| line.session == session);
    if left.is_none() || unwritten(pattern, ledger) != left || !own {
        return Err(format!(
            "the ledger's rows are not those that a fill leaves under {}={MUTATION}",
            Reader::name(LEAVE)
        ));
    }
    let behind = &acts[1..];
    let through = match stage {
        Stage::PublishSubmitted => (behind.first()).and(Some(0)),
        Stage::WalkDone | Stage::UnitsVerified => {
            let refill = behind.iter().position(|act| act.op == Op::Fill);
            let gone = |act: &Act| pattern.fate(act.key) == Fate::Invalidated;
            refill
                .zip(behind.iter().position(gone))
                .map(|(refill, gone)| refill.max(gone))
        }
        Stage::Idle | Stage::UnitWritten | Stage::PublishCommitted => {
            let word = stage.word();
            return Err(admits(INSTANT, &format!("no act of mutate at {word}")));
        }
    };
    let through = through.ok_or("the pattern's remaining acts lack a fate that mutate sends")?;
    acts.truncate(through + 2);
    Ok(acts)
}

/// `mutating` runs `mutate`: it sends the acts of [`mutation`] while the pass is held, each acknowledged and with its
/// ledger row, and returns once the owner's record counts every acknowledged act as owed, so the journal record of
/// each fill lies inside the persisted prefix. At `publish-submitted` it sends the invalidation behind that record and
/// asks on until the record shows it taken with its removal persisted, or until its limit. The lane is held, so the
/// owner acknowledges none that needs a coverage page, and the wire's own end of the flight takes no row. It prints
/// `MUTATED` with the last record.
///
/// It exits 2 ahead of its first act as [`Holding::of`] and [`mutation`] refuse and for a ledger that cannot be
/// opened. It exits 1 where the record does not show the pass at the armed instant, where an act is not acknowledged
/// or its row cannot be written, where the acts are not owed at the limit, where an ask fails or none is answered inside
/// the limit, where the last record that it read inside the limit does not show the invalidation taken, where the owner
/// acknowledges that invalidation, and where the line cannot be written. Where that record shows it taken and not
/// persisted at the limit, the command prints the record and exits 0.
pub(super) fn mutating<C: Call>(
    exercise: &Exercise,
    state: impl Into<StateDir>,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    timing: Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    exited(mutated(exercise, state.into(), connect, timing, out))
}

fn mutated<C: Call>(
    exercise: &Exercise,
    state: StateDir,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (clock, pause): Timing<'_>,
    out: &mut impl Write,
) -> Result<(), Refusal> {
    let held = Holding::of(exercise, state, "mutate")?;
    let (at, session, pattern) = (held.at(), held.session, &held.pattern);
    let (ledger, mut book) = held.book().map_err(refused)?;
    let mut acts = mutation(pattern, (&ledger, session), held.stage).map_err(refused)?;
    let taken = match held.stage {
        Stage::PublishSubmitted => acts.pop(),
        _ => None,
    };
    held.stands().map_err(met)?;
    let limit_us = window(clock, at.1.limit_s).map_err(met)?;
    let mut call = connect(&held.exercise, pattern, &held.opening).map_err(met)?;
    for act in &acts {
        acted(&mut call, &mut book, session, pattern, *act).map_err(met)?;
    }
    let rows = (ledger.lines.len() + acts.len()) as u64;
    let timing: Timing<'_> = (&mut *clock, &mut *pause);
    let mut record = settled_by(at, (rows, session), limit_us, timing).map_err(met)?;
    if let Some(act) = taken {
        let shows = |record: &Record| {
            let removal = record.pass.and_then(|pass| pass.removal);
            removal.filter(|removal| (removal.key, removal.version) == (act.key, act.version))
        };
        let request = Request {
            op: act.op,
            key: act.key,
            version: act.version,
            class: pattern.class(act.key),
        };
        let mut asked = None;
        let reply = call.called(request, &mut || {
            let persisted = |record: &Record| shows(record).is_some_and(|gone| gone.persisted);
            let timing: Timing<'_> = (&mut *clock, &mut *pause);
            asked = Some(asked_until(at, session, limit_us, timing, &persisted));
        });
        let (stood, _) = match asked {
            Some(asked) => asked.map_err(met)?,
            None => return Err(met(reply.err().unwrap_or_default())),
        };
        let (key, last) = (act.key, held.last);
        if reply.is_ok_and(|reply| reply.replied == Replied::Acked) {
            return Err(met(format!(
                "the owner acknowledged the invalidation of key {key}, which the held lane was to leave taken"
            )));
        }
        if shows(&stood).is_none() {
            return Err(met(format!(
                "the record of start {last} shows no invalidation of key {key} taken"
            )));
        }
        record = stood;
    }
    tagged(out, "MUTATED", instants::line(&record).trim_end())
        .map_err(|error| met(format!("standard output: {:?}", error.kind())))
}

/// `settling` runs `settle` in the form `published`: it releases the hold, waits until the owner's record shows the
/// pass ended with its Publish committed, and, where that record shows an invalidation taken that has no ledger row,
/// sends it again and appends its row behind the acknowledgment.
///
/// It exits 2 as [`Holding::of`] refuses and for a ledger that cannot be opened. It exits 1 where the record does not
/// show the pass at the armed instant, where the release is not answered, where the record shows the pass ended with no
/// Publish or no end of it at the limit, and where the invalidation is not acknowledged or its row cannot be written.
pub(super) fn settling<C: Call>(
    exercise: &Exercise,
    state: impl Into<StateDir>,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    timing: Timing<'_>,
) -> i32 {
    exited(settled(exercise, state.into(), connect, timing))
}

fn settled<C: Call>(
    exercise: &Exercise,
    state: StateDir,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (clock, pause): Timing<'_>,
) -> Result<(), Refusal> {
    let held = Holding::of(exercise, state, "settle")?;
    let (at, session, last) = (held.at(), held.session, held.last);
    let (ledger, mut book) = held.book().map_err(refused)?;
    held.stands().map_err(met)?;
    let limit_us = window(clock, at.1.limit_s).map_err(met)?;
    let release = ordering(at.0, at.1, last, Some(Order::Release)).map_err(met)?;
    answered(at, (release, session), (&mut *clock, limit_us), &mut *pause).map_err(met)?;
    let stage = |record: &Record| record.pass.and_then(|pass| pass.stage);
    let ended = |record: &Record| stage(record) == Some(Stage::Idle);
    let (record, over) = asked_until(at, session, limit_us, (clock, pause), &ended).map_err(met)?;
    let published = record.pass.and_then(|pass| pass.published);
    if !over || published.is_none() {
        let how = match over {
            true => "the released pass ended with no Publish",
            false => "no end of the released pass inside the limit",
        };
        return Err(met(format!("the record of start {last} shows {how}")));
    }
    let Some(removal) = unanswered(Some(&record), &ledger) else {
        return Ok(());
    };
    let act = Act {
        op: Op::Invalidate,
        key: removal.key,
        version: removal.version,
    };
    let mut call = connect(&held.exercise, &held.pattern, &held.opening).map_err(met)?;
    acted(&mut call, &mut book, session, &held.pattern, act).map_err(met)
}
