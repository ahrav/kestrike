//! The three commands beside an owner that was armed at an instant of the capture pass: `capture` orders the pass and
//! shows its hold, `mutate` lands the pattern's next acts while the pass is held, and `settle` leaves the hold or
//! releases it.
//!
//! Invariants:
//!
//! - HELD-BEFORE-SENT: `mutate` sends its first act, and `settle` releases, only behind a fresh answer of the owner
//!   that states the pass at the armed instant. `mutate` returns 0 only where the owner's record states it there
//!   behind the last act too.
//! - ROW-BEHIND-ACK: each act that the owner acknowledges takes its ledger row behind the acknowledgment. The
//!   invalidation that a held Publish leaves with none takes its row from `settle`, which sends it again.
//! - HOLD-KEPT: the answer to a release replaces the record that shows the hold, so `settle` publishes what that
//!   record states as [`Passed`] ahead of its release.

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::super::cell::binding::Host;
use super::super::cell::channel::{Call, Replied};
use super::super::cell::commands::{self, Var, last_open, own_euid, stated_as, told};
use super::super::cell::exercise::{Exercise, acted, record_name, reserved};
use super::super::cell::inputs::Reader;
use super::super::cell::ledger::{Book, Ledger};
use super::super::cell::measure::{clock_us, inside, tagged};
use super::super::cell::ops::Op;
use super::super::cell::owner::FORM;
use super::super::cell::pattern::{Act, Fate, Pattern};
use super::super::cell::rules::{Opening, unwritten};
use super::super::cell::said::Deferred;
use super::super::cell::state;
use super::super::cell::tools::{Clock, Printed};
use super::commands::usage;
use super::crash::{
    ASK_AGAIN, At, StateDir, Timing, WATCH, answer, answered, asked, failed, sessioned, settled,
    window,
};
use super::instants::{self, Armed, INSTANT, LEAVE, MUTATION, Record, admits, line};
use super::pass::{Order, Passing, Removal, Stage, unshown};

/// The short name of the variable that gives `settle` its form.
pub(super) const PASS: &str = "PASS";
/// Each command reserves 4 state-directory entries: its ask, the record of `settle`, and a staging name for each.
const RESERVE: usize = 4;

/// What `settle` does with the held pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    /// The hold stays as it is.
    Held,
    /// The hold ends, and the pass publishes its checkpoint.
    Published,
}

impl Form {
    /// # Errors
    ///
    /// For an unset variable and for another word than the two, `read` names the variable and the words.
    pub(super) fn read(var: Var<'_>) -> Result<Self, String> {
        match Reader(var).set(PASS)?.as_deref() {
            Some("held") => Ok(Self::Held),
            Some("published") => Ok(Self::Published),
            _ => Err(admits(PASS, "held or published")),
        }
    }
}

/// The record `cell-passed.<ordinal>`, which `settle` publishes ahead of a release: what the owner's record stated of
/// the hold that the release ends, with the session and the count of acknowledged acts of that record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Passed {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    pub(super) session: u64,
    pub(super) acked: u64,
    pub(super) pass: Passing,
}

impl Passed {
    pub(super) const KIND: &'static str = "passed";

    /// # Errors
    ///
    /// For a record that states no pass.
    pub(super) fn of((_, base, ordinal): At<'_>, record: &Record) -> Result<Self, String> {
        Ok(Self {
            form: FORM,
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal,
            session: record.session,
            acked: record.acked,
            pass: record.pass.ok_or("the owner's record states no pass")?,
        })
    }

    pub(super) fn published(&self, dir: &Path) -> Result<(), String> {
        let name = record_name(Self::KIND, self.ordinal);
        state::publish(dir, &name, line(self).as_bytes())
            .map_err(|error| format!("{name}: {:?}", error.kind()))
    }
}

/// The cycle's last start as a command of this module takes it: an accepted open that was armed at `stage` and stands
/// behind no earlier start. `exercise` names the state directory by the hold that the command took of it.
struct Tenure {
    exercise: Exercise,
    _hold: std::fs::File,
    pattern: Pattern,
    stage: Stage,
    ordinal: u64,
    opening: Opening,
    session: u64,
}

impl Tenure {
    /// # Errors
    ///
    /// The refusal of the state directory, of the workload and of a record it reads, and an error for a last start
    /// whose open names no session, that was armed at no instant of the pass or that stands behind an earlier one.
    fn of(exercise: &Exercise, state: StateDir, command: &str) -> Result<Self, String> {
        let hold = state.held(
            &exercise.base.state,
            &[("WORKLOAD", exercise.workload.as_path())],
        )?;
        let mut exercise = exercise.clone();
        exercise.base.state = commands::pinned(&hold);
        let (base, dir) = (&exercise.base, exercise.base.state.as_path());
        reserved(dir, command, RESERVE)?;
        let workload = exercise.snapshot()?;
        let (pattern, _) = exercise.shaped(&workload, None)?;
        let (ordinal, opening) = last_open(&exercise, &workload)?;
        let armed = Armed::read(dir, base, ordinal)?.and_then(|armed| armed.instant.pass());
        let stage = armed.ok_or_else(|| {
            let name = Reader::name(INSTANT);
            format!("{name}: start {ordinal} was armed at no instant of the capture pass")
        })?;
        if let Some((before, _)) = instants::earlier(dir, base, ordinal)? {
            return Err(format!(
                "start {ordinal} stands behind start {before} of the cycle and arms no hold"
            ));
        }
        let session = opening.session;
        let session = session
            .ok_or_else(|| format!("the open record of start {ordinal} names no session"))?;
        Ok(Self {
            _hold: hold,
            pattern,
            stage,
            ordinal,
            opening,
            session,
            exercise,
        })
    }

    fn at(&self) -> At<'_> {
        let base = &self.exercise.base;
        (&base.state, base, self.ordinal)
    }

    /// # Errors
    ///
    /// For a record that does not state the pass at the armed instant.
    fn held(&self, record: Record) -> Result<Record, String> {
        match &record.pass {
            Some(pass) if pass.stands_at(self.stage) => Ok(record),
            pass => Err(unshown(self.ordinal, self.stage, pass.as_ref())),
        }
    }

    fn book(&self) -> Result<(Ledger, Book), String> {
        let book = Book::open(&self.exercise.base.state, &self.exercise.header())?;
        book.ok_or_else(|| "the cycle holds no ledger".to_owned())
    }

    /// Sends the invalidation `act`, which the held Publish keeps the owner from acknowledging, and asks for the
    /// owner's record inside the wait for its reply, until the record states the act taken with its removal inside the
    /// persisted prefix. The wire ends the call by its own wait, or the command's limit does. A removal that the limit
    /// finds taken and not placed is told, and the record stands as it is.
    ///
    /// # Errors
    ///
    /// Where no record states the act taken, and for an acknowledgment, which takes the act's row: none stands taken.
    fn left_taken(
        &self,
        (call, book): (&mut dyn Call, &mut Book),
        act: Act,
        (clock, pause): Timing<'_>,
    ) -> Result<(), String> {
        let (op, key, version) = (act.op, act.key, act.version);
        book.room(op, key, version, self.session)?;
        let limit_us = window(clock, self.exercise.base.limit_s)?;
        let mut shown = Ok(None);
        let reply = call.called(asked(&self.pattern, op, key, version), &mut || {
            shown = self.taken((key, version), (&mut *clock, limit_us), &mut *pause);
        });
        if let Ok(reply) = &reply
            && reply.replied == Replied::Acked
        {
            sessioned(reply, self.session)?;
            book.append(op, key, version, self.session)?;
            return Err(format!(
                "the owner acknowledged the invalidation of key {key} beside the hold: none stands taken"
            ));
        }
        match shown? {
            Some(removal) if removal.persisted => Ok(()),
            Some(_) => {
                told(format_args!(
                    "no record places the removal of key {key} inside the persisted prefix at the limit"
                ));
                Ok(())
            }
            None => Err(format!(
                "no record states the invalidation of key {key} taken: its call ended with {:?}",
                reply.map(|reply| reply.replied)
            )),
        }
    }

    /// The last statement of the invalidation `(key, version)` in the owner's records up to the limit, or the first
    /// that places it inside the persisted prefix.
    fn taken(
        &self,
        act: (u64, u64),
        (clock, limit_us): Clock<'_>,
        pause: &mut dyn FnMut(Duration),
    ) -> Result<Option<Removal>, String> {
        let mut shown = None;
        loop {
            let record = match answer(self.at(), self.session, (&mut *clock, limit_us), pause) {
                Ok(record) => record,
                Err(_) if shown.is_some() => return Ok(shown),
                Err(why) => return Err(why),
            };
            let removal = record.pass.and_then(|pass| pass.removal);
            shown = removal.filter(|removal| (removal.key, removal.version) == act);
            if shown.is_some_and(|removal| removal.persisted) || !inside(clock(), limit_us) {
                return Ok(shown);
            }
            pause(ASK_AGAIN);
        }
    }
}

fn commanded(var: Var<'_>, command: impl FnOnce(&Exercise, Timing<'_>) -> i32) -> i32 {
    match stated_as(var, (0, (own_euid(), &Host::system()))) {
        Ok(exercise) => {
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            command(&exercise, timing)
        }
        Err(why) => usage(&why),
    }
}

pub(super) fn capture_command(var: Var<'_>) -> i32 {
    commanded(var, |exercise, timing| {
        capturing(exercise, StateDir::Of(0), timing, &mut Printed)
    })
}

/// `capturing` orders the one pass of the armed tenure and waits for a record that states it at the armed instant. It
/// prints `HELD` with that record and then `INSTANT` with the instant's word on a line of its own, each flushed, and
/// waits until it is ended or its limit passes. The hold does not rest on the command: it stands until a release or
/// the tenure's end.
///
/// It exits 2 for what [`Tenure::of`] refuses, 1 where the order cannot be published, where no record states the hold
/// inside the limit, as behind a pass that passed the instant by, and where a line cannot be written, and 0 at its
/// limit behind its two lines.
pub(super) fn capturing(
    exercise: &Exercise,
    state: impl Into<StateDir>,
    (clock, pause): Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let tenure = match Tenure::of(exercise, state.into(), "capture") {
        Ok(tenure) => tenure,
        Err(why) => return usage(&why),
    };
    let (dir, base, ordinal) = tenure.at();
    let word = tenure.stage.word();
    let held = window(clock, base.limit_s).and_then(|limit_us| {
        instants::ordering(dir, base, ordinal, Some(Order::Start))?;
        loop {
            let record = Record::read(dir, base, ordinal)?;
            if !inside(clock(), limit_us) {
                return Err(format!(
                    "no record of start {ordinal} states the pass at {word} inside the limit"
                ));
            }
            let own = record.filter(|record| record.session == tenure.session);
            if let Some(Ok(record)) = own.map(|record| tenure.held(record)) {
                return Ok((record, limit_us));
            }
            pause(WATCH);
        }
    });
    let (record, limit_us) = match held {
        Ok(held) => held,
        Err(why) => return failed(&why),
    };
    let lines =
        tagged(out, "HELD", line(&record).trim_end()).and_then(|()| tagged(out, "INSTANT", word));
    if let Err(error) = lines {
        return failed(&format!("standard output: {:?}", error.kind()));
    }
    while inside(clock(), limit_us) {
        pause(WATCH);
    }
    0
}

/// `landing` is what `mutate` sends at `stage` behind `ledger`, in the pattern's order, from the first fill of the last
/// key on. At `walk-done` and `units-verified` it reaches through the first refill and through the first invalidation
/// of a key that takes no refill, whichever comes later; at `publish-submitted`, through the next invalidation.
///
/// # Errors
///
/// For another stage, for a ledger that is not the one that a `fill` under `KESTRIKE_CELL_LEAVE=mutation` leaves under
/// `session`, and for a pattern whose remaining acts hold no such key.
pub(super) fn landing(
    pattern: &Pattern,
    ledger: &Ledger,
    (stage, session): (Stage, u64),
) -> Result<Vec<Act>, String> {
    let gone = |act: &Act| act.op == Op::Invalidate;
    let for_good = |act: &Act| gone(act) && pattern.fate(act.key) == Fate::Invalidated;
    let sent = pattern.keys as usize - 1;
    let left: Vec<Act> = pattern.steps().skip(sent).collect();
    let reach = match stage {
        Stage::WalkDone | Stage::UnitsVerified => {
            let refill = left.iter().skip(1).position(|act| act.op == Op::Fill);
            let refill = refill.map(|behind| behind + 1);
            (refill.zip(left.iter().position(for_good))).map(|(refill, gone)| refill.max(gone))
        }
        Stage::PublishSubmitted => left.iter().position(gone),
        Stage::Idle | Stage::UnitWritten | Stage::PublishCommitted => {
            return Err(format!("mutate lands no act at {}", stage.word()));
        }
    };
    let own = ledger.lines.iter().all(|line| line.session == session);
    if !own || ledger.lines.len() != sent || unwritten(pattern, ledger) != left.first().copied() {
        return Err(format!(
            "the ledger does not end ahead of the fill of the last key, where a fill under {}={MUTATION} ends",
            Reader::name(LEAVE)
        ));
    }
    let reach =
        reach.ok_or("the pattern's remaining acts hold no key of a fate that mutate lands")?;
    Ok(left[..=reach].to_vec())
}

pub(super) fn mutate_command(var: Var<'_>) -> i32 {
    commanded(var, |exercise, timing| {
        mutating(exercise, StateDir::Of(0), commands::remote, timing)
    })
}

/// `mutating` sends the acts that [`landing`] names while the pass is held. Each that the owner acknowledges takes its
/// ledger row, and the command waits until the owner's record counts every act of the tenure as owed. At
/// `publish-submitted` the last act is an invalidation that stays unacknowledged and takes no row
/// ([`Tenure::left_taken`]).
///
/// It exits 2 for what [`Tenure::of`] and [`landing`] refuse, with no act sent. It exits 1 with no act sent where the
/// owner's record does not show the hold or counts other acknowledged acts than the ledger holds rows, and behind an
/// act where one fails, where the acts are not owed inside the limit or where the record that then stands does not
/// show the hold.
pub(super) fn mutating<C: Call>(
    exercise: &Exercise,
    state: impl Into<StateDir>,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (clock, pause): Timing<'_>,
) -> i32 {
    let _said = Deferred::begin();
    let read = Tenure::of(exercise, state.into(), "mutate").and_then(|tenure| {
        let (ledger, book) = tenure.book()?;
        let acts = landing(&tenure.pattern, &ledger, (tenure.stage, tenure.session))?;
        Ok((tenure, ledger.lines.len() as u64, book, acts))
    });
    let (tenure, rows, mut book, mut acts) = match read {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let (at, session) = (tenure.at(), tenure.session);
    let taken = (tenure.stage == Stage::PublishSubmitted)
        .then(|| acts.pop())
        .flatten();
    let landed = || {
        let limit_us = window(clock, tenure.exercise.base.limit_s)?;
        let record = answer(at, session, (&mut *clock, limit_us), &mut *pause)?;
        let acked = tenure.held(record)?.acked;
        if acked != rows {
            return Err(format!(
                "the owner counts {acked} acknowledged acts beside the {rows} rows of the ledger"
            ));
        }
        let mut call = connect(&tenure.exercise, &tenure.pattern, &tenure.opening)?;
        for act in &acts {
            acted(&mut call, &mut book, session, &tenure.pattern, *act)?;
        }
        let acked = rows + acts.len() as u64;
        settled(at, (acked, session), (&mut *clock, &mut *pause))?;
        if let Some(act) = taken {
            let sent: (&mut dyn Call, _) = (&mut call, &mut book);
            tenure.left_taken(sent, act, (&mut *clock, &mut *pause))?;
        }
        let record = Record::read(at.0, at.1, at.2)?;
        let record = record.ok_or("the owner's record left its name")?;
        tenure.held(record)
    };
    match landed() {
        Ok(_) => 0,
        Err(why) => failed(&why),
    }
}

pub(super) fn settle_command(var: Var<'_>) -> i32 {
    match Form::read(var) {
        Ok(form) => commanded(var, |exercise, timing| match form {
            Form::Held => 0,
            Form::Published => settling(exercise, StateDir::Of(0), commands::remote, timing),
        }),
        Err(why) => usage(&why),
    }
}

/// `settling` is `settle` in the form `published`. Behind a fresh answer that states the hold it publishes [`Passed`]
/// from that answer, orders the release and waits for a record that states the ordered pass's checkpoint. Where an
/// invalidation stood taken at the hold it sends that act again, which the lane's page write can then acknowledge,
/// appends its row, and waits until the owner's record counts it as owed.
///
/// It exits 2 for what [`Tenure::of`] refuses and for an absent or a refused ledger, 1 with nothing released where no
/// answer states the hold or [`Passed`] cannot be published, and 1 behind the release where no record states the
/// checkpoint inside the limit or the owner does not acknowledge the act sent again.
pub(super) fn settling<C: Call>(
    exercise: &Exercise,
    state: impl Into<StateDir>,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (clock, pause): Timing<'_>,
) -> i32 {
    let _said = Deferred::begin();
    let read = Tenure::of(exercise, state.into(), "settle").and_then(|tenure| {
        let (ledger, book) = tenure.book()?;
        Ok((tenure, ledger.lines.len() as u64, book))
    });
    let (tenure, rows, mut book) = match read {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let (at, session) = (tenure.at(), tenure.session);
    let (dir, base, ordinal) = at;
    let released = || {
        let limit_us = window(clock, base.limit_s)?;
        let record = answer(at, session, (&mut *clock, limit_us), &mut *pause)?;
        let record = tenure.held(record)?;
        let held = Passed::of(at, &record)?;
        held.published(dir)?;
        let number = instants::ordering(dir, base, ordinal, Some(Order::Release))?;
        let numbered = (number, session);
        let mut record = answered(at, numbered, (&mut *clock, limit_us), &mut *pause)?;
        while record.pass.is_none_or(|pass| pass.published.is_none()) {
            if !inside(clock(), limit_us) {
                return Err(format!(
                    "no record of start {ordinal} states a committed Publish inside the limit"
                ));
            }
            pause(ASK_AGAIN);
            record = answer(at, session, (&mut *clock, limit_us), &mut *pause)?;
        }
        let Some(removal) = held.pass.removal else {
            return Ok(());
        };
        let act = Act {
            op: Op::Invalidate,
            key: removal.key,
            version: removal.version,
        };
        let mut call = connect(&tenure.exercise, &tenure.pattern, &tenure.opening)?;
        acted(&mut call, &mut book, session, &tenure.pattern, act)?;
        settled(at, (rows + 1, session), (&mut *clock, &mut *pause))
    };
    match released() {
        Ok(()) => 0,
        Err(why) => failed(&why),
    }
}
