//! With `KESTRIKE_CELL_EVENT=replace`, `start` records a generation change when the supplied device differs from
//! the device in the identity record. `start` records the change in `cell-generation.<ordinal>`, which `check` reads.

use std::path::Path;

use serde_json::{Value, json};

use super::exercise::{Exercise, held, opening, record_name};
use super::inputs::Base;
use super::ledger::Ledger;
use super::ops::Op;
use super::owner::{FORM, Opened};
use super::rules::{Answer, Arm, Event, Opening};

pub(crate) const GENERATION: &str = "generation";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Side {
    pub(crate) serial: String,
    pub(crate) generation: u64,
    pub(crate) owner: u64,
    pub(crate) attempts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Change {
    pub(crate) former: Side,
    pub(crate) successor: Side,
}

pub(crate) fn change_record(base: &Base, ordinal: u64, change: &Change) -> String {
    let side = |side: &Side| {
        json!({
            "serial": side.serial,
            "generation": side.generation,
            "owner": side.owner,
            "attempts": side.attempts,
        })
    };
    let value = json!({
        "form": FORM,
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": ordinal,
        "former": side(&change.former),
        "successor": side(&change.successor),
        "report": "harness",
        "observed": false,
    });
    format!("{value}\n")
}

fn side(value: &Value) -> Option<Side> {
    Some(Side {
        serial: value.get("serial")?.as_str()?.to_owned(),
        generation: value.get("generation")?.as_u64()?,
        owner: value.get("owner")?.as_u64()?,
        attempts: u32::try_from(value.get("attempts")?.as_u64()?).ok()?,
    })
}

/// `changed` returns `None` where no entry stands at `cell-generation.<ordinal>`.
///
/// # Errors
///
/// `changed` returns `held`'s error for the record. It also rejects a parsed JSON value whose serialization plus
/// a newline differs from [`change_record`]'s output.
pub(crate) fn changed(dir: &Path, ordinal: u64, base: &Base) -> Result<Option<Change>, String> {
    let Some(value) = held(dir, GENERATION, ordinal, base)? else {
        return Ok(None);
    };
    let sides = side(&value["former"]).zip(side(&value["successor"]));
    let change = sides.map(|(former, successor)| Change { former, successor });
    change
        .filter(|change| change_record(base, ordinal, change) == format!("{value}\n"))
        .map(Some)
        .ok_or_else(|| {
            let name = record_name(GENERATION, ordinal);
            format!("{name} is no generation record")
        })
}

/// `recorded` returns `None` for an event other than `Replace`, for a refused `open` and for `Arm::Control`.
/// Otherwise it returns whether `cell-generation.<ordinal>` stands, its former generation equals the generation
/// of an accepted open record of `ordinal - 1`, and its successor generation equals `open.generation`.
///
/// # Errors
///
/// For `Event::Replace` and an accepted `open`, `recorded` returns the read error of either record, in both arms.
pub(crate) fn recorded(
    exercise: &Exercise,
    ordinal: u64,
    open: &Opening,
) -> Result<Option<bool>, String> {
    if exercise.event != Event::Replace || open.open == Opened::Refused {
        return Ok(None);
    }
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let change = changed(dir, ordinal, base)?;
    let former = match ordinal.checked_sub(1) {
        Some(before) if before > 0 => opening(dir, before, base)?,
        _ => None,
    };
    if exercise.arm == Arm::Control {
        return Ok(None);
    }
    let named = change.zip(former).is_some_and(|(change, (former, _))| {
        former.open != Opened::Refused
            && Some(change.former.generation) == former.generation
            && Some(change.successor.generation) == open.generation
    });
    Ok(Some(named))
}

pub(crate) fn ruled(mut result: Value, recorded: Option<bool>) -> Value {
    if recorded == Some(false) && result["ok"] == true {
        result["ok"] = false.into();
        result["reason_code"] = "check:4".into();
    }
    result
}

pub(crate) fn unemptied(open: &Opening, ledger: &Ledger, answers: &[Answer]) -> bool {
    let refilled = |key: usize| {
        (ledger.lines.iter()).any(|line| {
            line.key as usize == key && line.op == Op::Fill && Some(line.session) == open.session
        })
    };
    (answers.iter().enumerate())
        .any(|(key, answer)| matches!(answer, Answer::Hit(_)) && !refilled(key))
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) generation: u64,
    pub(crate) owner: u64,
    pub(crate) attempts: u32,
    pub(crate) active: String,
    pub(crate) own: bool,
    pub(crate) single: bool,
    pub(crate) committed: bool,
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unsuperseded {
    Refused(String),
    Failed(String),
}

#[cfg(test)]
fn standing(dir: &Path, base: &Base) -> Option<String> {
    let text = super::state::read(dir, super::record::IDENTITY).ok()??;
    let value: Value = serde_json::from_str(&text).ok()?;
    let (serial, namespace) = (value["serial"].as_str()?, value["namespace"].as_str()?);
    (super::record::identity(base, serial, namespace) == text).then(|| serial.to_owned())
}

#[cfg(test)]
fn session_of(generation: u64, attempts: u32) -> Option<u64> {
    let epoch = u64::from(attempts).checked_mul(2)?;
    (generation < 1 << 32 && epoch < 1 << 32).then_some((generation << 32) | epoch)
}

#[cfg(test)]
fn admitted(
    held: &Held,
    volume: &str,
    (generation, session): (u64, u64),
) -> Result<(u64, u32), String> {
    let refusal = if !held.single {
        "states shared reach, whose volume the provisioning sequence replaces"
    } else if !held.own {
        "names another host its owner"
    } else if held.active == volume {
        "names the given device's volume active"
    } else if !held.committed {
        "holds no committed label"
    } else if held.generation != generation
        || session_of(held.generation, held.attempts) != Some(session)
    {
        "names another tenure than the last start's open record"
    } else {
        return Ok((held.generation, held.attempts));
    };
    Err(format!("the store's shard record {refusal}"))
}

#[cfg(test)]
fn change<L>(
    base: &Base,
    lock: &L,
    (former, device): (&str, &super::measure::Device),
    volume: Option<String>,
    superseded: Supersede<'_, L>,
) -> Result<(), Unsuperseded> {
    use super::exercise::{ending, last_start, ordinals};
    use super::record::{Binding, IDENTITY, identity};
    use super::state;
    let refused = Unsuperseded::Refused;
    let unread = |what: &str, error: std::io::Error| refused(format!("{what}: {:?}", error.kind()));
    let dir = base.state.as_path();
    let last = last_start(dir).map_err(|error| unread("the start history", error))?;
    let ordinal = last
        .checked_add(1)
        .ok_or_else(|| refused("the start history is full".to_owned()))?;
    let name = record_name(GENERATION, ordinal);
    let made =
        ordinals(dir, GENERATION).map_err(|error| unread("the generation records", error))?;
    if let Some(&made) = made.first() {
        let made = record_name(GENERATION, made);
        return Err(refused(format!(
            "{made} stands, and a state directory takes one generation change"
        )));
    }
    if let Some(staged) = [IDENTITY, name.as_str()]
        .into_iter()
        .find(|name| state::staged(dir, name))
    {
        return Err(refused(format!(
            "an entry stands at the staging name of {staged}"
        )));
    }
    if device.step != Binding::Bind || device.bound.is_some() {
        return Err(refused(
            "a mappings record stands, so the former device was not released".to_owned(),
        ));
    }
    super::measure::marked(dir, &device.boot).map_err(refused)?;
    let read = Base {
        launch: None,
        ..base.clone()
    };
    let tenure = match opening(dir, last, &read).map_err(refused)? {
        Some((open, _)) if open.open != Opened::Refused => open.generation.zip(open.session),
        _ => None,
    };
    let tenure =
        tenure.ok_or_else(|| refused(format!("start {last} left no accepted open record")))?;
    if ending(dir, last, &read).map_err(refused)? != Some((0, true)) {
        return Err(refused(format!("start {last} did not end by a clean stop")));
    }
    let volume = volume.ok_or_else(|| {
        refused("the device's kind states no volume ahead of its bind".to_owned())
    })?;
    let store = std::fs::symlink_metadata(dir.join(crate::soak::STORE_DIR));
    if !store.is_ok_and(|store| store.is_dir()) {
        return Err(refused(
            "the state directory holds no store directory".to_owned(),
        ));
    }
    let (before, after) = superseded(lock, &volume, &|held| admitted(held, &volume, tenure))?;
    let side = |serial: &str, held: &Held| Side {
        serial: serial.to_owned(),
        generation: held.generation,
        owner: held.owner,
        attempts: held.attempts,
    };
    let change = Change {
        former: side(former, &before),
        successor: side(&device.serial, &after),
    };
    let failed = |what: &str, error: std::io::Error| {
        Unsuperseded::Failed(format!("{what}: {:?}", error.kind()))
    };
    let line = change_record(base, ordinal, &change);
    state::publish(dir, &name, line.as_bytes()).map_err(|error| failed(&name, error))?;
    let line = identity(base, &device.serial, &device.namespace);
    state::publish(dir, IDENTITY, line.as_bytes()).map_err(|error| failed(IDENTITY, error))
}

#[cfg(test)]
pub(crate) type Admit<'a> = &'a dyn Fn(&Held) -> Result<(u64, u32), String>;

#[cfg(test)]
pub(crate) type Supersede<'s, L> =
    &'s dyn Fn(&L, &str, Admit<'_>) -> Result<(Held, Held), Unsuperseded>;

#[cfg(test)]
pub(crate) fn succeeded(
    probed: Result<super::measure::Device, String>,
    (base, event): (&Base, Event),
    volume: Option<String>,
    lock: &super::binding::OwnerLock,
    cut: &std::cell::Cell<Option<(i32, String)>>,
) -> Result<super::measure::Device, String> {
    let step = &super::binding::superseded;
    succeeded_by(probed, (base, event), volume, &lock.0, cut, step)
}

#[cfg(test)]
pub(crate) fn succeeded_by<L>(
    probed: Result<super::measure::Device, String>,
    (base, event): (&Base, Event),
    volume: Option<String>,
    lock: &L,
    cut: &std::cell::Cell<Option<(i32, String)>>,
    superseded: Supersede<'_, L>,
) -> Result<super::measure::Device, String> {
    let device = probed?;
    let former = match standing(base.state.as_path(), base) {
        Some(former) if event == Event::Replace && former != device.serial => former,
        _ => return Ok(device),
    };
    let (exit, why) = match change(base, lock, (&former, &device), volume, superseded) {
        Ok(()) => return Ok(device),
        Err(Unsuperseded::Refused(why)) => (2, why),
        Err(Unsuperseded::Failed(why)) => (1, why),
    };
    let why = format!("{}: replace: {why}", super::inputs::Reader::name("EVENT"));
    cut.set(Some((exit, why.clone())));
    Err(why)
}
