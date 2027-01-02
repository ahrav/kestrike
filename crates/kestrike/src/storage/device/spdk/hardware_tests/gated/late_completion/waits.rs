//! The two commands of the exercise that wait on the cell's delay: `settle` and `quiet`.
//!
//! Invariants:
//!
//! - BEHIND-THE-DELAY: `settle` in the form `settled` asks for the owner's record only once the wall clock reads
//!   at or past the delay's end, and `quiet` returns only once it reads at or past that end plus the latency.
//! - LIMITED: one limit on the cell's clock, the command's, bounds a command's waits and its asks together.
//! - NO-DEVICE-ACT: neither command sends a fill, a get or an invalidation to the owner's channel, or a command
//!   to the device. `settle` places asks for the owner's record and publishes its own record; `quiet` reads the
//!   delay's record and the clocks.
//! - ONE-WRITER-OF-THE-FORM: [`stated`] alone builds and publishes the settle record, and [`disagreeing`] alone
//!   holds a taken record to the rules of a late start. `settle` calls both, and so does the `reuse` of a first
//!   tenure in the form `killed`, which takes its record inside its pass, so a settle record reads the same
//!   whichever of the two commands wrote it.
//! - ONE-DIRECTORY: each command holds the state directory once, ahead of its first read, in the form `fill`,
//!   `reuse` and `check` hold it, and reads and writes every record through that hold. The directory that the
//!   configured path names later is read by neither.

use std::io::Write;
use std::time::Duration;

use serde_json::json;

use super::super::super::cell::binding::Host;
use super::super::super::cell::commands::{Var, own_euid, pinned, state_held, stated_as};
use super::super::super::cell::exercise::{
    Exercise, last_start, opening, record_name, reserved, serial_held,
};
use super::super::super::cell::inputs::{Base, Reader};
use super::super::super::cell::measure::{clock_us, inside, tagged};
use super::super::super::cell::owner::FORM;
use super::super::super::cell::state;
use super::super::super::cell::tools::Printed;
use super::super::commands::usage;
use super::super::crash::{ASK_AGAIN, At, answer, failed, ranged_unheld, window};
use super::super::instants::{self, Armed, Instant, Record};
use super::delay::Delayed;
use super::form::{Form, Settled, digest};

/// The longest pause of a command that waits for a reading of the wall clock.
const WATCH: Duration = Duration::from_millis(10);
/// `settle` reserves 4 state-directory entries: its record, its ask and a staging name for each.
pub(crate) const SETTLE_RESERVE: usize = 4;

/// What a command that waits reads and does between two readings: the wall clock in microseconds since the Unix
/// epoch, which it holds against the delay's instants; the cell's clock, which bounds the wait; and the pause.
pub(crate) struct Waiting<'w> {
    pub(crate) wall: &'w mut dyn FnMut() -> Option<u64>,
    pub(crate) clock: &'w mut dyn FnMut() -> Option<u64>,
    pub(crate) pause: &'w mut dyn FnMut(Duration),
}

/// The wall clock in microseconds since the Unix epoch, the clock the delay's instants are read against.
pub(crate) fn wall_us() -> Option<u64> {
    crate::storage::os::clock_ticks(libc::CLOCK_REALTIME).map(|ticks| ticks / 1_000)
}

/// `passed` returns the first reading of the wall clock at or past `until_us` behind which the cell's clock
/// reads inside `limit_us`, with pauses between two readings of at most [`WATCH`] and of at most the time left
/// to the limit.
///
/// # Errors
///
/// `passed` returns an error for an unreadable wall clock, for a cell's clock that is unreadable behind a wall
/// reading, and where that clock reads at or past `limit_us`: the limit wins over a wall reading at or past
/// `until_us`.
fn passed(waiting: &mut Waiting<'_>, until_us: u64, limit_us: u64) -> Result<u64, String> {
    loop {
        let now_us = (waiting.wall)().ok_or("the wall clock")?;
        let clock_us = (waiting.clock)().ok_or("the clock")?;
        let left_us = limit_us.checked_sub(clock_us);
        let Some(left_us) = left_us.filter(|left_us| *left_us > 0) else {
            return Err(match until_us.checked_sub(now_us) {
                Some(short_us) if short_us > 0 => format!(
                    "the wall clock reads {short_us} microseconds short of the awaited instant at the limit"
                ),
                _ => "the wall clock reads the awaited instant at the limit".to_owned(),
            });
        };
        if now_us >= until_us {
            return Ok(now_us);
        }
        (waiting.pause)(Duration::from_micros((until_us - now_us).min(left_us)).min(WATCH));
    }
}

fn waiting_command(var: Var<'_>, command: impl FnOnce(&Exercise, &mut Waiting<'_>) -> i32) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    match stated_as(var, caller) {
        Ok(exercise) => {
            let mut waiting = Waiting {
                wall: &mut wall_us,
                clock: &mut clock_us,
                pause: &mut |pace| std::thread::sleep(pace),
            };
            command(&exercise, &mut waiting)
        }
        Err(why) => usage(&why),
    }
}

pub(crate) fn settle_command(var: Var<'_>) -> i32 {
    match Form::read(var) {
        Ok(form) => waiting_command(var, |exercise, waiting| {
            settling(&exercise.base, 0, form, waiting, &mut Printed)
        }),
        Err(why) => usage(&why),
    }
}

/// `held` opens the state directory of `base` once, as [`state_held`] does for `owner`, and returns that hold
/// with the base whose state path names the held directory itself, as [`pinned`] spells it. A command that
/// reads and writes through the returned base stays in the directory it took, whatever the configured path
/// names later; the hold lasts as long as the returned file.
///
/// `held` holds the directory it took to the identity record that stands in it, as [`serial_held`] reads it
/// through the hold: a record of the run, the cycle and the byte count of `base`, whose serial a mappings
/// record, where one stands, names as well. The record's own namespace is taken: a boot can give the volume
/// another kernel name than the record holds, and `quiet` of a killed cycle runs behind that boot. So a
/// command reads no record of another volume's directory that states the same run and cycle.
///
/// # Errors
///
/// The refusal of [`state_held`] and of [`serial_held`], an absent identity record among them.
fn held(base: &Base, owner: u32) -> Result<(std::fs::File, Base), String> {
    let hold = state_held(&base.state, owner)?;
    let within = Base {
        state: pinned(&hold),
        ..base.clone()
    };
    serial_held(&within.state, &within)?;
    Ok((hold, within))
}

/// The session of start `last`'s open record, under which alone `settle` takes the owner's record, as every
/// command that asks takes its answer.
///
/// # Errors
///
/// `opened_under` returns the refusal of the open record, and an error for a start whose open record is absent
/// or names no session: no owner of such a start answers an ask.
fn opened_under(dir: &std::path::Path, base: &Base, last: u64) -> Result<u64, String> {
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    let opened = opening(dir, last, &any_launch)?.and_then(|(opening, _)| opening.session);
    opened.ok_or_else(|| format!("the open record of start {last} names no session"))
}

/// `disagreeing` names why a command states no form over `record`, the record that it took of the owner of
/// start `last`, where it states none: `settle` in either form, and the `reuse` of a first tenure in the form
/// `killed`. The owner of a start that was armed with `late` reports the counts of `late`. A ranged record
/// requires a hold, and a start armed with `late` conflicts with that hold in both commands and in `check` (see
/// [`ranged_unheld`]).
/// `check`
/// names a cycle over either record no result, so neither command states a form over one. A record of another
/// session than the open record's is refused where it is asked for, by [`answer`] and by the wait of `reuse`.
/// An unlisted rise is read by no rule of `check`, and a command takes a record that states one.
/// [`Record::read`] rejects a record that counts more acts owed than acknowledged.
pub(crate) fn disagreeing(last: u64, record: &Record) -> Option<String> {
    if record.late.is_none() {
        return Some(format!("the owner of start {last} kept no counts"));
    }
    ranged_unheld(record, Some(Instant::Late)).then(|| {
        format!(
            "the record of start {last} names a range, and a start that was armed with late arms no hold"
        )
    })
}

/// `stated` builds the settle record of the start that `at` names and publishes it as `cell-settle.<ordinal>`:
/// the form `form`, the number of the ask that `record` answers and [`digest`] of `record`, the owner's record
/// that the command took. `settle` calls it behind the record it took, and the `reuse` of a first tenure in
/// the form `killed` at the end of a pass of which a call ended with an error of the channel, with the record
/// it took inside that pass.
///
/// # Errors
///
/// `stated` returns the failure of the publication, which names the record.
pub(crate) fn stated((dir, base, last): At<'_>, form: Form, record: &Record) -> Result<(), String> {
    let settled = Settled {
        form: FORM,
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal: last,
        settle: form,
        ask: record.ask.unwrap_or(0),
        record_sha256: digest(record),
    };
    let name = record_name("settle", last);
    state::publish(dir, &name, instants::line(&settled).as_bytes())
        .map_err(|error| format!("{name}: {:?}", error.kind()))
}

/// `settling` runs `settle` behind the cycle's last start, which was armed with `late`, and publishes
/// `cell-settle.<ordinal>` with the form, the number of the ask it took and the digest of the record that
/// answered it. It holds the state directory once for `owner`, ahead of its first read, and reads every record,
/// places every ask and publishes its record through that hold.
///
/// In the form `settled` it reads the delay's record, waits until the wall clock reads at or past the delay's
/// end while the cell's clock reads inside the command's limit, and then asks for the owner's record, again
/// behind a pause of [`ASK_AGAIN`] or of the time left to that limit where that is shorter, until one names no
/// command outstanding; at or past the limit it asks no more. It prints `SETTLED` with that record. In the form
/// `killed` it asks once and prints `ASKED` with
/// the record, whatever it names outstanding, and waits for no terminal, so that the kill, a later command, can
/// land inside the delay; nothing ties the record's counts to the instant of the signal.
///
/// It exits 2 where [`held`] refuses the state directory, which cannot be held or holds no identity record of
/// the command's run, cycle and byte count whose serial its mappings record names, where it lacks the entries
/// `settle` reserves of its
/// scan, where it or the last start's armed record cannot be read, where that start was not armed with `late`
/// and, in the form `settled`, where the delay's record is refused. In either form it exits 1 where the cell's
/// clock is unreadable, where the last start's open record names no session, where the ask cannot be placed or
/// the owner states no record that can be read inside the command's limit, where a record answers the ask under
/// another session than the open record's, where the record it took holds no counts of `late`, names a range
/// or both ([`disagreeing`]),
/// and where the settle record or the line cannot be written. In the form `settled` alone it also exits 1 where
/// the wall clock is unreadable, where that clock reads short of the delay's end, or first reads it, with the
/// cell's clock at or past the command's limit,
/// and where a command stays outstanding at that limit; the form `killed` reads no wall clock and exits 0 over a
/// record that names commands outstanding. It exits 0 behind the printed line.
pub(crate) fn settling(
    base: &Base,
    owner: u32,
    form: Form,
    waiting: &mut Waiting<'_>,
    out: &mut impl Write,
) -> i32 {
    let (_hold, within) = match held(base, owner) {
        Ok(held) => held,
        Err(why) => return usage(&why),
    };
    let base = &within;
    let dir = base.state.as_path();
    let read = reserved(dir, "settle", SETTLE_RESERVE)
        .and_then(|()| {
            last_start(dir).map_err(|error| format!("the state directory: {:?}", error.kind()))
        })
        .and_then(|last| {
            let armed = Armed::stated(dir, base, last)?;
            if !armed.is_some_and(|armed| armed.instant == Instant::Late) {
                let name = Reader::name(instants::INSTANT);
                return Err(format!("{name}: the last start was not armed with late"));
            }
            let delay = match form {
                Form::Settled => Some(Delayed::read(dir, base)?),
                Form::Killed => None,
            };
            Ok((last, delay))
        });
    let (last, delay) = match read {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let at: At<'_> = (dir, base, last);
    let taken = opened_under(dir, base, last).and_then(|session| {
        let limit_us = window(waiting.clock, base.limit_s)?;
        let Some(delay) = delay else {
            return answer(
                at,
                session,
                (&mut *waiting.clock, limit_us),
                &mut *waiting.pause,
            );
        };
        passed(waiting, delay.end_us, limit_us)?;
        loop {
            let record = answer(
                at,
                session,
                (&mut *waiting.clock, limit_us),
                &mut *waiting.pause,
            )?;
            let left = record.outstanding.total();
            if form.takes(&record) {
                return Ok(record);
            }
            let left_us = (waiting.clock)().and_then(|now| limit_us.checked_sub(now));
            let mut ahead = left_us.is_some_and(|left_us| left_us > 0);
            if let Some(left_us) = left_us.filter(|_| ahead) {
                (waiting.pause)(ASK_AGAIN.min(Duration::from_micros(left_us)));
                ahead = inside((waiting.clock)(), limit_us);
            }
            if !ahead {
                return Err(format!(
                    "the owner's record names {left} commands outstanding at the limit"
                ));
            }
        }
    });
    let record = match taken {
        Ok(record) => record,
        Err(why) => return failed(&why),
    };
    if let Some(why) = disagreeing(last, &record) {
        return failed(&why);
    }
    if let Err(why) = stated(at, form, &record) {
        return failed(&why);
    }
    let tag = match form {
        Form::Settled => "SETTLED",
        Form::Killed => "ASKED",
    };
    match tagged(out, tag, instants::line(&record).trim_end()) {
        Ok(()) => 0,
        Err(error) => failed(&format!("standard output: {:?}", error.kind())),
    }
}

pub(crate) fn quiet_command(var: Var<'_>) -> i32 {
    waiting_command(var, |exercise, waiting| {
        quieting(&exercise.base, 0, waiting, &mut Printed)
    })
}

/// `quieting` runs `quiet`: it reads the delay's record and returns at the first reading of the host's wall
/// clock at or past the delay's end plus its latency behind which the cell's clock reads inside the command's
/// limit; that instant is the one from which the delay's own statement holds no
/// command. Nothing holds the host's clock to the delaying service's, and `quiet` observes no completion: its
/// return is no witness that a held command ended. It prints `QUIET` with the record's end and latency and the
/// reading it returned at. It holds the state directory once for `owner` and reads the delay's record through
/// that hold; its limit runs from the cell's clock as it reads behind the hold, ahead of the record's read.
///
/// It exits 2 where [`held`] refuses the state directory, which cannot be held or holds no identity record of
/// the command's run, cycle and byte count whose serial its mappings record names, and where the delay's
/// record is refused, 1 where the
/// cell's clock or the wall clock is unreadable, where the wall clock reads short of the awaited instant, or
/// first reads it, with the cell's clock at or past the command's limit, and
/// where the line cannot be written, and 0 behind the line.
pub(crate) fn quieting(
    base: &Base,
    owner: u32,
    waiting: &mut Waiting<'_>,
    out: &mut impl Write,
) -> i32 {
    let (_hold, within) = match held(base, owner) {
        Ok(held) => held,
        Err(why) => return usage(&why),
    };
    let base = &within;
    let limit = window(waiting.clock, base.limit_s);
    let name = Delayed::name(base);
    let read = Delayed::read(&base.state, base).and_then(|delay| {
        let quiet_us = delay.quiet_us();
        let quiet_us = quiet_us.ok_or_else(|| format!("{name}: its end and its latency"))?;
        Ok((delay, quiet_us))
    });
    let (delay, quiet_us) = match read {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let waited = limit.and_then(|limit_us| passed(waiting, quiet_us, limit_us));
    let line = match waited {
        Ok(at_us) => {
            json!({"end_us": delay.end_us, "latency_ms": delay.latency_ms, "at_us": at_us})
        }
        Err(why) => return failed(&why),
    };
    match tagged(out, "QUIET", &line.to_string()) {
        Ok(()) => 0,
        Err(error) => failed(&format!("standard output: {:?}", error.kind())),
    }
}
