//! The takeover's commands. Each asks the recording disk of the last start's tenure for one act, waits for the
//! record that answers it and prints that record as its one line.
//!
//! A command exits 2 for a word it cannot take, a state directory it cannot hold and a last start whose records it
//! refuses, and 1 with no line where the state it waits for does not come inside its limit. It exits 1 with its line
//! where a named extent reads back other bytes than its verified block.

use std::io::Write;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::super::super::cell::binding::Host;
use super::super::super::cell::commands::{self, Var, last_open, own_euid, stated_as, told};
use super::super::super::cell::exercise::{Exercise, record_name, reserved};
use super::super::super::cell::inputs::Reader;
use super::super::super::cell::measure::{clock_us, inside, tagged};
use super::super::super::cell::owner::{FORM, Opened};
use super::super::super::cell::state;
use super::super::super::cell::tools::Printed;
use super::super::commands::usage;
use super::super::crash::{ASK_AGAIN, Timing, WATCH, answer, window};
use super::super::instants::{Journal, line, recorded};
use super::fence::Fence;
use super::form::{Form, TAKEOVER};
use super::records::{ASK, Act, Ask, Of, Overwrite, Pending, Readback, Reread};

/// The short name of the variable that states how long `readback` waits behind the overwrite, in milliseconds.
const READBACK: &str = "READBACK_MS";
const DEFAULT_READBACK_MS: u64 = 2_000;

/// A record that answers an ask.
pub(super) trait Answer: Serialize + DeserializeOwned {
    const ACT: Act;
    const TAG: &'static str;

    fn of(&self) -> &Of;

    /// The reads of the named extents that the command's exit follows.
    fn reads(&self) -> impl Iterator<Item = &Reread>;
}

impl Answer for Pending {
    const ACT: Act = Act::Pending;
    const TAG: &'static str = "PENDING";

    fn of(&self) -> &Of {
        &self.of
    }

    fn reads(&self) -> impl Iterator<Item = &Reread> {
        std::iter::empty()
    }
}

impl Answer for Fence {
    const ACT: Act = Act::Fence;
    const TAG: &'static str = "SUCCESSOR";

    fn of(&self) -> &Of {
        &self.of
    }

    fn reads(&self) -> impl Iterator<Item = &Reread> {
        std::iter::empty()
    }
}

impl Answer for Overwrite {
    const ACT: Act = Act::Overwrite;
    const TAG: &'static str = "OVERWRITE";

    fn of(&self) -> &Of {
        &self.of
    }

    fn reads(&self) -> impl Iterator<Item = &Reread> {
        self.extents.iter().map(|extent| &extent.read)
    }
}

impl Answer for Readback {
    const ACT: Act = Act::Readback;
    const TAG: &'static str = "READBACK";

    fn of(&self) -> &Of {
        &self.of
    }

    fn reads(&self) -> impl Iterator<Item = &Reread> {
        self.extents.iter()
    }
}

/// The state-directory entries that one command's ask adds: the two asks, the two records that answer them and a
/// staging name for each.
const RESERVE: usize = 8;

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
        reserved(&exercise.base.state, "the takeover's command", RESERVE).map_err(refused)?;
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
    /// and certified, every acknowledged act lies below that end, and no act is in flight. The owner then writes no
    /// store record until a client asks it for another act.
    fn quiet(&self, (clock, pause): Timing<'_>) -> Result<(), Cut> {
        let base = &self.exercise.base;
        let limit_us = window(clock, base.limit_s).map_err(unmet)?;
        let at = (base.state.as_path(), base, self.ordinal);
        loop {
            let record = answer(at, self.session, (&mut *clock, limit_us), &mut *pause);
            let record = record.map_err(unmet)?;
            let Journal {
                certified,
                persisted,
                head,
            } = record.journal;
            let written = (certified, persisted) == (head, head) && record.owed == record.acked;
            if written && record.in_flight.is_none() {
                return Ok(());
            }
            pause(ASK_AGAIN);
        }
    }

    /// `ask` publishes an ask for the act that `T` answers and waits for the record that answers it.
    fn ask<T: Answer>(&self, (clock, pause): Timing<'_>) -> Result<T, Cut> {
        let base = &self.exercise.base;
        let (dir, ordinal) = (base.state.as_path(), self.ordinal);
        let limit_us = window(clock, base.limit_s).map_err(unmet)?;
        let standing = recorded::<Ask>(dir, ASK, ordinal, base).map_err(unmet)?;
        let number = standing.map_or(0, |ask| ask.of.ask).saturating_add(1);
        let act = T::ACT;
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
            let record = self.stands::<T>()?;
            if !inside(clock(), limit_us) {
                return Err(unmet(format!(
                    "the disk of start {ordinal} stated no {} record for ask {number} inside the limit",
                    act.kind()
                )));
            }
            match record.filter(|record| record.of().ask == number) {
                Some(record) => return Ok(record),
                None => pause(WATCH),
            }
        }
    }

    /// The record of the last start that answers `T`'s act, where it is of this tenure's session.
    fn stands<T: Answer>(&self) -> Result<Option<T>, Cut> {
        let base = &self.exercise.base;
        let record = recorded::<T>(&base.state, T::ACT.kind(), self.ordinal, base);
        let record = record.map_err(unmet)?;
        Ok(record.filter(|record| record.of().session == self.session))
    }
}

fn cut((exit, why): Cut) -> i32 {
    if exit == 2 {
        return usage(&why);
    }
    told(format_args!("{why}"));
    exit
}

/// Whether each read of a named extent that the record states is equal to the extent's verified block.
pub(super) fn exact(record: &impl Answer) -> bool {
    record.reads().all(|read| read.equal)
}

/// `answered` prints the record a command asked for as its one line. Its exit is 1 with the line where a read of a
/// named extent is not equal to its verified block.
fn answered<T: Answer>(asked: Result<T, Cut>, out: &mut impl Write) -> i32 {
    let printed = asked.and_then(|record| {
        let printed = tagged(out, T::TAG, line(&record).trim_end());
        let printed = printed.map(|()| i32::from(!exact(&record)));
        printed.map_err(|error| unmet(format!("standard output: {:?}", error.kind())))
    });
    printed.unwrap_or_else(cut)
}

pub(super) fn pending(
    exercise: &Exercise,
    owner: u32,
    (clock, pause): Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let asked = Asked::of(exercise, owner).and_then(|asked| {
        asked.quiet((&mut *clock, &mut *pause))?;
        asked.ask::<Pending>((clock, pause))
    });
    answered(asked, out)
}

/// `successor` asks for the fence of a restart that the cycle made, and is no result unless that restart preempted
/// its own registration ([`Fence::preempted`]).
pub(super) fn successor(
    exercise: &Exercise,
    owner: u32,
    timing: Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let asked = Asked::of(exercise, owner).and_then(|asked| {
        let fence = asked.ask::<Fence>(timing)?;
        fence.preempted().map_err(unmet)?;
        Ok(fence)
    });
    answered(asked, out)
}

pub(super) fn overwrite(
    exercise: &Exercise,
    owner: u32,
    timing: Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let asked = Asked::of(exercise, owner).and_then(|asked| asked.ask::<Overwrite>(timing));
    answered(asked, out)
}

/// `readback` asks for its reads once `wait_us` have passed behind the overwrite of the tenure that serves.
pub(super) fn readback(
    exercise: &Exercise,
    owner: u32,
    wait_us: u64,
    (clock, pause): Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let asked = Asked::of(exercise, owner).and_then(|asked| {
        let none = || unmet(format!("start {} overwrote no named extent", asked.ordinal));
        let overwrite = asked.stands::<Overwrite>()?.ok_or_else(none)?;
        let due = overwrite.at_us.saturating_add(wait_us);
        loop {
            let now = clock().ok_or_else(|| unmet("the clock".to_owned()))?;
            match due.saturating_sub(now) {
                0 => break,
                left => pause(Duration::from_micros(left)),
            }
        }
        asked.ask::<Readback>((clock, pause))
    });
    answered(asked, out)
}

/// `stated` reads the exercise of a takeover's command, which takes the form of its cycle.
fn stated(var: Var<'_>) -> Result<Exercise, String> {
    let exercise = stated_as(var, (0, (own_euid(), &Host::system())))?;
    let name = Reader::name(TAKEOVER);
    let unset = || format!("{name} is not set: a takeover's command takes the form of its cycle");
    Form::read(var)?.map(|_| exercise).ok_or_else(unset)
}

/// `waited` reads how long a readback waits, in microseconds. An unset and an empty variable give the default.
///
/// # Errors
///
/// The variable with its value, for one that is no whole number of milliseconds below the command's limit.
pub(super) fn waited(var: Var<'_>, limit_s: u64) -> Result<u64, String> {
    let reader = Reader(var);
    let ms = match reader.set(READBACK)?.filter(|text| !text.is_empty()) {
        Some(_) => reader.number(READBACK)?,
        None => DEFAULT_READBACK_MS,
    };
    let limit_us = limit_s.saturating_mul(1_000_000);
    let wait_us = ms.checked_mul(1_000).filter(|wait| *wait < limit_us);
    let rule = format!("a wait below the command's limit of {limit_s} s, in milliseconds");
    wait_us.ok_or_else(|| Reader::refused(READBACK, &ms.to_string(), &rule))
}

fn run(
    var: Var<'_>,
    command: impl FnOnce(&Exercise, Timing<'_>, &mut Printed) -> Result<i32, String>,
) -> i32 {
    let timing: Timing<'_> = (&mut clock_us, &mut |pause| std::thread::sleep(pause));
    let ran = stated(var).and_then(|exercise| command(&exercise, timing, &mut Printed));
    ran.unwrap_or_else(|why| usage(&why))
}

pub(crate) fn pending_command(var: Var<'_>) -> i32 {
    run(var, |exercise, timing, out| {
        Ok(pending(exercise, 0, timing, out))
    })
}

pub(crate) fn successor_command(var: Var<'_>) -> i32 {
    run(var, |exercise, timing, out| {
        Form::read(var).and_then(own)?;
        Ok(successor(exercise, 0, timing, out))
    })
}

/// `own` refuses a form whose successor runs on the second host.
///
/// # Errors
///
/// The variable with the form.
pub(crate) fn own(form: Option<Form>) -> Result<(), String> {
    let rule = "its successor runs on the second host, whose cycle this command does not judge";
    match form {
        None | Some(Form::Own) => Ok(()),
        Some(form) => Err(Reader::refused(TAKEOVER, form.word(), rule)),
    }
}

pub(crate) fn overwrite_command(var: Var<'_>) -> i32 {
    run(var, |exercise, timing, out| {
        Ok(overwrite(exercise, 0, timing, out))
    })
}

pub(crate) fn readback_command(var: Var<'_>) -> i32 {
    run(var, |exercise, timing, out| {
        let wait_us = waited(var, exercise.base.limit_s)?;
        Ok(readback(exercise, 0, wait_us, timing, out))
    })
}
