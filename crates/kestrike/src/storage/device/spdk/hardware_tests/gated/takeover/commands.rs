//! The takeover's commands. Each asks the recording disk of the last start's tenure for one act, waits for the
//! record that answers it and prints that record as its one line.
//!
//! A command exits 2 for a word it cannot take and a state directory it cannot hold, 1 with no line where the state
//! it waits for does not come inside its limit, and 1 with its line where a named extent reads back other bytes than
//! its verified block.

use std::io::Write;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::super::super::cell::binding::Host;
use super::super::super::cell::commands::{self, Var, last_open, own_euid, stated_as, told};
use super::super::super::cell::exercise::{Exercise, record_name};
use super::super::super::cell::inputs::Reader;
use super::super::super::cell::measure::{clock_us, inside, tagged};
use super::super::super::cell::owner::{FORM, Opened};
use super::super::super::cell::state;
use super::super::super::cell::tools::Printed;
use super::super::commands::usage;
use super::super::crash::{ASK_AGAIN, Timing, WATCH, answer, window};
use super::super::instants::{Journal, line, recorded};
use super::form::{Form, TAKEOVER};
use super::records::{ASK, Act, Ask, Of, Overwrite, Pending, Readback};

/// The short name of the variable that states how long `readback` waits behind the overwrite, in milliseconds, and
/// the wait where it is unset.
const READBACK: &str = "READBACK_MS";
const DEFAULT_READBACK_MS: u64 = 2_000;

/// A record that answers an ask.
trait Answer: Serialize + DeserializeOwned {
    fn of(&self) -> &Of;
}

impl Answer for Pending {
    fn of(&self) -> &Of {
        &self.of
    }
}

impl Answer for Overwrite {
    fn of(&self) -> &Of {
        &self.of
    }
}

impl Answer for Readback {
    fn of(&self) -> &Of {
        &self.of
    }
}

/// How a command ends short of its line: the exit and the reason.
type Cut = (i32, String);

fn unmet(why: String) -> Cut {
    (1, why)
}

/// The start a command asks: the cycle's exercise over the held state directory, and the last start with the session
/// it opened under.
struct Asked {
    exercise: Exercise,
    _held: std::fs::File,
    ordinal: u64,
    session: u64,
}

impl Asked {
    fn of(exercise: &Exercise, owner: u32) -> Result<Self, Cut> {
        let refused = |why: String| (2, why);
        let held = commands::state_held(&exercise.base.state, owner).map_err(refused)?;
        let mut exercise = exercise.clone();
        exercise.base.state = commands::pinned(&held);
        let workload = exercise.snapshot().map_err(refused)?;
        let (ordinal, open) = last_open(&exercise, &workload).map_err(refused)?;
        let accepted = open.session.filter(|_| open.open != Opened::Refused);
        let session =
            accepted.ok_or_else(|| unmet(format!("the open of start {ordinal} was refused")))?;
        Ok(Self {
            exercise,
            _held: held,
            ordinal,
            session,
        })
    }

    /// `quiet` waits until the owner's record shows its journal idle: every block that the journal holds is written
    /// and certified, and every acknowledged act lies below that end. The former then has no store record to write
    /// until a client asks it for another act.
    fn quiet(&self, (clock, pause): Timing<'_>) -> Result<(), Cut> {
        let base = &self.exercise.base;
        let limit_us = window(clock, base.limit_s).map_err(unmet)?;
        let at = (base.state.as_path(), base, self.ordinal);
        loop {
            let record =
                answer(at, self.session, (&mut *clock, limit_us), &mut *pause).map_err(unmet)?;
            let Journal {
                certified,
                persisted,
                head,
            } = record.journal;
            let idle = (certified, persisted) == (head, head) && record.owed == record.acked;
            if idle && record.in_flight.is_none() {
                return Ok(());
            }
            pause(ASK_AGAIN);
        }
    }

    /// `ask` publishes an ask for `act` and waits for the record that answers it.
    fn ask<T: Answer>(&self, act: Act, (clock, pause): Timing<'_>) -> Result<T, Cut> {
        let base = &self.exercise.base;
        let (dir, ordinal) = (base.state.as_path(), self.ordinal);
        let limit_us = window(clock, base.limit_s).map_err(unmet)?;
        let standing = recorded::<Ask>(dir, ASK, ordinal, base).map_err(unmet)?;
        let number = standing.map_or(0, |ask| ask.of.ask).saturating_add(1);
        let of = Of {
            form: FORM,
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal,
            session: self.session,
            ask: number,
        };
        let name = record_name(ASK, ordinal);
        state::publish(dir, &name, line(&Ask { of, act }).as_bytes())
            .map_err(|error| unmet(format!("{name}: {:?}", error.kind())))?;
        loop {
            let record = self.stands::<T>(act)?;
            if !inside(clock(), limit_us) {
                let kind = act.kind();
                return Err(unmet(format!(
                    "the disk of start {ordinal} stated no {kind} record for ask {number} inside the limit"
                )));
            }
            match record.filter(|record| record.of().ask == number) {
                Some(record) => return Ok(record),
                None => pause(WATCH),
            }
        }
    }

    /// The record of `act` that stands, where it is of this tenure's session.
    fn stands<T: Answer>(&self, act: Act) -> Result<Option<T>, Cut> {
        let base = &self.exercise.base;
        let record = recorded::<T>(&base.state, act.kind(), self.ordinal, base).map_err(unmet)?;
        Ok(record.filter(|record| record.of().session == self.session))
    }
}

/// `printed` writes the line of a record whose bytes hold where `exact`, and is the command's exit.
fn printed(out: &mut impl Write, tag: &str, record: &impl Serialize, exact: bool) -> i32 {
    match tagged(out, tag, line(record).trim_end()) {
        Ok(()) if exact => 0,
        Ok(()) => 1,
        Err(error) => {
            told(format_args!("standard output: {:?}", error.kind()));
            1
        }
    }
}

fn cut((exit, why): Cut) -> i32 {
    if exit == 2 {
        return usage(&why);
    }
    told(format_args!("{why}"));
    exit
}

pub(super) fn pending(
    exercise: &Exercise,
    owner: u32,
    (clock, pause): Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let asked = Asked::of(exercise, owner).and_then(|asked| {
        asked.quiet((&mut *clock, &mut *pause))?;
        asked.ask::<Pending>(Act::Pending, (clock, pause))
    });
    asked.map_or_else(cut, |record| printed(out, "PENDING", &record, true))
}

pub(super) fn overwrite(
    exercise: &Exercise,
    owner: u32,
    timing: Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let asked = Asked::of(exercise, owner);
    let asked = asked.and_then(|asked| asked.ask::<Overwrite>(Act::Overwrite, timing));
    asked.map_or_else(cut, |record| {
        let exact = record.extents.iter().all(|extent| extent.equal);
        printed(out, "OVERWRITE", &record, exact)
    })
}

pub(super) fn readback(
    exercise: &Exercise,
    owner: u32,
    wait_us: u64,
    (clock, pause): Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let asked = Asked::of(exercise, owner).and_then(|asked| {
        let overwrite = asked
            .stands::<Overwrite>(Act::Overwrite)?
            .ok_or_else(|| unmet(format!("start {} overwrote no named extent", asked.ordinal)))?;
        let due = overwrite.at_us.saturating_add(wait_us);
        while let Some(left) = left(clock, due)? {
            pause(left);
        }
        asked.ask::<Readback>(Act::Readback, (clock, pause))
    });
    asked.map_or_else(cut, |record| {
        let exact = record.extents.iter().all(|extent| extent.equal);
        printed(out, "READBACK", &record, exact)
    })
}

fn left(clock: &mut dyn FnMut() -> Option<u64>, due: u64) -> Result<Option<Duration>, Cut> {
    let now = clock().ok_or_else(|| unmet("the clock".to_owned()))?;
    let left = due.checked_sub(now).filter(|left| *left > 0);
    Ok(left.map(Duration::from_micros))
}

pub(super) fn waited(var: Var<'_>, limit_s: u64) -> Result<u64, String> {
    let set = Reader(var).set(READBACK)?.filter(|text| !text.is_empty());
    let Some(text) = set else {
        return Ok(DEFAULT_READBACK_MS * 1_000);
    };
    let ms = Reader(&|_| Some(text.clone().into())).number(READBACK)?;
    let wait_us = ms.checked_mul(1_000);
    let limit_us = limit_s.saturating_mul(1_000_000);
    let rule = format!("a wait below the command's limit of {limit_s} s, in milliseconds");
    (wait_us.filter(|wait| *wait < limit_us)).ok_or_else(|| Reader::refused(READBACK, &text, &rule))
}

fn stated(var: Var<'_>) -> Result<Exercise, String> {
    let exercise = stated_as(var, (0, (own_euid(), &Host::system())))?;
    let form = Form::read(var)?;
    let name = Reader::name(TAKEOVER);
    form.map(|_| exercise).ok_or_else(|| {
        format!("{name} is not set: a takeover's command takes the form of its cycle")
    })
}

type Command = fn(&Exercise, u32, Timing<'_>, &mut Printed) -> i32;

fn run(var: Var<'_>, command: Command) -> i32 {
    match stated(var) {
        Ok(exercise) => {
            let timing: Timing<'_> = (&mut clock_us, &mut |pause| std::thread::sleep(pause));
            command(&exercise, 0, timing, &mut Printed)
        }
        Err(why) => usage(&why),
    }
}

pub(crate) fn pending_command(var: Var<'_>) -> i32 {
    run(var, pending)
}

pub(crate) fn overwrite_command(var: Var<'_>) -> i32 {
    run(var, overwrite)
}

pub(crate) fn readback_command(var: Var<'_>) -> i32 {
    let read = stated(var).and_then(|exercise| {
        let wait_us = waited(var, exercise.base.limit_s)?;
        Ok((exercise, wait_us))
    });
    match read {
        Ok((exercise, wait_us)) => {
            let timing: Timing<'_> = (&mut clock_us, &mut |pause| std::thread::sleep(pause));
            readback(&exercise, 0, wait_us, timing, &mut Printed)
        }
        Err(why) => usage(&why),
    }
}
