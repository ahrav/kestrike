//! Which host owns behind a transfer whose store write was refused or gave no answer, and what that asks of the two starts
//! behind it.
//!
//! `resolve` runs on the second host over the copy of the former's store, beside the former's record of the handoff. It reads
//! the shard record, names the host that the record names owner and leaves that in `cell-handoff-resolved.<ordinal>`, under
//! the ordinal of this host's next start. It starts nothing.
//!
//! ONE-OWNER: the shard record alone decides. It has to be what a refused or a landed transfer of the former's tenure leaves
//! ([`landed`]), or `resolve` names nobody. The word of the fault is no input here.
//!
//! LEFT-STORE: the copy is the store that the former left, file for file by the former's record. A copy that was taken
//! between the designation and the former's drain has the form of a refused transfer as well. The second host's start is held
//! to the files that `resolve` read.
//!
//! OTHER-WAITS: the start of the host that does not own has to end refused as waiting ([`Wait`]). That start then exits 0,
//! and every other end of it exits 1, a start that serves among them. So does its host's `stop`.
//!
//! Limit: the start's exit does not tell a refused open whose `OPEN` line was not printed, or stood behind the limit, from
//! one that was printed in time.

use std::io::ErrorKind;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::super::super::cell::binding::{Host as Machine, OwnerLock, WAITS};
use super::super::super::cell::commands::{self, Var, pinned, told};
use super::super::super::cell::exercise::{
    ending, last_start, opening, ordinals, record_name, reserved,
};
use super::super::super::cell::inputs::Base;
use super::super::super::cell::measure::{marked, tagged};
use super::super::super::cell::owner::{FORM, Opened};
use super::super::super::cell::state;
use super::super::super::cell::tools::Printed;
use super::super::super::cell::units::STOP_RULE;
use super::super::commands::launched_start;
use super::super::instants::{line, recorded};
use super::super::successor;
use super::check::{handed, worded};
use super::commands::{Cut, exited, unmet};
use super::faults::Instant;
use super::records::{ASK, Ask, File, HANDOFF, Handoff, files, landed};
use super::standby;
use crate::failover::records::{ShardRecord, VolumeRecord};
use crate::soak::store::HOST;
use crate::storage::store::Key;

/// The kind of the name of `resolve`'s record.
pub(super) const RESOLVED: &str = "handoff-resolved";

/// What `resolve` read. `session` is the former's tenure and `store` lists the copy's files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Resolved {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    pub(super) owner: u64,
    pub(super) instance: String,
    generation: u64,
    attempts: u32,
    session: u64,
    store: Vec<File>,
}

/// `resolved` names the owner of the store of `lock` in the state directory of `base` and publishes its record. `former` is
/// the former's record of its handoff.
///
/// # Errors
///
/// A store that does not read, one that is not the former's, and one whose shard record no transfer left. The ordinal
/// `u64::MAX` as the last start's.
pub(super) fn resolved(
    base: &Base,
    lock: &crate::bind::OwnerLock,
    former: &Handoff,
) -> Result<Resolved, String> {
    let last = last_start(&base.state).map_err(|error| format!("{:?}", error.kind()))?;
    let ordinal = (last.checked_add(1)).ok_or("the cycle's starts are past u64")?;
    let (mut client, shard) = crate::soak::store::reconciler_client(lock)?;
    let store = files(&base.state)?;
    if former.left.as_ref().is_none_or(|left| left.store != store) {
        return Err("the copy is another store than the one that the former left".to_owned());
    }
    let read = client.read::<ShardRecord>(Key::Shard(shard));
    let record = *read
        .map_err(|error| format!("the shard record: {error:?}"))?
        .value();
    landed(&record, former.of.session)?;
    let read = client.read::<VolumeRecord>(Key::Volume(record.active));
    let volume = read.map_err(|error| format!("the volume record: {error:?}"))?;
    let bound = (volume.value().latest(record.owner)).and_then(|(_, event)| event.instance);
    let instance = bound.ok_or("the volume record binds no instance of the owner")?;
    let resolved = Resolved {
        form: FORM,
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal,
        owner: record.owner.get(),
        instance: instance.as_str().to_owned(),
        generation: record.generation.get(),
        attempts: record.attempts,
        session: former.of.session,
        store,
    };
    let name = record_name(RESOLVED, resolved.ordinal);
    state::publish(&base.state, &name, line(&resolved).as_bytes())
        .map_err(|error| format!("{name}: {:?}", error.kind()))?;
    Ok(resolved)
}

fn resolving(var: Var<'_>) -> Result<(), Cut> {
    let refused = |why: String| (2, why);
    let by = (0, (commands::own_euid(), &Machine::system()));
    let exercise = worded(var, |var| commands::stated_as(var, by)).map_err(refused)?;
    let (open, _) = (exercise.peer.as_ref())
        .ok_or_else(|| refused("resolve takes the peer's records as the check does".to_owned()))?;
    let held = commands::state_held(&exercise.base.state, by.0).map_err(refused)?;
    let base = Base {
        state: pinned(&held),
        ..exercise.base
    };
    let (_, former) = handed(open, &base).map_err(refused)?;
    let lock = OwnerLock::acquire(&base.state)
        .map_err(|error| refused(super::super::authority::unlocked(error.kind())))?;
    // The record and its staging name.
    reserved(&base.state, "handoff_resolve", 2).map_err(refused)?;
    let resolved = resolved(&base, &lock.0, &former).map_err(unmet)?;
    tagged(&mut Printed, "RESOLVE", line(&resolved).trim_end())
        .map_err(|error| unmet(format!("standard output: {:?}", error.kind())))
}

pub(in super::super) fn resolve_command(var: Var<'_>) -> i32 {
    exited(resolving(var))
}

/// The record of `kind` of the newest start of `base`'s host up to `last` that left one. A start whose bind was refused
/// leaves none, and the caller may ask it again under the next ordinal. It reads one record, however far the ordinals of two
/// stand apart.
///
/// # Errors
///
/// A record that does not read, and a name of `kind` that no record has.
fn newest<T: DeserializeOwned + Serialize>(
    base: &Base,
    kind: &str,
    last: u64,
) -> Result<Option<T>, String> {
    let listed = ordinals(&base.state, kind);
    let listed = listed.map_err(|error| format!("the {kind} records: {:?}", error.kind()))?;
    let Some(ordinal) = listed.into_iter().filter(|of| *of <= last).max() else {
        return Ok(None);
    };
    let record = recorded::<T>(&base.state, kind, ordinal, base)?;
    let gone = || record_name(kind, ordinal) + " was listed and its read found no record";
    record.map(Some).ok_or_else(gone)
}

/// The handoff of `base`'s host ahead of the start `ordinal` that was asked for with a fault, with that fault, if one was.
///
/// # Errors
///
/// A record that does not read, and a handoff that the command did not see to its end: the ask alone does not show that the
/// transfer took the fault, or which host the store then names.
pub(super) fn faulted(base: &Base, ordinal: u64) -> Result<Option<(Handoff, Instant)>, String> {
    let ask = newest::<Ask>(base, ASK, ordinal.saturating_sub(1))?;
    let Some((of, transfer)) = ask.and_then(|ask| Some((ask.of, ask.transfer?))) else {
        return Ok(None);
    };
    let handoff = recorded::<Handoff>(&base.state, HANDOFF, of.ordinal, base)?;
    let ended = handoff.filter(|handoff| handoff.of == of && handoff.left.is_some());
    let unended = || format!("the handoff of start {} has no end on record", of.ordinal);
    Ok(Some((ended.ok_or_else(unended)?, transfer)))
}

/// How the start of a host that does not own has to be refused.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Wait {
    /// The first host's, whose store names the second host the owner.
    Former,
    /// The second host's as the named standby, over the store of these files. The gated owner ends that wait at its first
    /// view period.
    Standby(Vec<File>),
}

impl Wait {
    pub(super) fn code(&self) -> &'static str {
        match self {
            Self::Former => WAITS,
            Self::Standby(_) => "Exit::Stopped",
        }
    }
}

/// How the start `ordinal` of `base`'s host has to be refused, or `None` for a start that has to serve. The first host
/// waits behind a transfer that committed with no answer, since the store then names the second host. The second host waits
/// where its `resolve` named the first.
///
/// # Errors
///
/// A record that does not read, the refusal of [`faulted`], and a record of `resolve` that names neither host.
pub(super) fn waits(base: &Base, ordinal: u64) -> Result<Option<Wait>, String> {
    if faulted(base, ordinal)?.is_some_and(|(_, fault)| fault.lands()) {
        return Ok(Some(Wait::Former));
    }
    match newest::<Resolved>(base, RESOLVED, ordinal)? {
        None => Ok(None),
        Some(resolved) if resolved.owner == successor::host().get() => Ok(None),
        Some(resolved) if resolved.owner == HOST => Ok(Some(Wait::Standby(resolved.store))),
        Some(resolved) => Err(format!("resolve names host {}", resolved.owner)),
    }
}

/// `waited` holds the start `ordinal` to the refusal of `wait`. The second host's code is also that of an owner which was
/// stopped ahead of its open, so its start has to have found the store of the wait and named no former.
///
/// # Errors
///
/// How the start opened.
fn waited(base: &Base, ordinal: u64, wait: &Wait) -> Result<(), String> {
    let open = opening(&base.state, ordinal, base)?;
    let (open, _) = open.ok_or_else(|| record_name("open", ordinal) + " is absent")?;
    let code = wait.code();
    if (open.open, open.reason_code.as_str()) != (Opened::Refused, code) {
        return Err(format!(
            "start {ordinal} opened {} with {}, where the other host owns and it has to be refused with {code}",
            open.open.word(),
            open.reason_code,
        ));
    }
    if let Wait::Standby(store) = wait {
        let own = standby::stated(base, ordinal, &open)?;
        if own.former.is_some() || own.carried != *store {
            return Err(format!(
                "start {ordinal} did not wait as the standby over the store that resolve read"
            ));
        }
    }
    Ok(())
}

/// `returned` finds no mappings record in the state directory `dir`, which the release of the device removes, and no mark of
/// `boot`, which a stop of the driver that is not proven leaves. It does not show that the kernel's node of the device came
/// back.
///
/// # Errors
///
/// The record or the mark that stands, and an absent boot id.
pub(super) fn returned(dir: &Path, boot: Option<&str>) -> Result<(), String> {
    match dir.join("mappings").symlink_metadata() {
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(format!("the mappings record: {:?}", error.kind())),
        Ok(_) => return Err("a mappings record stands".to_owned()),
    }
    marked(dir, boot.ok_or("the host's boot id is unreadable")?)
}

/// The boot id of this host.
pub(super) fn booted() -> Option<String> {
    let read = Machine::system().instance_and_boot();
    read.map(|(_, boot)| boot)
}

/// The exit of the start behind the ordinal `before`, whose launch returned `exit` (OTHER-WAITS). The host is the second one
/// where `second`, and `boot` is its boot id.
///
/// A second host that serves is held to its own record of the store that it found, which names a former for a landed
/// transfer alone. So a start that served as the named standby fails where the record of `resolve` is lost as well.
pub(super) fn judged(
    exit: i32,
    base: &Base,
    before: u64,
    (second, boot): (bool, Option<&str>),
) -> i32 {
    let ordinal = before.saturating_add(1);
    let held = match waits(base, ordinal) {
        Ok(None) if exit != 0 || !second => return exit,
        Ok(None) => opening(&base.state, ordinal, base)
            .and_then(|open| open.ok_or_else(|| record_name("open", ordinal) + " is absent"))
            .and_then(|(open, _)| standby::stated(base, ordinal, &open).map(drop)),
        Ok(Some(wait)) => launched_start(&base.state, before)
            .and_then(|ordinal| waited(base, ordinal, &wait))
            .and_then(|()| returned(&base.state, boot)),
        Err(why) => Err(why),
    };
    match held {
        Ok(()) => 0,
        Err(why) => {
            told(format_args!("the start behind the handoff: {why}"));
            exit.max(1)
        }
    }
}

/// The rule of the handoff's `stop` over the cell's own `exit` (OTHER-WAITS). The cell's exits 1 behind a refused start. A
/// refusal that the handoff's outcome asks for is 0 here, behind that start's own failed end record. The cell's `stop` calls
/// this under its lifecycle lock and in its held directory, and every other cause of its exit 1 stands: a unit that stayed or
/// that it had to end itself, a device that did not come back, and a mark of an unproven stop.
fn stopping(base: &Base, exit: i32, ended_now: bool) -> Result<i32, String> {
    let last = last_start(&base.state).map_err(|error| format!("{:?}", error.kind()))?;
    let Some(wait) = waits(base, last)? else {
        return Ok(exit);
    };
    waited(base, last, &wait)?;
    match ending(&base.state, last, base)? {
        Some((1, false)) => Ok(i32::from(ended_now)),
        _ => Err(format!("start {last} left no failed end record")),
    }
}

/// Runs `stop` with the rule of [`stopping`].
pub(super) fn ruled<T>(stop: impl FnOnce() -> T) -> T {
    STOP_RULE.set(Some(stopping));
    let ran = stop();
    STOP_RULE.set(None);
    ran
}

pub(in super::super) fn stop_command(var: Var<'_>) -> i32 {
    ruled(|| commands::stop_command(var))
}
