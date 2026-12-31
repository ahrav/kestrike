//! The commands of a planned handoff, which the gated cases `handoff`, `handoff_start` and `handoff_successor` and the two
//! units' cases run.
//!
//! `handoff` runs on the first host behind the `fill`. It exits 0 behind its line once the transfer landed and the former's
//! unit is gone, so the store can then be carried to the second host with no writer left. It exits 2 for a word it cannot
//! take and for a state directory or a last start that it refuses. It exits 1 with no line where that state does not come
//! inside its limit, where the owner refused the ask or ended otherwise, and where the ledger has another writer.
//!
//! LEDGER-HELD: `handoff` reads the ledger's last row under the ledger's lock and holds the lock to its return. So the row
//! is the last act that the former acknowledged ahead of the request, and no `fill` adds one ahead of the withdrawal: a
//! `fill` that runs meanwhile is refused the ledger with the ledger's own word.

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use serde_json::json;

use super::super::super::cell::binding::{Host, OwnerLock};
use super::super::super::cell::commands::{self, Var, last_open, own_euid, pinned, told};
use super::super::super::cell::exercise::{Exercise, ending, last_start, record_name, reserved};
use super::super::super::cell::inputs::{Base, Reader};
use super::super::super::cell::ledger::Book;
use super::super::super::cell::measure::{clock_us, inside, tagged};
use super::super::super::cell::state;
use super::super::super::cell::tools::Printed;
use super::super::super::cell::units::{Systemd, Units, prefix};
use super::super::commands::{self as gated, usage};
use super::super::crash::{ASK_AGAIN, Timing, window};
use super::super::instants::{INSTANT, POINT, line, recorded};
use super::super::successor::Succeeding;
use super::super::takeover::TAKEOVER;
use super::records::{ASK, Ask, HANDOFF, Handoff, Of, Row, transferred};
use super::standby;
use super::tenure::arming;
use crate::failover::attachments::InstanceId;
use crate::failover::records::ShardRecord;
use crate::storage::store::Key;

/// The short name of the variable that names the second host's instance to `handoff`.
pub(super) const STANDBY: &str = "STANDBY_INSTANCE";

/// The state-directory entries that the ask and the owner's record add, with a staging name for each.
const RESERVE: usize = 4;

const OWNER_CASE: &str = "storage::device::spdk::hardware_tests::gated::commands::handoff_owner";
const SUCCESSOR_CASE: &str =
    "storage::device::spdk::hardware_tests::gated::commands::handoff_successor_owner";

/// How a command ends short of its line: the exit and the reason.
pub(super) type Cut = (i32, String);

fn unmet(why: String) -> Cut {
    (1, why)
}

/// The exit of a command that ended so, behind its reason.
pub(super) fn exited(ran: Result<(), Cut>) -> i32 {
    match ran {
        Ok(()) => 0,
        Err((2, why)) => usage(&why),
        Err((exit, why)) => {
            told(format_args!("{why}"));
            exit
        }
    }
}

/// What `handoff` reads of the host beside the state directory: the cycle's units, and the shard record of the store once
/// no owner holds it.
pub(super) type Seams<'s> = (
    &'s mut dyn Units,
    &'s dyn Fn(&Path) -> Result<ShardRecord, String>,
);

/// `stored` reads the shard record of the store in the state directory `dir` under that directory's owner lock.
fn stored(dir: &Path) -> Result<ShardRecord, String> {
    let lock =
        OwnerLock::acquire(dir).map_err(|error| super::super::authority::unlocked(error.kind()))?;
    let (mut client, shard) = crate::soak::store::reconciler_client(&lock.0)?;
    let read = client.read::<ShardRecord>(Key::Shard(shard));
    read.map(|read| *read.value())
        .map_err(|error| format!("the shard record: {error:?}"))
}

/// `asked` asks the owner of the cycle's last start for the transfer to the instance `standby` and waits for its landing.
fn asked(
    exercise: &Exercise,
    (owner, standby): (u32, &str),
    (units, store): Seams<'_>,
    (clock, pause): Timing<'_>,
) -> Result<String, Cut> {
    let refused = |why: String| (2, why);
    let held = commands::state_held(&exercise.base.state, owner).map_err(refused)?;
    let mut exercise = exercise.clone();
    exercise.base.state = pinned(&held);
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let limit_us = window(clock, base.limit_s).map_err(unmet)?;
    let workload = commands::admitted_workload(&exercise).map_err(refused)?;
    let (ordinal, open) = last_open(&exercise, &workload).map_err(refused)?;
    let accepted = || unmet(format!("the open of start {ordinal} was refused"));
    let session = open.session.ok_or_else(accepted)?;
    let unread = || refused(format!("{} does not read", record_name("start", ordinal)));
    let of = Of::own(base, ordinal, session).ok_or_else(unread)?;
    reserved(dir, "handoff", RESERVE).map_err(refused)?;

    let opened = Book::open(dir, &exercise.header()).map_err(unmet)?;
    let (ledger, _held) = opened.ok_or_else(|| unmet("the cycle has no ledger".to_owned()))?;
    let last = ledger.lines.last().filter(|line| line.session == session);
    let last = last.ok_or_else(|| unmet(format!("start {ordinal} acknowledged no act")))?;
    let standing = recorded::<Ask>(dir, ASK, ordinal, base).map_err(unmet)?;
    if standing.is_some_and(|ask| ask.of == of) {
        return Err(unmet(format!("start {ordinal} was asked before")));
    }
    let limit = base.limit_s.saturating_mul(1_000_000);
    let ask = Ask {
        of,
        standby: standby.to_owned(),
        boundary: Row::from(last),
        limit_us: u32::try_from(limit).unwrap_or(u32::MAX),
    };
    let name = record_name(ASK, ordinal);
    state::publish(dir, &name, line(&ask).as_bytes())
        .map_err(|error| unmet(format!("{name}: {:?}", error.kind())))?;

    let answered = loop {
        let answer = recorded::<Handoff>(dir, HANDOFF, ordinal, base).map_err(unmet)?;
        let answer = answer.filter(|answer| answer.of == ask.of);
        if let Some(why) = answer.as_ref().and_then(|answer| answer.refused.as_ref()) {
            return Err(unmet(format!("the owner sent no request: {why}")));
        }
        let end = ending(dir, ordinal, base).map_err(unmet)?;
        let live = units.active(&prefix(base), limit_us).map_err(unmet)?;
        if !inside(clock(), limit_us) {
            return Err(unmet(format!(
                "start {ordinal} was not seen ended behind its transfer inside the limit"
            )));
        }
        match end {
            Some((0, _)) if live.is_empty() => break answer,
            Some((_, false)) => {
                return Err(unmet(format!(
                    "start {ordinal} ended by no landed transfer"
                )));
            }
            _ => pause(ASK_AGAIN),
        }
    };
    let answer = answered
        .filter(|answer| (&answer.standby, &answer.boundary) == (&ask.standby, &ask.boundary))
        .ok_or_else(|| unmet(format!("start {ordinal} ended with no request of this ask")))?;
    let record = store(dir).map_err(unmet)?;
    transferred(&record, session).map_err(unmet)?;
    let line = json!({
        "outcome": "landed",
        "ordinal": ordinal,
        "session": session,
        "standby": answer.standby,
        "boundary": answer.boundary,
        "tries": answer.tries,
        "owner": record.owner.get(),
        "generation": record.generation.get(),
        "attempts": record.attempts,
    });
    Ok(line.to_string())
}

/// `transfer` runs [`asked`] for the state directory of `owner` and prints its line.
pub(super) fn transfer(
    exercise: &Exercise,
    by: (u32, &str),
    seams: Seams<'_>,
    timing: Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    exited(asked(exercise, by, seams, timing).and_then(|line| {
        let printed = tagged(out, "HANDOFF", &line);
        printed.map_err(|error| unmet(format!("standard output: {:?}", error.kind())))
    }))
}

pub(in super::super) fn handoff_command(var: Var<'_>) -> i32 {
    let read = commands::stated_as(var, (0, (own_euid(), &Host::system())));
    let read = read.and_then(|exercise| {
        let standby = Reader(var).text(STANDBY)?;
        let rule = "an instance ID, i- and 8 or 17 lowercase hexadecimal digits";
        let formed = InstanceId::new(&standby).is_some();
        Reader::held(STANDBY, &standby, rule, formed)?;
        Ok((exercise, standby))
    });
    let (exercise, standby) = match read {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let mut units = Systemd::new(exercise.base.limit_s);
    let timing: Timing<'_> = (&mut clock_us, &mut |pause: Duration| {
        std::thread::sleep(pause)
    });
    let seams: Seams<'_> = (&mut units, &stored);
    transfer(&exercise, (0, &standby), seams, timing, &mut Printed)
}

/// `alone` refuses a word that arms another exercise's hold or disk beside a handoff: each takes the owner's pass or its
/// driver for itself.
///
/// # Errors
///
/// The first such variable that is set, with its value.
pub(super) fn alone(var: Var<'_>) -> Result<(), String> {
    for short in [TAKEOVER, INSTANT, POINT] {
        if let Some(word) = Reader(var).set(short)?.filter(|word| !word.is_empty()) {
            let rule = "a planned handoff's start takes no such word";
            return Err(Reader::refused(short, &word, rule));
        }
    }
    Ok(())
}

/// `start_over` is the gated start of either host. The first host's unit runs the case `handoff_owner`, and the second
/// one's `handoff_successor_owner`, whose record it reads behind the launch ([`standby::succeeded`]).
pub(super) fn start_over<U: Units>(
    var: Var<'_>,
    second: bool,
    caller: (u32, (u32, &Host)),
    units: impl FnOnce(&Base) -> U,
    launch: gated::Launch<'_, U>,
) -> i32 {
    if let Err(why) = alone(var) {
        return usage(&why);
    }
    let case = match second {
        true => SUCCESSOR_CASE,
        false => OWNER_CASE,
    };
    gated::start_under(
        var,
        caller,
        units,
        |exercise, held, manifest, units, binder, workload_sha256| {
            let dir = pinned(held);
            let before = match last_start(&dir) {
                Ok(before) => before,
                Err(error) => return usage(&format!("the start history: {:?}", error.kind())),
            };
            let binder = Succeeding {
                inner: binder,
                case,
                passed: Vec::new(),
            };
            match launch(exercise, held, manifest, units, &binder, workload_sha256) {
                0 if second => {
                    let base = Base {
                        state: dir,
                        ..exercise.base.clone()
                    };
                    standby::succeeded(&base, before)
                }
                exit => exit,
            }
        },
    )
}

fn start_of(var: Var<'_>, second: bool) -> i32 {
    gated::hosted(var, |var, caller, launch| {
        let units = |base: &Base| Systemd::new(base.limit_s);
        start_over(var, second, caller, units, launch)
    })
}

pub(in super::super) fn start_command(var: Var<'_>) -> i32 {
    start_of(var, false)
}

pub(in super::super) fn successor_command(var: Var<'_>) -> i32 {
    start_of(var, true)
}

/// The two commands that only the exercise of a refused handoff takes. No build of this module runs that exercise.
pub(in super::super) fn resolve_command(_: Var<'_>) -> i32 {
    usage("handoff_resolve: this build runs no planned-handoff-refused")
}

pub(in super::super) fn stop_command(_: Var<'_>) -> i32 {
    usage("handoff_stop: this build runs no planned-handoff-refused")
}

/// The first host's owner, which takes a handoff's ask.
pub(in super::super) fn owner_command(var: Var<'_>) -> i32 {
    let read = alone(var).and_then(|()| Exercise::read(var));
    let read = read.and_then(|exercise| Ok((exercise, Reader(var).number("ORDINAL")?)));
    let (exercise, ordinal) = match read {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let _armed = arming(&exercise.base, ordinal);
    gated::owner_of(var, &gated::ebs)
}

pub(in super::super) fn successor_owner_command(var: Var<'_>) -> i32 {
    match alone(var) {
        Ok(()) => gated::owner_taking(var, &gated::ebs, Some(&standby::taking())),
        Err(why) => usage(&why),
    }
}
