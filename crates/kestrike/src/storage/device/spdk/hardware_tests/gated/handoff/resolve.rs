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
//! between the designation and the former's drain has the form of a refused transfer as well. Each host's start is held to
//! the same files: the first one's to those of its own record, the second one's to those that `resolve` read.
//!
//! OTHER-WAITS: the start of the host that does not own has to end refused as waiting ([`Role`]). Where its launch made that
//! start, it exits 0 if the launch knows of no failed or late print of its `OPEN` line and of no fault as it hands the
//! device back, and 1 behind every other end, a start that serves among them. A launch that made no start keeps its own
//! exit, 2 of a use error among them. Its host's `stop` reads the records: it asks for that refusal and a failed end
//! record, beside the conditions of the cell's own `stop`. It certifies neither what the start printed nor how the start
//! exited, since no record states either.
//!
//! TRUSTED: the records are taken as the cell wrote them under its locks. One that was altered or taken away by hand is
//! found only where a check names it.
//!
//! Limit: the start holds no reading of a clock against the `OPEN` line that it wrote. A line whose write ended behind the
//! limit can leave the exit at 0, so the caller holds the step to the line and its time.

use std::io::ErrorKind;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::super::super::cell::binding::{Host as Machine, OwnerLock, WAITS};
use super::super::super::cell::commands::{self, LaunchEnd, Var, exit_told, pinned, told};
use super::super::super::cell::exercise::{
    ending, last_start, opening, ordinals, record_name, reserved, started,
};
use super::super::super::cell::inputs::Base;
use super::super::super::cell::owner::{FORM, Opened};
use super::super::super::cell::rules::Opening;
use super::super::super::cell::state;
use super::super::super::cell::tools::Printed;
use super::super::super::cell::units::STOP_RULE;
use super::super::instants::{line, recorded};
use super::super::successor;
use super::check::{handed, worded};
use super::commands::{Cut, printed, unmet};
use super::faults::Instant;
use super::records::{File, HANDOFF, Handoff, files, landed};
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
/// the former's record of its handoff, and `instance` is this host's own. The files are read ahead of the store client's
/// opening, which can remove a leftover staging entry.
///
/// # Errors
///
/// A host that is not the standby which the former named. A store that does not read, one that is not the former's, and one
/// whose shard record no transfer left. The ordinal `u64::MAX` as the last start's.
pub(super) fn resolved(
    base: &Base,
    lock: &crate::bind::OwnerLock,
    former: &Handoff,
    instance: &str,
) -> Result<Resolved, String> {
    if former.standby != instance {
        return Err(format!(
            "this host is {instance}, and the former named the standby {}",
            former.standby
        ));
    }
    let last = last_start(&base.state).map_err(|error| format!("{:?}", error.kind()))?;
    let ordinal = (last.checked_add(1)).ok_or("the cycle's starts are past u64")?;
    let store = files(&base.state)?;
    if former.left.as_ref().is_none_or(|left| left.store != store) {
        return Err("the copy is another store than the one that the former left".to_owned());
    }
    let (mut client, shard) = crate::soak::store::reconciler_client(lock)?;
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

fn resolving(var: Var<'_>) -> Result<String, Cut> {
    let refused = |why: String| (2, why);
    let machine = Machine::system();
    let by = (0, (commands::own_euid(), &machine));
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
    let own = machine.instance_and_boot();
    let (instance, _) = own.ok_or_else(|| refused("the host's instance is unread".to_owned()))?;
    let resolved = resolved(&base, &lock.0, &former, &instance).map_err(unmet)?;
    Ok(line(&resolved).trim_end().to_owned())
}

pub(in super::super) fn resolve_command(var: Var<'_>) -> i32 {
    printed(&mut Printed, "RESOLVE", resolving(var))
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

/// The handoff of `base`'s host ahead of the start `ordinal` whose transfer took a fault, with that fault, if one did. The
/// record of the handoff states it once the command saw the end.
///
/// # Errors
///
/// A record that does not read, and a handoff that the command did not see to its end: that does not show which host the
/// store then names.
pub(super) fn faulted(base: &Base, ordinal: u64) -> Result<Option<(Handoff, Instant)>, String> {
    let Some(handoff) = newest::<Handoff>(base, HANDOFF, ordinal.saturating_sub(1))? else {
        return Ok(None);
    };
    let of = handoff.of.ordinal;
    let left = handoff.left.as_ref();
    let left = left.ok_or_else(|| format!("the handoff of start {of} has no end on record"))?;
    Ok(left.transfer.map(|fault| (handoff, fault)))
}

/// The code of a start that waited as the named standby, whose wait the gated owner ends at its first view period.
const STANDS_BY: &str = "Exit::Stopped";

/// The part that a host's records give its start behind a fault: the store that it has to find, and the code of its refusal
/// where the other host owns.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Role {
    store: Vec<File>,
    pub(super) waits: Option<&'static str>,
}

/// The part of the start `ordinal` of `base`'s host, or `None` for a start behind no fault. The first host waits behind a
/// transfer that committed with no answer, since the store then names the second host. The second host waits where its
/// `resolve` named the first.
///
/// # Errors
///
/// A record that does not read, the refusal of [`faulted`], and a record of `resolve` that names neither host.
pub(super) fn role(base: &Base, ordinal: u64) -> Result<Option<Role>, String> {
    if let Some((handoff, fault)) = faulted(base, ordinal)? {
        let store = handoff.left.map(|left| left.store).unwrap_or_default();
        let waits = fault.lands().then_some(WAITS);
        return Ok(Some(Role { store, waits }));
    }
    let Some(resolved) = newest::<Resolved>(base, RESOLVED, ordinal)? else {
        return Ok(None);
    };
    let waits = match resolved.owner {
        HOST => Some(STANDS_BY),
        owner if owner == successor::host().get() => None,
        owner => return Err(format!("resolve names host {owner}")),
    };
    let store = resolved.store;
    Ok(Some(Role { store, waits }))
}

fn opened(base: &Base, ordinal: u64) -> Result<Opening, String> {
    let open = opening(&base.state, ordinal, base)?;
    open.map(|(open, _)| open)
        .ok_or_else(|| record_name("open", ordinal) + " is absent")
}

/// `waited` holds the start `ordinal` to a refusal with the code `code`. The second host's code is also that of an owner
/// which was stopped ahead of its open, so its own record has to state the product's wait, over `store` and with no former.
///
/// # Errors
///
/// How the start opened.
fn waited(base: &Base, ordinal: u64, (code, store): (&str, &[File])) -> Result<(), String> {
    let open = opened(base, ordinal)?;
    if (open.open, open.reason_code.as_str()) != (Opened::Refused, code) {
        return Err(format!(
            "start {ordinal} opened {} with {}, where the other host owns and it has to be refused with {code}",
            open.open.word(),
            open.reason_code,
        ));
    }
    if code == STANDS_BY {
        let own = standby::stated(base, ordinal, &open)?;
        if !own.waited || own.former.is_some() || own.carried != store {
            return Err(format!(
                "start {ordinal} did not wait as the standby over the store that resolve read"
            ));
        }
    }
    Ok(())
}

/// `returned` finds no mappings record in the state directory of `lock`, which the release of the device removes, and no
/// mark of `boot`, at its own name or set aside, which a stop of the driver that is not proven leaves. It does not show
/// that the kernel's node of the device came back.
///
/// # Errors
///
/// The record or the mark that stands, and an absent boot id.
pub(super) fn returned(lock: &crate::bind::OwnerLock, boot: Option<&str>) -> Result<(), String> {
    let mappings = lock.directory().anchored().join("mappings");
    match mappings.symlink_metadata() {
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(format!("the mappings record: {:?}", error.kind())),
        Ok(_) => return Err("a mappings record stands".to_owned()),
    }
    let boot = boot.ok_or("the host's boot id is unreadable")?;
    (lock.unmarked_boot(Some(boot))).map_err(|refusal| format!("a custody mark stands: {refusal}"))
}

/// The boot id of this host.
pub(super) fn booted() -> Option<String> {
    let read = Machine::system().instance_and_boot();
    read.map(|(_, boot)| boot)
}

/// The start of `base`'s cycle that a launch made, which began at the clock's reading `first`, or `None` for a launch that
/// made none. A launch states that reading in its start's record, so the last start of another launch is none of its own.
///
/// # Errors
///
/// A start history or a start record that does not read.
pub(super) fn made(base: &Base, first: Option<u64>) -> Result<Option<u64>, String> {
    let last = last_start(&base.state).map_err(|error| format!("{:?}", error.kind()))?;
    if last == 0 {
        return Ok(None);
    }
    let own = Some(started(&base.state, last, base)?.monotonic_us) == first;
    Ok(own.then_some(last))
}

/// What a start command knows of its launch: the start that it [`made`], whether its host is the second one, the store as it
/// stood ahead of the launch, and its look for the device's return, which it takes behind a wait.
pub(super) struct Start<'s> {
    pub(super) made: Result<Option<u64>, String>,
    pub(super) second: bool,
    pub(super) found: Result<Vec<File>, String>,
    pub(super) returned: &'s dyn Fn() -> Result<(), String>,
}

/// The exit of the start `start`, whose launch ended with `exit` (LEFT-STORE, OTHER-WAITS). `alone` says that the launch
/// ended at a refused open and gave no reason beside it: it knows of no failed or late print of the `OPEN` line, and the
/// unwind met no fault.
///
/// A second host that serves is held to its own record of the store that it found, which names a former for a landed
/// transfer alone. So a start that served as the named standby fails where the record of `resolve` is lost as well.
///
/// # Errors
///
/// What stands against the part that the host's records give the start.
fn held((exit, alone): (i32, bool), base: &Base, start: &Start<'_>) -> Result<i32, String> {
    let Some(ordinal) = start.made.clone()? else {
        return match exit {
            0 => Err("the launch left no start of its own".to_owned()),
            exit => Ok(exit),
        };
    };
    let role = role(base, ordinal)?;
    if role
        .as_ref()
        .is_some_and(|role| start.found.as_ref() != Ok(&role.store))
    {
        return Err(format!(
            "start {ordinal} found another store than the former left"
        ));
    }
    if let Some((code, store)) = role
        .as_ref()
        .and_then(|role| Some((role.waits?, &role.store)))
    {
        waited(base, ordinal, (code, store))?;
        (start.returned)()?;
        return match alone {
            true => Ok(0),
            false => Err(format!(
                "the launch of start {ordinal} failed beside its refused open"
            )),
        };
    }
    if exit == 0 && start.second {
        let own = standby::stated(base, ordinal, &opened(base, ordinal)?)?;
        if role.is_some_and(|role| own.carried != role.store) {
            return Err(format!(
                "start {ordinal} opened another store than resolve read"
            ));
        }
    }
    Ok(exit)
}

/// The exit that [`held`] gives, or 1 for a start that it refuses. It tells the reasons that the launch handed over.
pub(super) fn judged(ended: LaunchEnd, base: &Base, start: &Start<'_>) -> i32 {
    let alone = ended.as_ref().is_err_and(Vec::is_empty);
    let exit = exit_told(ended);
    held((exit, alone), base, start).unwrap_or_else(|why| {
        told(format_args!("the start behind the handoff: {why}"));
        exit.max(1)
    })
}

/// The rule of the handoff's `stop` over the cell's own `exit` (OTHER-WAITS). The cell's exits 1 behind a refused start. A
/// refusal that the handoff's outcome asks for is 0 here, behind that start's own failed end record. The cell's `stop` calls
/// this under its lifecycle lock and in its held directory, and every other cause of its exit 1 stands: a unit that stayed or
/// that it had to end itself, a device that did not come back, and a mark of an unproven stop.
fn stopping(base: &Base, exit: i32, ended_now: bool) -> Result<i32, String> {
    let last = last_start(&base.state).map_err(|error| format!("{:?}", error.kind()))?;
    let role = role(base, last)?;
    let Some((code, store)) = role
        .as_ref()
        .and_then(|role| Some((role.waits?, &role.store)))
    else {
        return Ok(exit);
    };
    waited(base, last, (code, store))?;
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
