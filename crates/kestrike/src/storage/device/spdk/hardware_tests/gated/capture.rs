//! `capture` asks the gated owner for a capture pass and relays the record of that pass's hold at the stage the
//! cycle's start was armed with.
//!
//! Invariants:
//!
//! - WORD-ARMED: `capture` takes the word that the last start was armed with, a pass instant's or none. It exits
//!   2 ahead of its ask for every other word, for a word that the last start's armed record does not state, and
//!   for a pass word at a start that stands behind an earlier start of the cycle, which arms no hold.
//! - ASK-ALONE: `capture` reaches the owner through one ask, `cell-ask.<ordinal>` with the want of a pass, and
//!   through its reads of the owner's record. It sends no request over the owner's connection: behind its relay
//!   it dials the owner's socket to read whether an owner listens there, and writes nothing to it.
//! - BEHIND-ITS-ASK: `capture` takes a record only where it states an ask's number at or above its own ask's,
//!   which the owner writes behind its look at that ask alone, and refuses one under another session than the
//!   last start's open names. Under a pass word it relays the first such record that shows the pass or the lane
//!   held at the word's stage: `HELD` with the record, then `INSTANT` with the word on a line of its own. With no
//!   word it prints the answer to its ask, `ASKED` with the record, and no other line.
//! - ENDS-WITH-OWNER: behind its relay `capture` waits until no owner listens at the state directory's socket,
//!   until a later start of the cycle stands, or until its limit, and exits 0 at each. With no word it waits for
//!   nothing behind its line.

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use super::super::cell::binding::Host;
use super::super::cell::commands::{self, Var, last_open, outside_state, own_euid, stated_as};
use super::super::cell::exercise::{Exercise, clean, end_status, last_start, reserved};
use super::super::cell::inputs::Reader;
use super::super::cell::measure::{clock_us, inside, tagged};
use super::super::cell::owner::Opened;
use super::super::cell::replace::unfinished;
use super::super::cell::tools::Printed;
use super::commands::usage;
use super::crash::{
    ASK_AGAIN, At, Timing, WATCH, armed_as, failed, unarmed_behind, window, worded,
};
use super::instants::{self, Armed, Given, Instant, Record, Want};

/// `capture` reserves 2 state-directory entries: its ask and that ask's staging name.
const CAPTURE_RESERVE: usize = 2;

/// `stood` reads the cycle of `exercise` in its state directory, which the caller holds, ahead of the ask: the
/// last start and the session of its open.
///
/// # Errors
///
/// `stood` returns an exit status with its reason. The status is 2 for a word of `given` that is neither a pass
/// instant's nor none, and for a refused input or record of the cycle: a state directory with no room for the
/// reserve of `capture`, a replacement of the volume that is not finished, a workload or a start history that
/// does not read, an armed record that is refused or states another word than `given`'s, and a pass word at a
/// start that stands behind an earlier start of the cycle. It is 1 for a last start whose open was refused,
/// whose owner has ended or whose end record is refused.
fn stood(exercise: &Exercise, given: &Given) -> Result<(u64, u64), (i32, String)> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let refused = |why: String| (2, why);
    if given.instant.is_some_and(|instant| !instant.pass()) {
        let name = worded(given, None);
        return Err(refused(format!(
            "{name}: capture takes the word of a pass instant or none"
        )));
    }
    reserved(dir, "capture", CAPTURE_RESERVE).map_err(refused)?;
    unfinished(base).map_err(refused)?;
    let workload = exercise.snapshot().map_err(refused)?;
    let (last, opening) = last_open(exercise, &workload).map_err(refused)?;
    clean(dir, last, &opening, base).map_err(refused)?;
    let armed = Armed::read(dir, base, last).map_err(refused)?;
    armed_as(given, armed.as_ref()).map_err(refused)?;
    let behind = instants::earlier(dir, base, last).map_err(refused)?;
    if given.instant.is_some() && behind.is_some() {
        return Err(refused(unarmed_behind(given, armed.as_ref(), last)));
    }
    let session = match (opening.open, opening.session) {
        (Opened::Warm | Opened::Cold, Some(session)) => session,
        _ => return Err((1, "the last start's open was refused".to_owned())),
    };
    match end_status(dir, last, base) {
        Ok(None) => Ok((last, session)),
        Ok(Some(status)) => {
            let ended = format!("the owner of start {last} has ended with status {status}");
            Err((1, ended))
        }
        Err(why) => Err((1, why)),
    }
}

/// `shown` publishes an ask for a pass for the owner of the start `at` names and waits for the record that the
/// ask is owed, one `pause` of [`WATCH`] between two reads: under `stage`, a pass instant's word, a record that
/// shows the pass or the lane held at that stage, and with none the answer to the ask. It takes a record only
/// where it states an ask's number at or above this ask's (BEHIND-ITS-ASK) and where the clock, read behind the
/// record, lies inside `limit_us`.
///
/// # Errors
///
/// `shown` returns [`instants::ask_for`]'s error, the refusal of the owner's record, an error that names both
/// sessions for a record behind the ask under another session than `session`, and an error where no record
/// that the ask is owed is read ahead of `limit_us`.
fn shown(
    at: At<'_>,
    (session, stage): (u64, Option<&str>),
    (clock, limit_us): (&mut dyn FnMut() -> Option<u64>, u64),
    pause: &mut dyn FnMut(Duration),
) -> Result<Record, String> {
    let (dir, base, ordinal) = at;
    let number = instants::ask_for(dir, base, ordinal, Want::Pass)?;
    let owed = |record: &Record| match stage {
        Some(stage) => (record.pass.as_ref()).is_some_and(|pass| pass.held && pass.stage == stage),
        None => record.instant == instants::ASKED && record.ask == Some(number),
    };
    loop {
        let record = Record::read(dir, base, ordinal)?;
        let ahead = inside(clock(), limit_us);
        let behind = record.filter(|record| record.ask.is_some_and(|stated| stated >= number));
        match behind {
            Some(record) if record.session != session => {
                return Err(format!(
                    "the record of start {ordinal} stands behind ask {number} under session {}, and the open \
                     record names session {session}",
                    record.session
                ));
            }
            Some(record) if ahead && owed(&record) => return Ok(record),
            _ if !ahead => {
                let lacking = match stage {
                    Some(stage) => format!("showed no pass held at {stage} behind"),
                    None => "stated no record for".to_owned(),
                };
                return Err(format!(
                    "the owner of start {ordinal} {lacking} ask {number} inside the limit"
                ));
            }
            _ => pause(WATCH),
        }
    }
}

/// `capturing` asks the owner of the cycle's last start for a capture pass, under its own hold of the state
/// directory, which `owner` owns: it reads the cycle's records and asks in the directory that hold pins, whatever
/// the configured path names later.
///
/// Under a pass word of `given` it waits for a record that shows the pass or the lane held at the word's stage,
/// as [`shown`] reads it, prints `HELD` with that record and then `INSTANT` with the word on a line of its own,
/// and waits (ENDS-WITH-OWNER): it reads, at most once in [`ASK_AGAIN`], whether a later start than the last
/// stands and whether `answers` reads an owner listening at the state directory's socket, and returns once one
/// of the two shows its owner's tenure over or the limit passes. One limit binds the command, the cycle's
/// `limit_s` from the clock's reading ahead of the ask. The owner starts the pass only behind an acknowledged
/// act that the last checkpoint lacks, so behind an unchanged log no hold comes and `capturing` ends at its
/// limit.
///
/// With no word it prints the answer to its ask, `ASKED` with the record, and returns: an owner that no pass
/// instant armed answers the ask with its record and lets no pass go.
///
/// It exits 2 ahead of its ask for a state directory it cannot hold and for what [`stood`] refuses with that
/// status. It exits 1 for what [`stood`] could not judge, where the clock cannot be read, for an error of
/// [`shown`], its limit among them, where a line cannot be written, and where a read of one of the two signs of
/// its owner's end fails behind the relay. It exits 0 behind its one line with no word, and behind its two lines
/// once its owner's tenure is over or the limit has passed.
pub(super) fn capturing(
    exercise: &Exercise,
    owner: u32,
    given: &Given,
    mut answers: impl FnMut(&Path) -> Result<bool, String>,
    (clock, pause): Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    let input = [("WORKLOAD", exercise.workload.as_path())];
    let hold = outside_state(&exercise.base.state, &input)
        .and_then(|()| commands::state_held(&exercise.base.state, owner));
    let hold = match hold {
        Ok(hold) => hold,
        Err(why) => return usage(&why),
    };
    let mut pinned = exercise.clone();
    pinned.base.state = commands::pinned(&hold);
    let exercise = &pinned;
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let (last, session) = match stood(exercise, given) {
        Ok(stood) => stood,
        Err((2, why)) => return usage(&why),
        Err((_, why)) => return failed(&why),
    };
    let word = given.instant.map(Instant::word);
    let limit_us = match window(clock, base.limit_s) {
        Ok(limit_us) => limit_us,
        Err(why) => return failed(&why),
    };
    // The reborrow stands in the call: there the clock's trait object takes the reborrow's own lifetime.
    let record = shown(
        (dir, base, last),
        (session, word),
        (&mut *clock, limit_us),
        &mut *pause,
    );
    let record = match record {
        Ok(record) => instants::line(&record),
        Err(why) => return failed(&why),
    };
    let written = match word {
        Some(word) => {
            tagged(out, "HELD", record.trim_end()).and_then(|()| tagged(out, "INSTANT", word))
        }
        None => tagged(out, "ASKED", record.trim_end()),
    };
    if let Err(error) = written {
        return failed(&format!("standard output: {:?}", error.kind()));
    }
    if word.is_none() {
        return 0;
    }
    loop {
        let later = last_start(dir)
            .map(|stands| stands != last)
            .map_err(|error| format!("the state directory: {:?}", error.kind()));
        match later.and_then(|later| Ok(later || !answers(dir)?)) {
            Ok(true) => return 0,
            Ok(false) => {}
            Err(why) => return failed(&why),
        }
        let left = clock().and_then(|now| limit_us.checked_sub(now));
        let Some(left) = left.filter(|left| *left > 0) else {
            return 0;
        };
        pause(ASK_AGAIN.min(Duration::from_micros(left)));
    }
}

pub(crate) fn capture_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    let read = stated_as(var, caller).and_then(|exercise| Ok((exercise, Given::read(var)?)));
    match read {
        Ok((exercise, given)) => {
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            let answers = commands::answering;
            capturing(&exercise, 0, &given, answers, timing, &mut Printed)
        }
        Err(why) => usage(&why),
    }
}
