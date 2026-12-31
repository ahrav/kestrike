//! The commands of a planned handoff, which the gated cases `handoff`, `handoff_start` and `handoff_successor` and the two
//! units' cases run.
//!
//! `handoff` runs on the first host behind the `fill`. It exits 0 behind its line once the transfer landed and the former's
//! unit is gone, so the store can then be carried to the second host with no writer left. Where it was given a fault for the
//! transfer's store write, it does so once that fault was taken and the former ended with the fault's own cause
//! ([`super::faults`]). It exits 2 for a word it cannot take and for a state directory or a last start that it refuses. It
//! exits 1 with no line where that state does not come inside its limit, where the owner refused the ask or ended
//! otherwise, and where the ledger has another writer.
//!
//! LEDGER-HELD: `handoff` reads the ledger's last row under the ledger's lock and holds the lock until it has published
//! the record of the handoff for the second time, ahead of its line. So the row is the last act that the former
//! acknowledged ahead of the request, and no `fill` adds one ahead of the withdrawal.

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use serde_json::json;

use super::super::super::cell::binding::{Host, OwnerLock};
use super::super::super::cell::commands::{self, Var, last_open, own_euid, pinned, told};
use super::super::super::cell::exercise::{
    Exercise, ended, ending, last_start, record_name, reserved,
};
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
use super::faults::{Instant, TAKEN, Taken};
use super::records::{ASK, Ask, HANDOFF, Handoff, Of, Row, files, stands};
pub(in super::super) use super::resolve::{resolve_command, stop_command};
use super::tenure::arming;
use super::{limits, resolve, standby};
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

pub(super) fn unmet(why: String) -> Cut {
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

/// What `handoff` reads of the host beside the state directory, the cycle's units and the shard record of the store once
/// no owner holds it, and what it runs behind each look of its wait for the owner's record, which is told whether one
/// stood. The last read, behind the unit's end, tells it nothing.
pub(super) type Seams<'s> = (
    &'s mut dyn Units,
    &'s dyn Fn(&Path) -> Result<ShardRecord, String>,
    &'s dyn Fn(bool),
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

/// The state directory's owner, the standby's instance, and the fault of the transfer's write where one is given.
pub(super) type By<'b> = (u32, &'b str, Option<Instant>);

/// `asked` asks the owner of the cycle's last start for the transfer to the instance `standby` and waits for its landing.
fn asked(
    exercise: &Exercise,
    (owner, standby, transfer): By<'_>,
    (units, store, looked): Seams<'_>,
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
        transfer,
    };
    let name = record_name(ASK, ordinal);
    state::publish(dir, &name, line(&ask).as_bytes())
        .map_err(|error| unmet(format!("{name}: {:?}", error.kind())))?;

    loop {
        let answer = recorded::<Handoff>(dir, HANDOFF, ordinal, base).map_err(unmet)?;
        let answer = answer.filter(|answer| answer.of == ask.of);
        looked(answer.is_some());
        if let Some(why) = answer.and_then(|answer| answer.refused) {
            return Err(unmet(format!("the owner sent no request: {why}")));
        }
        let live = units.active(&prefix(base), limit_us).map_err(unmet)?;
        let end = ending(dir, ordinal, base).map_err(unmet)?;
        let caused = ended(dir, ordinal, base).map_err(unmet)?;
        let caused = caused.and_then(|(cause, _)| cause);
        let own = match transfer {
            None => end == Some((0, true)),
            Some(fault) => caused.as_deref() == Some(fault.cause()),
        };
        if !inside(clock(), limit_us) {
            return Err(unmet(format!(
                "start {ordinal} was not seen ended behind its transfer inside the limit"
            )));
        }
        match end {
            Some(_) if own && live.is_empty() => break,
            // A clean end that is not final yet reads as status 1.
            Some(end) if !own && end != (1, true) => {
                let caused = caused.unwrap_or_else(|| format!("status {}", end.0));
                return Err(unmet(format!(
                    "start {ordinal} ended by another road than its transfer's: {caused}"
                )));
            }
            _ => pause(ASK_AGAIN),
        }
    }
    // The owner is gone, so its record is final. An earlier read can have come ahead of that record and its end alike.
    let answered = recorded::<Handoff>(dir, HANDOFF, ordinal, base).map_err(unmet)?;
    let same = |answer: &Handoff| {
        let asked = (&ask.of, &ask.standby, &ask.boundary);
        (&answer.of, &answer.standby, &answer.boundary) == asked && answer.refused.is_none()
    };
    let mut answer = answered
        .filter(same)
        .ok_or_else(|| unmet(format!("start {ordinal} ended with no request of this ask")))?;
    if let Some(transfer) = transfer {
        let taken = recorded::<Taken>(dir, TAKEN, ordinal, base).map_err(unmet)?;
        let of = ask.of.clone();
        if taken != Some(Taken { of, transfer }) {
            return Err(unmet(format!(
                "start {ordinal} took no {}",
                transfer.word()
            )));
        }
    }
    let record = store(dir).map_err(unmet)?;
    stands(&record, session, transfer != Some(Instant::Refused)).map_err(unmet)?;
    answer.store = Some(files(dir).map_err(unmet)?);
    let name = record_name(HANDOFF, ordinal);
    state::publish(dir, &name, line(&answer).as_bytes())
        .map_err(|error| unmet(format!("{name}: {:?}", error.kind())))?;
    let line = json!({
        "outcome": transfer.map_or("landed", Instant::word),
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
    by: By<'_>,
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
        Ok((exercise, standby, Instant::read(&Reader(var))?))
    });
    let (exercise, standby, fault) = match read {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let mut units = Systemd::new(exercise.base.limit_s);
    let timing: Timing<'_> = (&mut clock_us, &mut |pause: Duration| {
        std::thread::sleep(pause)
    });
    let seams: Seams<'_> = (&mut units, &stored, &|_| ());
    let by = (0, standby.as_str(), fault);
    transfer(&exercise, by, seams, timing, &mut Printed)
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

/// Starts the gated owner of either host, whose unit runs the ignored case `case`. Behind a refused or an unanswered
/// transfer the start of the host that does not own has to be refused ([`resolve::judged`]).
fn start_of(var: Var<'_>, case: &'static str) -> i32 {
    if let Err(why) = alone(var) {
        return usage(&why);
    }
    gated::hosted(var, |var, caller, launch| {
        let units = |base: &Base| Systemd::new(base.limit_s);
        gated::start_under(
            var,
            caller,
            units,
            |exercise, held, manifest, units, binder, workload_sha256| {
                let base = Base {
                    state: pinned(held),
                    ..exercise.base.clone()
                };
                let before = match last_start(&base.state) {
                    Ok(before) => before,
                    Err(error) => return usage(&format!("the start history: {:?}", error.kind())),
                };
                let binder = Succeeding {
                    inner: binder,
                    case,
                    passed: Vec::new(),
                };
                let exit = launch(exercise, held, manifest, units, &binder, workload_sha256);
                resolve::judged(exit, &base, before)
            },
        )
    })
}

pub(in super::super) fn start_command(var: Var<'_>) -> i32 {
    start_of(var, OWNER_CASE)
}

pub(in super::super) fn successor_command(var: Var<'_>) -> i32 {
    start_of(var, SUCCESSOR_CASE)
}

/// The first host's owner, which takes a handoff's ask.
pub(in super::super) fn owner_command(var: Var<'_>) -> i32 {
    let read = alone(var).and_then(|()| Exercise::read(var));
    let read = read.and_then(|exercise| Ok((exercise, Reader(var).number("ORDINAL")?)));
    let (exercise, ordinal) = match read {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let limits = match limits::stated(&exercise) {
        Ok(limits) => limits,
        Err(why) => return usage(&why),
    };
    let _armed = arming(&exercise.base, ordinal, limits);
    gated::owner_of(var, &gated::ebs)
}

pub(in super::super) fn successor_owner_command(var: Var<'_>) -> i32 {
    match alone(var) {
        Ok(()) => gated::owner_taking(var, &gated::ebs, Some(&standby::taking())),
        Err(why) => usage(&why),
    }
}
