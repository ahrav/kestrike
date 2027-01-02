//! The commands of a planned handoff, which the gated cases `handoff`, `handoff_start` and `handoff_successor` and the two
//! units' cases run.
//!
//! `handoff` runs on the first host behind the `fill`. It exits 0 behind its line once the transfer landed and the former's
//! unit is gone, so the store can then be carried to the second host with no writer left. Where it was given a fault for the
//! transfer's store write, it does so once that fault was taken and the former ended with the fault's own cause
//! ([`super::faults`]). It exits 2 for a word it cannot take and for a state directory or a last start that it refuses. It
//! exits 1 with no line where that state does not come inside its limit, where the owner refused the ask or ended
//! otherwise, where a faulted owner did not hand its device back, and where the ledger has another writer.
//!
//! LEDGER-HELD: `handoff` reads the ledger's last row under the ledger's lock and holds the lock until it has published
//! the record of the handoff for the second time, ahead of its line. So the row is the last act that the former
//! acknowledged ahead of the request, and no `fill` adds one ahead of the withdrawal.

use std::any::Any;
use std::cell::Cell;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::super::super::cell::binding::{Host, OwnerLock};
use super::super::super::cell::commands::{self, Var, last_open_line, own_euid, pinned, told};
use super::super::super::cell::exercise::{
    EndStated, Exercise, ending_stated, record_name, reserved,
};
use super::super::super::cell::inputs::{Base, Reader};
use super::super::super::cell::ledger::Book;
use super::super::super::cell::measure::{clock_us, inside, tagged};
use super::super::super::cell::state;
use super::super::super::cell::tools::{Printed, sha256_of};
use super::super::super::cell::units::{Systemd, Units, prefix};
use super::super::commands::{self as gated, usage};
use super::super::crash::{ASK_AGAIN, Timing, window};
use super::super::instants::{INSTANT, POINT, line, recorded};
use super::super::successor::Succeeding;
use super::super::takeover::TAKEOVER;
use super::faults::{Instant, TAKEN, Taken};
use super::records::{ASK, Ask, HANDOFF, Handoff, Left, Of, Row, files, landed, rows_sha256};
pub(in super::super) use super::resolve::{resolve_command, stop_command};
use super::tenure::arming;
use super::{limits, resolve, standby};
use crate::failover::attachments::InstanceId;
use crate::failover::records::ShardRecord;
use crate::storage::store::Key;

/// The short name of the variable that names the second host's instance to `handoff`.
pub(super) const STANDBY: &str = "STANDBY_INSTANCE";

/// The state-directory entries that the ask, the owner's record and the fault's record add, and the staging name of the one
/// that is being published: no two are published at once.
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

/// What a read of the store gives once no owner holds it: the shard record, and what holds the owner's lock until the
/// handoff's record is published.
pub(super) type Stored = (ShardRecord, Box<dyn Any>);

/// What `handoff` reads of the host beside the state directory, the cycle's units and [`Stored`], and what it runs behind
/// the open that it accepted, told nothing, and behind each look of its wait for the owner's record, told whether one stood.
/// It runs nothing behind the last read, which follows the unit's end. Each turn of the wait takes what the end record
/// states by one call of [`EndReader`].
pub(super) type Seams<'s> = (
    &'s mut dyn Units,
    &'s dyn Fn(&Path) -> Result<Stored, String>,
    &'s dyn Fn(Option<bool>),
    &'s EndReader<'s>,
);

/// What the end record of a start in a state directory states, as [`ending_stated`] reads it.
pub(super) type EndReader<'s> = dyn Fn(&Path, u64, &Base) -> Result<Option<EndStated>, String> + 's;

/// The owner lock of the state directory `dir`, which no owner holds any more.
fn locked(dir: &Path) -> Result<OwnerLock, String> {
    OwnerLock::acquire(dir).map_err(|error| super::super::authority::unlocked(error.kind()))
}

/// `stored` reads the shard record of the store of `lock`. Where the owner was given a fault, `faulted` holds this host's
/// boot id, and the device has to be handed back ([`resolve::returned`]): a clean end states that by itself, and a faulted
/// owner's end is never clean.
pub(super) fn stored(
    lock: &crate::bind::OwnerLock,
    faulted: Option<Option<&str>>,
) -> Result<ShardRecord, String> {
    if let Some(boot) = faulted {
        resolve::returned(lock, boot)?;
    }
    let (mut client, shard) = crate::soak::store::reconciler_client(lock)?;
    let read = client.read::<ShardRecord>(Key::Shard(shard));
    read.map(|read| *read.value())
        .map_err(|error| format!("the shard record: {error:?}"))
}

/// The state directory's owner, the standby's instance, and the fault of the transfer's write where one is given.
pub(super) type By<'b> = (u32, &'b str, Option<Instant>);

/// `asked` asks the owner of the cycle's last start for the transfer to the instance `standby` and waits for its end: the
/// landed transfer's clean one, or that of the fault `transfer`.
fn asked(
    exercise: &Exercise,
    (owner, standby, transfer): By<'_>,
    (units, store, looked, ending): Seams<'_>,
    (clock, pause): Timing<'_>,
) -> Result<String, Cut> {
    let refused = |why: String| (2, why);
    let held = commands::state_held(&exercise.base.state, owner).map_err(refused)?;
    let mut exercise = exercise.clone();
    exercise.base.state = pinned(&held);
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let limit_us = window(clock, base.limit_s).map_err(unmet)?;
    let workload = commands::admitted_workload(&exercise).map_err(refused)?;
    let (ordinal, open, [started, opened]) =
        last_open_line(&exercise, &workload).map_err(refused)?;
    looked(None);
    let opened: Option<Value> = serde_json::from_str(&opened).ok();
    let launch = opened.and_then(|open| Some(open.get("launch")?.as_str()?.to_owned()));
    let accepted = || unmet(format!("the open of start {ordinal} was refused"));
    let session = open.session.ok_or_else(accepted)?;
    let of = Of::of_record(base, ordinal, (sha256_of(started.as_bytes()), session));
    reserved(dir, "handoff", RESERVE).map_err(refused)?;

    let opened = Book::open(dir, &exercise.header()).map_err(unmet)?;
    let (ledger, _held) = opened.ok_or_else(|| unmet("the cycle has no ledger".to_owned()))?;
    let (_, filled) = commands::patterned(&exercise, &workload).map_err(refused)?;
    if !filled {
        return Err(refused("the cycle has no record of its fill".to_owned()));
    }
    let last = ledger.lines.last().filter(|line| line.session == session);
    let last = last.ok_or_else(|| unmet(format!("start {ordinal} acknowledged no act")))?;
    let standing = recorded::<Ask>(dir, ASK, ordinal, base).map_err(unmet)?;
    let ended_before = recorded::<Handoff>(dir, HANDOFF, ordinal, base).map_err(unmet)?;
    let ended_before = ended_before.is_some_and(|own| own.of == of && own.left.is_some());
    if ended_before || standing.is_some_and(|ask| ask.of == of) {
        return Err(unmet(format!("start {ordinal} was asked before")));
    }
    let limit = base.limit_s.saturating_mul(1_000_000);
    let ask = Ask {
        of,
        standby: standby.to_owned(),
        boundary: Row::from(last),
        limit_us: u32::try_from(limit).unwrap_or(u32::MAX),
        ends_us: limit_us,
        transfer,
    };
    let name = record_name(ASK, ordinal);
    state::publish(dir, &name, line(&ask).as_bytes())
        .map_err(|error| unmet(format!("{name}: {:?}", error.kind())))?;

    loop {
        let answer = recorded::<Handoff>(dir, HANDOFF, ordinal, base).map_err(unmet)?;
        let answer = answer.filter(|answer| answer.of == ask.of);
        looked(Some(answer.is_some()));
        if let Some(why) = answer.and_then(|answer| answer.refused) {
            return Err(unmet(format!("the owner sent no request: {why}")));
        }
        let live = units.active(&prefix(base), limit_us).map_err(unmet)?;
        let end = ending(dir, ordinal, base).map_err(unmet)?;
        // An end that names another launch than the accepted open does, or none beside an open that names one, is no end of
        // this start. The owner's own can still take its place while a unit of the cycle runs.
        let (end, other) = match end {
            Some(end) if end.3 != launch => (None, Some(end)),
            end => (end, None),
        };
        let whose = match &other {
            None => String::new(),
            Some((.., Some(id))) => format!("; its end record is another launch's, {id}"),
            Some(_) => "; its end record names no launch, and its open names one".to_owned(),
        };
        let own = end
            .as_ref()
            .is_some_and(|(status, clean, caused, _)| match transfer {
                None => (*status, *clean) == (0, true),
                Some(fault) => caused.as_deref() == Some(fault.cause()),
            });
        if !inside(clock(), limit_us) {
            return Err(unmet(format!(
                "start {ordinal} was not seen ended behind its transfer inside the limit{whose}"
            )));
        }
        if own && live.is_empty() {
            break;
        }
        // The units were listed ahead of the end record, so a record behind a gone unit is final. A clean end that a live
        // owner has still to confirm reads as status 1, and is no fault's end.
        let pending = match end {
            None => true,
            Some((1, true, ..)) => transfer.is_none(),
            Some(_) => own,
        };
        if live.is_empty() || !pending {
            let said =
                |(status, _, caused, _): EndStated| caused.unwrap_or(format!("status {status}"));
            let said = end.or(other).map_or("no end record".to_owned(), said);
            return Err(unmet(format!(
                "start {ordinal} ended by another road than its transfer's: {said}{whose}"
            )));
        }
        pause(ASK_AGAIN);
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
    // No start opens the store between this read and the record that states what the owner left.
    let (record, _locked) = store(dir).map_err(unmet)?;
    if landed(&record, session).map_err(unmet)? != transfer.is_none_or(Instant::lands) {
        let outcome = transfer.map_or("landed", Instant::word);
        return Err(unmet(format!(
            "the shard record names the owner {}, which is not what {outcome} leaves",
            record.owner.get()
        )));
    }
    answer.left = Some(Left {
        transfer,
        store: files(dir).map_err(unmet)?,
        ledger_sha256: rows_sha256(&ledger, ledger.lines.len()),
        workload_sha256: sha256_of(&workload),
    });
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

/// The exit of a command that `ran` to the text of its line, which it prints behind `tag` with every lock let go: a stalled
/// reader of the line then holds no other command up.
pub(super) fn printed(out: &mut impl Write, tag: &str, ran: Result<String, Cut>) -> i32 {
    exited(ran.and_then(|line| {
        let printed = tagged(out, tag, &line);
        printed.map_err(|error| unmet(format!("standard output: {:?}", error.kind())))
    }))
}

/// `transfer` runs [`asked`] for the state directory of `owner` and prints its line.
pub(super) fn transfer(
    exercise: &Exercise,
    by: By<'_>,
    seams: Seams<'_>,
    timing: Timing<'_>,
    out: &mut impl Write,
) -> i32 {
    printed(out, "HANDOFF", asked(exercise, by, seams, timing))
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
    let boot = resolve::booted();
    let faulted = fault.map(|_| boot.as_deref());
    let store = |dir: &Path| {
        let lock = locked(dir)?;
        let record = stored(&lock.0, faulted)?;
        Ok::<Stored, String>((record, Box::new(lock)))
    };
    let seams: Seams<'_> = (&mut units, &store, &|_| (), &ending_stated);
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

/// Starts the gated owner of either host, whose unit runs the ignored case `case`. Behind a fault the start is held to the
/// part that its host's records give it ([`resolve::judged`]).
fn start_of(var: Var<'_>, case: &'static str) -> i32 {
    if let Err(why) = alone(var) {
        return usage(&why);
    }
    // The launch states this reading in the record of the start that it makes, and so tells it from another launch's.
    let first = Cell::new(None);
    let launched: gated::Launched<'_, Systemd> =
        &|var, held, binder, inputs, units, clocks, caller| {
            first.set(clocks.0.0);
            commands::launched(var, held, binder, inputs, units, clocks, caller)
        };
    let start = |var: Var<'_>, caller: (u32, (u32, &Host)), launch: gated::Launch<'_>| {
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
                let binder = Succeeding {
                    inner: binder,
                    case,
                    passed: Vec::new(),
                };
                let found = files(&base.state);
                let ended = launch(exercise, held, manifest, units, &binder, workload_sha256);
                let returned = || {
                    let boot = resolve::booted();
                    resolve::returned(&locked(&base.state)?.0, boot.as_deref())
                };
                let start = resolve::Start {
                    made: resolve::made(&base, first.get()),
                    second: case == SUCCESSOR_CASE,
                    found,
                    returned: &returned,
                };
                resolve::judged(ended, &base, &start)
            },
        )
    };
    gated::hosted_over(var, start, launched)
}

pub(in super::super) fn start_command(var: Var<'_>) -> i32 {
    start_of(var, OWNER_CASE)
}

pub(in super::super) fn successor_command(var: Var<'_>) -> i32 {
    start_of(var, SUCCESSOR_CASE)
}

/// The first host's owner, which takes a handoff's ask. The ask, the handoff's record and the fault's stay in the directory
/// that this owner entered, as the cell's own records do, whatever the configured path names later.
pub(in super::super) fn owner_command(var: Var<'_>) -> i32 {
    let read = alone(var).and_then(|()| Exercise::read(var));
    let read = read.and_then(|mut exercise| {
        let ordinal = Reader(var).number("ORDINAL")?;
        let limits = limits::stated(&exercise)?;
        let launch = (Reader(var).launch()?).ok_or_else(|| Reader::name("LAUNCH"))?;
        let held = commands::entered_state(&exercise.base.state, 0, &launch)?;
        exercise.base.state = pinned(&held);
        Ok((exercise.base, ordinal, limits, held))
    });
    let (base, ordinal, limits, _held) = match read {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let _armed = arming(&base, ordinal, limits);
    gated::owner_of(var, &gated::ebs)
}

pub(in super::super) fn successor_owner_command(var: Var<'_>) -> i32 {
    match alone(var) {
        Ok(()) => gated::owner_taking(var, &gated::ebs, Some(&standby::taking())),
        Err(why) => usage(&why),
    }
}
