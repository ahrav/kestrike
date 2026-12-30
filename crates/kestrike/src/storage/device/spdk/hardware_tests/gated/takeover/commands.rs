//! The takeover's commands. Each asks the recording disk of the last start's tenure for one act, waits for the
//! record that answers it and prints that record as its one line.
//!
//! A command exits 2 for a word it cannot take, a word that is not the form of the cycle's last start, a state
//! directory it cannot hold and a last start whose records it refuses, and 1 with no line at once behind a refused open
//! and where the state it waits for does not come inside its limit, which bounds each of its waits by itself.

use std::io::Write;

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
use super::block::extents;
use super::form::{Form, TAKEOVER, UNIT, matched};
use super::records::{ASK, Act, Ask, Of, Pending};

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

    /// `ask` publishes an ask for the stream and waits for the record that answers it. The ask's number is one above
    /// the standing ask's and the last answer's, so no record that stands answers it, also where one of the two is
    /// lost. One command at a time asks a start.
    ///
    /// A record of this ask answers it only while its stream runs. The command syncs the state directory ahead of its
    /// return, since a record is visible behind its rename also where the owner's own sync of the directory failed.
    fn ask(&self, (clock, pause): Timing<'_>) -> Result<Pending, Cut> {
        let base = &self.exercise.base;
        let (dir, ordinal) = (base.state.as_path(), self.ordinal);
        let limit_us = window(clock, base.limit_s).map_err(unmet)?;
        let act = Act::Pending;
        let read = || recorded::<Pending>(dir, act.kind(), ordinal, base).map_err(unmet);
        let standing = recorded::<Ask>(dir, ASK, ordinal, base).map_err(unmet)?;
        let asked = standing.map_or(0, |ask| ask.of.ask);
        let answered = read()?.map_or(0, |record| record.of.ask);
        let number = asked.max(answered).checked_add(1);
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
            let record = read()?;
            if !inside(clock(), limit_us) {
                return Err(unmet(format!(
                    "the disk of start {ordinal} stated no {} record for ask {number} inside the limit",
                    act.kind()
                )));
            }
            let Some(record) = record.filter(|record| record.of.ask == number) else {
                pause(WATCH);
                continue;
            };
            if record.of == of && record.ended.is_none() && record.first > 0 {
                let synced = state::sync_directory(dir);
                let unsynced = |error: std::io::Error| {
                    unmet(format!("the state directory's sync: {:?}", error.kind()))
                };
                return synced.map(|()| record).map_err(unsynced);
            }
            return Err(unmet(format!(
                "{} states no running stream for ask {number}",
                record_name(act.kind(), ordinal)
            )));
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
        let record = asked.ask((clock, pause))?;
        let ranges = extents(bound).map(|starts| starts.map(|start| [start, start + UNIT as u64]));
        match ranges.is_some_and(|ranges| record.extents == ranges) {
            true => Ok(record),
            false => Err(unmet("the stream runs over other extents".to_owned())),
        }
    });
    let printed = asked.and_then(|record| {
        let printed = tagged(out, "PENDING", line(&record).trim_end());
        printed.map_err(|error| unmet(format!("standard output: {:?}", error.kind())))
    });
    printed.map_or_else(cut, |()| 0)
}

/// `stated` reads the exercise of a takeover's command and the form that its word names.
fn stated(var: Var<'_>) -> Result<(Exercise, Form), String> {
    let exercise = stated_as(var, (0, (own_euid(), &Host::system())))?;
    let name = Reader::name(TAKEOVER);
    let unset = || format!("{name} is not set: a takeover's command takes the form of its cycle");
    Ok((exercise, Form::read(var)?.ok_or_else(unset)?))
}

pub(crate) fn pending_command(var: Var<'_>) -> i32 {
    match stated(var) {
        Ok((exercise, form)) => {
            let timing: Timing<'_> = (&mut clock_us, &mut |pause| std::thread::sleep(pause));
            pending(
                &exercise,
                (0, form),
                exercise.base.bytes,
                timing,
                &mut Printed,
            )
        }
        Err(why) => usage(&why),
    }
}
