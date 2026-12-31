//! Which host owns behind a transfer whose store write was refused or gave no answer, and what that asks of the two starts
//! behind it.
//!
//! `resolve` runs on the second host over the copy of the former's store. It reads the shard record, names the host that
//! the record names owner and leaves that in `cell-handoff-resolved.<ordinal>`, under the ordinal of this host's next
//! start. It starts nothing.
//!
//! ONE-OWNER: the shard record alone decides. It has to be what a refused or a landed transfer of its own checkpoint's
//! tenure leaves ([`stands`]), or `resolve` names nobody. The word of the fault is no input here.
//!
//! OTHER-WAITS: the start of the host that does not own has to end refused with the code of its wait. That start then exits
//! 0, and every other end of it exits 1, a start that serves among them. So does its host's `stop`.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::super::super::cell::binding::{Host as Machine, OwnerLock, WAITS};
use super::super::super::cell::commands::{self, Var, pinned, told};
use super::super::super::cell::exercise::{ending, last_start, opening, record_name};
use super::super::super::cell::inputs::{Base, Reader};
use super::super::super::cell::measure::{marked, tagged};
use super::super::super::cell::owner::{FORM, Opened};
use super::super::super::cell::state;
use super::super::super::cell::tools::Printed;
use super::super::commands::launched_start;
use super::super::instants::{line, recorded};
use super::super::successor;
use super::commands::{Cut, exited, unmet};
use super::faults::{Instant, TAKEN, Taken};
use super::records::stands;
use crate::failover::records::{ShardRecord, VolumeRecord};
use crate::storage::store::Key;

/// The kind of the name of `resolve`'s record.
pub(super) const RESOLVED: &str = "handoff-resolved";

/// The code of a start that waited as the named standby, whose wait the gated owner ends at its first view period.
const STANDS_BY: &str = "Exit::Stopped";

/// What `resolve` read. `session` is the former's tenure, by the checkpoint that the shard record names.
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
}

/// `resolved` names the owner of the store of `lock` in the state directory of `base` and publishes its record.
///
/// # Errors
///
/// A store that does not read, and one whose shard record no transfer left.
pub(super) fn resolved(base: &Base, lock: &crate::bind::OwnerLock) -> Result<Resolved, String> {
    let (mut client, shard) = crate::soak::store::reconciler_client(lock)?;
    let read = client.read::<ShardRecord>(Key::Shard(shard));
    let record = *read
        .map_err(|error| format!("the shard record: {error:?}"))?
        .value();
    let checkpoint = record.checkpoint.ok_or("the store names no checkpoint")?;
    stands(
        &record,
        checkpoint.session,
        record.owner == successor::host(),
    )?;
    let read = client.read::<VolumeRecord>(Key::Volume(record.active));
    let volume = read.map_err(|error| format!("the volume record: {error:?}"))?;
    let bound = (volume.value().latest(record.owner)).and_then(|(_, event)| event.instance);
    let instance = bound.ok_or("the volume record binds no instance of the owner")?;
    let last = last_start(&base.state).map_err(|error| format!("{:?}", error.kind()))?;
    let resolved = Resolved {
        form: FORM,
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal: last + 1,
        owner: record.owner.get(),
        instance: instance.as_str().to_owned(),
        generation: record.generation.get(),
        attempts: record.attempts,
        session: checkpoint.session,
    };
    let name = record_name(RESOLVED, resolved.ordinal);
    state::publish(&base.state, &name, line(&resolved).as_bytes())
        .map_err(|error| format!("{name}: {:?}", error.kind()))?;
    Ok(resolved)
}

fn resolving(var: Var<'_>) -> Result<(), Cut> {
    let refused = |why: String| (2, why);
    let by = (0, (commands::own_euid(), &Machine::system()));
    let exercise = commands::stated_as(var, by).map_err(refused)?;
    let held = commands::state_held(&exercise.base.state, by.0).map_err(refused)?;
    let base = Base {
        state: pinned(&held),
        ..exercise.base
    };
    let lock = OwnerLock::acquire(&base.state)
        .map_err(|error| refused(super::super::authority::unlocked(error.kind())))?;
    let resolved = resolved(&base, &lock.0).map_err(unmet)?;
    tagged(&mut Printed, "RESOLVE", line(&resolved).trim_end())
        .map_err(|error| unmet(format!("standard output: {:?}", error.kind())))
}

pub(in super::super) fn resolve_command(var: Var<'_>) -> i32 {
    exited(resolving(var))
}

/// The record of `kind` of the newest start of `base`'s host up to `last` that left one. A start whose bind was refused
/// leaves none, and the caller may ask it again under the next ordinal.
fn newest<T: DeserializeOwned + Serialize>(
    base: &Base,
    kind: &str,
    last: u64,
) -> Result<Option<T>, String> {
    for ordinal in (1..=last).rev() {
        if let Some(record) = recorded::<T>(&base.state, kind, ordinal, base)? {
            return Ok(Some(record));
        }
    }
    Ok(None)
}

/// The fault that a transfer ahead of the start `ordinal` took on `base`'s host, if one did, by the start that took it.
///
/// # Errors
///
/// A record that does not read.
pub(super) fn faulted(base: &Base, ordinal: u64) -> Result<Option<(u64, Instant)>, String> {
    let taken = newest::<Taken>(base, TAKEN, ordinal.saturating_sub(1))?;
    Ok(taken.map(|taken| (taken.of.ordinal, taken.transfer)))
}

/// The code with which the start `ordinal` of `base`'s host has to be refused, or `None` for a start that has to serve.
/// The first host waits behind a transfer that committed with no answer, since the store then names the second host. The
/// second host waits where its `resolve` named the first.
///
/// # Errors
///
/// A record that does not read.
pub(super) fn waits(base: &Base, ordinal: u64) -> Result<Option<&'static str>, String> {
    if faulted(base, ordinal)?.is_some_and(|(_, fault)| fault == Instant::Unknown) {
        return Ok(Some(WAITS));
    }
    let resolved = newest::<Resolved>(base, RESOLVED, ordinal)?;
    let first = resolved.is_some_and(|resolved| resolved.owner != successor::host().get());
    Ok(first.then_some(STANDS_BY))
}

/// `waited` holds the start `ordinal` to a refusal with the code `code`.
///
/// # Errors
///
/// How the start opened.
fn waited(base: &Base, ordinal: u64, code: &str) -> Result<(), String> {
    let open = opening(&base.state, ordinal, base)?;
    let (open, _) = open.ok_or_else(|| record_name("open", ordinal) + " is absent")?;
    match (open.open, open.reason_code.as_str()) == (Opened::Refused, code) {
        true => Ok(()),
        false => Err(format!(
            "start {ordinal} opened {} with {}, where the other host owns and it has to be refused with {code}",
            open.open.word(),
            open.reason_code,
        )),
    }
}

/// The exit of the start behind the ordinal `before`, whose launch returned `exit` (OTHER-WAITS).
pub(super) fn judged(exit: i32, base: &Base, before: u64) -> i32 {
    let waiting = match waits(base, before.saturating_add(1)) {
        Ok(None) => return exit,
        Ok(Some(code)) => {
            launched_start(&base.state, before).and_then(|ordinal| waited(base, ordinal, code))
        }
        Err(why) => Err(why),
    };
    match waiting {
        Ok(()) => 0,
        Err(why) => {
            told(format_args!("the start behind the handoff: {why}"));
            exit.max(1)
        }
    }
}

/// `lost` holds the last start of `base`'s host to a refused wait whose owner wrote its end and handed the device back: the
/// cell's `stop` removes the mappings record once the device is returned, and a stop of the driver that is not proven
/// leaves a mark of `boot`.
///
/// # Errors
///
/// What stands against it.
pub(super) fn lost(base: &Base, boot: Option<&str>) -> Result<(), String> {
    let dir = &base.state;
    let last = last_start(dir).map_err(|error| format!("{:?}", error.kind()))?;
    let code = waits(base, last)?.ok_or("the last start had to serve")?;
    waited(base, last, code)?;
    if ending(dir, last, base)?.is_none() {
        return Err(format!("start {last} left no end record"));
    }
    match dir.join("mappings").symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("the mappings record: {:?}", error.kind())),
        Ok(_) => return Err("a mappings record stands".to_owned()),
    }
    marked(dir, boot.ok_or("the host's boot id is unreadable")?)
}

/// The cell's `stop`, whose exit 1 behind a refused start is 0 here where that refusal is the one that the handoff's
/// outcome asks for.
pub(in super::super) fn stop_command(var: Var<'_>) -> i32 {
    let exit = commands::stop_command(var);
    if exit != 1 {
        return exit;
    }
    let boot = Machine::system().instance_and_boot().map(|(_, boot)| boot);
    match (Reader(var).stop_base()).and_then(|base| lost(&base, boot.as_deref())) {
        Ok(()) => 0,
        Err(why) => {
            told(format_args!("the stop behind the handoff: {why}"));
            1
        }
    }
}
