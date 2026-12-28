//! The takeover's commands. Each asks the recording disk of the last start's tenure for one act, waits for the
//! record that answers it and prints that record as its one line.
//!
//! A command exits 2 for a word it cannot take, a word that is not the form of the cycle's last start, a state
//! directory it cannot hold and a last start whose records it refuses, and 1 with no line at once behind a refused open
//! and where the state it waits for does not come inside its limit, which bounds each of its waits by itself. It exits
//! 1 with its line where a named extent is not equal to its verified block, by a failed command or by another byte.

use std::io::Write;
use std::time::Duration;

use super::super::super::cell::binding::Host;
use super::super::super::cell::commands::{self, Var, last_open, own_euid, stated_as, told};
use super::super::super::cell::exercise::{Exercise, last_start, record_name, reserved};
use super::super::super::cell::inputs::{Base, Reader};
use super::super::super::cell::measure::{clock_us, inside, tagged};
use super::super::super::cell::owner::{FORM, Opened};
use super::super::super::cell::state;
use super::super::super::cell::tools::Printed;
use super::super::commands::usage;
use super::super::crash::{ASK_AGAIN, Timing, WATCH, answer, window};
use super::super::instants::{Journal, line, recorded};
use super::block::extents;
use super::fence::Fence;
use super::form::{Form, TAKEOVER, UNIT, matched};
use super::records::{ASK, Answer, Ask, Of, Overwrite, Pending, Readback};

/// The short name of the variable that states how long `readback` waits behind the overwrite, in milliseconds.
const READBACK: &str = "READBACK_MS";
const DEFAULT_READBACK_MS: u64 = 2_000;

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
    /// `of` holds the state directory of `owner` and reads its last start, which was given the command's `form`.
    fn of(exercise: &Exercise, (owner, form): (u32, Form)) -> Result<Self, Cut> {
        let refused = |why: String| (2, why);
        let held = commands::state_held(&exercise.base.state, owner).map_err(refused)?;
        let mut exercise = exercise.clone();
        exercise.base.state = commands::pinned(&held);
        let workload = commands::admitted_workload(&exercise).map_err(refused)?;
        let (ordinal, open) = last_open(&exercise, &workload).map_err(refused)?;
        matched(&exercise.base, ordinal, Some(form)).map_err(refused)?;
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
    /// and certified to the journal's end, which counts the records of the block still open, every acknowledged act
    /// lies below that end, and no act is in flight. A record that states no end shows no idle journal. It shows
    /// nothing of a checkpoint's capture or publication, which can still run or start behind it.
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
                end,
                ..
            } = record.journal;
            let written =
                [certified, persisted].map(Some) == [end; 2] && record.owed == record.acked;
            if written && record.in_flight.is_none() {
                return Ok(());
            }
            pause(ASK_AGAIN);
        }
    }

    /// `ask` publishes an ask for the act that `T` answers and waits for the record that answers it. The ask's number is
    /// one above the standing ask's and each answer's that stands, so no record that stands answers it, also where the
    /// ask is lost. One command at a time asks a start.
    ///
    /// A record of this ask answers it only while [`Answer::answers`] holds for it. The command syncs the state directory
    /// ahead of its return, since a record is visible behind its rename also where the owner's own sync of the directory
    /// failed.
    fn ask<T: Answer>(&self, (clock, pause): Timing<'_>) -> Result<T, Cut> {
        let base = &self.exercise.base;
        let (dir, ordinal) = (base.state.as_path(), self.ordinal);
        let limit_us = window(clock, base.limit_s).map_err(unmet)?;
        let act = T::ACT;
        let standing = recorded::<Ask>(dir, ASK, ordinal, base).map_err(unmet)?;
        let asked = standing.map_or(0, |ask| ask.of.ask);
        let streamed = self.numbered::<Pending>()?;
        let checked = self
            .numbered::<Overwrite>()?
            .max(self.numbered::<Readback>()?)
            .max(self.numbered::<Fence>()?);
        let number = asked.max(streamed).max(checked).checked_add(1);
        let number =
            number.ok_or_else(|| unmet(format!("start {ordinal} takes no further ask")))?;
        let of = Of {
            form: FORM,
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal,
            session: self.session,
            ask: number,
        };
        let name = record_name(ASK, ordinal);
        state::publish(
            dir,
            &name,
            line(&Ask {
                of: of.clone(),
                act,
            })
            .as_bytes(),
        )
        .map_err(|error| unmet(format!("{name}: {:?}", error.kind())))?;
        loop {
            let record = self.read::<T>()?;
            if !inside(clock(), limit_us) {
                return Err(unmet(format!(
                    "the disk of start {ordinal} stated no {} record for ask {number} inside the limit",
                    act.kind()
                )));
            }
            let Some(record) = record.filter(|record| record.of().ask == number) else {
                pause(WATCH);
                continue;
            };
            if *record.of() == of && record.answers() {
                let synced = state::sync_directory(dir);
                let unsynced = |error: std::io::Error| {
                    unmet(format!("the state directory's sync: {:?}", error.kind()))
                };
                return synced.map(|()| record).map_err(unsynced);
            }
            return Err(unmet(format!(
                "{} is no answer to ask {number}",
                record_name(act.kind(), ordinal)
            )));
        }
    }

    fn read<T: Answer>(&self) -> Result<Option<T>, Cut> {
        let base = &self.exercise.base;
        recorded::<T>(&base.state, T::ACT.kind(), self.ordinal, base).map_err(unmet)
    }

    /// `numbered` is the ask that the standing record of `T`'s act answers, or 0 where none stands.
    fn numbered<T: Answer>(&self) -> Result<u64, Cut> {
        Ok(self.read::<T>()?.map_or(0, |record| record.of().ask))
    }

    /// The record of the last start that answers `T`'s act, where it is of this tenure's session.
    fn stands<T: Answer>(&self) -> Result<Option<T>, Cut> {
        let record = self.read::<T>()?;
        Ok(record.filter(|record| record.of().session == self.session))
    }

    /// `unfailed` refuses a further check of the extents behind one of this tenure that an extent failed: the next
    /// answer would take the failed record's name, and the cycle's evidence with it.
    fn unfailed(&self) -> Result<Option<Overwrite>, Cut> {
        let (overwrite, readback) = (self.stands::<Overwrite>()?, self.stands::<Readback>()?);
        let exact = overwrite.as_ref().is_none_or(Answer::exact)
            && readback.as_ref().is_none_or(Answer::exact);
        match exact {
            true => Ok(overwrite),
            false => Err(unmet(format!(
                "start {} holds a record of an extent that is not equal to its verified block, and it stays",
                self.ordinal
            ))),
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

/// `answered` prints the record a command asked for as its one line. Its exit is 1 with the line where the record is
/// not exact.
fn answered<T: Answer>(asked: Result<T, Cut>, out: &mut impl Write) -> i32 {
    let printed = asked.and_then(|record| {
        let printed = tagged(out, T::TAG, line(&record).trim_end());
        let printed = printed.map(|()| i32::from(!record.exact()));
        printed.map_err(|error| unmet(format!("standard output: {:?}", error.kind())))
    });
    printed.unwrap_or_else(cut)
}

/// `pending` asks the disk of the last start for its stream over the four named extents below `bound`, the owner's byte
/// bound, and prints the record of one that runs.
pub(super) fn pending(
    exercise: &Exercise,
    by: (u32, Form),
    bound: u64,
    (clock, pause): Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let asked = Asked::of(exercise, by).and_then(|asked| {
        asked.quiet((&mut *clock, &mut *pause))?;
        let record = asked.ask::<Pending>((clock, pause))?;
        let ranges = extents(bound).map(|starts| starts.map(|start| [start, start + UNIT as u64]));
        match ranges.is_some_and(|ranges| record.extents == ranges) {
            true => Ok(record),
            false => Err(unmet("the stream runs over other extents".to_owned())),
        }
    });
    answered(asked, out)
}

/// `successor` asks for the fence of a restart that the cycle made, and is no result unless that restart preempted
/// its own registration ([`Fence::preempted`]).
pub(super) fn successor(
    exercise: &Exercise,
    by: (u32, Form),
    timing: Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let asked = Asked::of(exercise, by).and_then(|asked| {
        let fence = asked.ask::<Fence>(timing)?;
        fence.preempted().map_err(unmet)?;
        Ok(fence)
    });
    answered(asked, out)
}

pub(super) fn overwrite(
    exercise: &Exercise,
    by: (u32, Form),
    timing: Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let asked = Asked::of(exercise, by).and_then(|asked| {
        asked.unfailed()?;
        asked.ask::<Overwrite>(timing)
    });
    answered(asked, out)
}

/// `readback` asks for its reads once `wait_us` have passed behind the overwrite of the tenure that serves.
pub(super) fn readback(
    exercise: &Exercise,
    by: (u32, Form),
    wait_us: u64,
    (clock, pause): Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let asked = Asked::of(exercise, by).and_then(|asked| {
        let none = || unmet(format!("start {} overwrote no named extent", asked.ordinal));
        let overwrite = asked.unfailed()?.ok_or_else(none)?;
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

/// `stated` reads the exercise of a takeover's command and the form that its word names.
fn stated(var: Var<'_>) -> Result<(Exercise, Form), String> {
    let exercise = stated_as(var, (0, (own_euid(), &Host::system())))?;
    let name = Reader::name(TAKEOVER);
    let unset = || format!("{name} is not set: a takeover's command takes the form of its cycle");
    Ok((exercise, Form::read(var)?.ok_or_else(unset)?))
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
    command: impl FnOnce(&Exercise, (u32, Form), Timing<'_>, &mut Printed) -> Result<i32, String>,
) -> i32 {
    let timing: Timing<'_> = (&mut clock_us, &mut |pause| std::thread::sleep(pause));
    let ran = stated(var)
        .and_then(|(exercise, form)| command(&exercise, (0, form), timing, &mut Printed));
    ran.unwrap_or_else(|why| usage(&why))
}

pub(crate) fn pending_command(var: Var<'_>) -> i32 {
    run(var, |exercise, by, timing, out| {
        Ok(pending(exercise, by, exercise.base.bytes, timing, out))
    })
}

pub(crate) fn successor_command(var: Var<'_>) -> i32 {
    run(var, |exercise, by, timing, out| {
        own(Some(by.1))?;
        Ok(successor(exercise, by, timing, out))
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

/// `unarmed` holds the gated check to a cycle of no takeover, ahead of the cell's check. An exercise or a state
/// directory that does not read is left to that check, which refuses it in its own words.
///
/// # Errors
///
/// The takeover's variable where it is set, and [`matched`]'s error for the cycle's last start.
pub(crate) fn unarmed(var: Var<'_>, owner: u32) -> Result<(), String> {
    if let Some(form) = Form::read(var)? {
        let judged = "the crash's check judges the cycle of a takeover";
        return Err(Reader::refused(TAKEOVER, form.word(), judged));
    }
    let held = Exercise::read(var).and_then(|exercise| {
        let dir = commands::state_held(&exercise.base.state, owner)?;
        Ok((exercise.base, dir))
    });
    let Ok((base, dir)) = held else {
        return Ok(());
    };
    let state = commands::pinned(&dir);
    let start = last_start(&state).map_err(|error| format!("the starts: {:?}", error.kind()))?;
    matched(&Base { state, ..base }, start, None)
}

pub(crate) fn overwrite_command(var: Var<'_>) -> i32 {
    run(var, |exercise, by, timing, out| {
        Ok(overwrite(exercise, by, timing, out))
    })
}

pub(crate) fn readback_command(var: Var<'_>) -> i32 {
    run(var, |exercise, by, timing, out| {
        let wait_us = waited(var, exercise.base.limit_s)?;
        Ok(readback(exercise, by, wait_us, timing, out))
    })
}
