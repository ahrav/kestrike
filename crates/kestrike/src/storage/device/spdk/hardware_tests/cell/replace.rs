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
pub(crate) enum Report {
    Harness,
    Open {
        ordinal: u64,
        code: String,
        elapsed_us: Option<u64>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Change {
    pub(crate) former: Side,
    pub(crate) successor: Side,
    pub(crate) report: Report,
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
    let (report, open) = match &change.report {
        Report::Harness => ("harness", Value::Null),
        Report::Open {
            ordinal,
            code,
            elapsed_us,
        } => (
            "open",
            json!({"ordinal": ordinal, "code": code, "elapsed_us": elapsed_us}),
        ),
    };
    let value = json!({
        "form": FORM,
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": ordinal,
        "former": side(&change.former),
        "successor": side(&change.successor),
        "report": report,
        "observed": !open.is_null(),
        "open": open,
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

fn report(value: &Value) -> Option<Report> {
    let open = &value["open"];
    match value["report"].as_str()? {
        "harness" => open.is_null().then_some(Report::Harness),
        "open" => Some(Report::Open {
            ordinal: open.get("ordinal")?.as_u64()?,
            code: open.get("code")?.as_str()?.to_owned(),
            elapsed_us: match open.get("elapsed_us")? {
                Value::Null => None,
                elapsed => Some(elapsed.as_u64()?),
            },
        }),
        _ => None,
    }
}

pub(super) fn session_of(generation: u64, attempts: u32) -> Option<u64> {
    let epoch = u64::from(attempts).checked_mul(2)?;
    (generation < 1 << 32 && epoch < 1 << 32).then_some((generation << 32) | epoch)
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
    let change = sides
        .zip(report(&value))
        .map(|((former, successor), report)| Change {
            former,
            successor,
            report,
        });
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
        let reported = match &change.report {
            Report::Harness => former.open != Opened::Refused,
            Report::Open {
                ordinal: first,
                code,
                ..
            } => {
                Some(*first) == ordinal.checked_sub(1)
                    && former.open == Opened::Refused
                    && former.reason_code == *code
            }
        };
        let tenure = session_of(change.former.generation, change.former.attempts);
        reported
            && Some(change.former.generation) == former.generation
            && tenure == former.session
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Admitted {
    pub(crate) former: String,
    pub(crate) volume: String,
    pub(crate) ordinal: u64,
}

#[cfg(test)]
thread_local! {
    static SUCCESSOR: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    static ADMITTED: std::cell::Cell<Option<Admitted>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn admitted_now() -> Option<Admitted> {
    ADMITTED.take()
}

#[cfg(test)]
pub(crate) type Admit<'a> = &'a dyn Fn(&Held) -> Result<(u64, u32, String), String>;

#[cfg(test)]
pub(crate) type Stepped = Result<(Held, Held), Unsuperseded>;

#[cfg(test)]
pub(crate) struct Store<'s, L> {
    pub(crate) held: &'s dyn Fn(&L) -> Result<Held, String>,
    pub(crate) superseded: &'s dyn Fn(&L, &str, Admit<'_>) -> Stepped,
}

#[cfg(test)]
const LOST: [&str; 2] = ["BlankDevice", "OtherDevice"];

#[cfg(test)]
fn standing(dir: &Path, base: &Base) -> Option<String> {
    let text = super::state::read(dir, super::record::IDENTITY).ok()??;
    let value: Value = serde_json::from_str(&text).ok()?;
    let (serial, namespace) = (value["serial"].as_str()?, value["namespace"].as_str()?);
    (super::record::identity(base, serial, namespace) == text).then(|| serial.to_owned())
}

#[cfg(test)]
fn admitted(held: &Held, volume: &str, (generation, session): (u64, u64)) -> Result<(), String> {
    let refusal = if !held.single {
        "states shared reach, whose volume the provisioning sequence replaces"
    } else if !held.own {
        "names another host its owner"
    } else if held.active == volume {
        "names the successor's volume active"
    } else if !held.committed {
        "holds no committed label"
    } else if held.generation != generation
        || session_of(held.generation, held.attempts) != Some(session)
    {
        "names another tenure than the last start's open record"
    } else {
        return Ok(());
    };
    Err(format!("the store's shard record {refusal}"))
}

#[cfg(test)]
fn unstaged(dir: &Path, names: &[&str]) -> Result<(), Unsuperseded> {
    match names.iter().find(|name| super::state::staged(dir, name)) {
        None => Ok(()),
        Some(staged) => Err(Unsuperseded::Refused(format!(
            "an entry stands at the staging name of {staged}"
        ))),
    }
}

#[cfg(test)]
fn unchanged(dir: &Path) -> Result<(), Unsuperseded> {
    let refused = Unsuperseded::Refused;
    let made = super::exercise::ordinals(dir, GENERATION)
        .map_err(|error| refused(format!("the generation records: {:?}", error.kind())))?;
    match made.first() {
        None => Ok(()),
        Some(&made) => Err(refused(format!(
            "{} stands, and a state directory takes one generation change",
            record_name(GENERATION, made)
        ))),
    }
}

#[cfg(test)]
fn last(dir: &Path) -> Result<(u64, u64), Unsuperseded> {
    let refused = Unsuperseded::Refused;
    let last = super::exercise::last_start(dir)
        .map_err(|error| refused(format!("the start history: {:?}", error.kind())))?;
    let next = last.checked_add(1);
    next.map(|next| (last, next))
        .ok_or_else(|| refused("the start history is full".to_owned()))
}

#[cfg(test)]
fn published(dir: &Path, name: &str, line: &str) -> Result<(), Unsuperseded> {
    super::state::publish(dir, name, line.as_bytes())
        .map_err(|error| Unsuperseded::Failed(format!("{name}: {:?}", error.kind())))
}

#[cfg(test)]
fn side_of(serial: &str, held: &Held) -> Side {
    Side {
        serial: serial.to_owned(),
        generation: held.generation,
        owner: held.owner,
        attempts: held.attempts,
    }
}

#[cfg(test)]
fn change<L>(
    base: &Base,
    lock: &L,
    (former, device): (&str, &super::measure::Device),
    (stated, successor): (Option<String>, Option<String>),
    store: &Store<'_, L>,
) -> Result<(), Unsuperseded> {
    use super::exercise::ending;
    use super::record::{Binding, IDENTITY, identity};
    let refused = Unsuperseded::Refused;
    let dir = base.state.as_path();
    let (last, ordinal) = last(dir)?;
    let name = record_name(GENERATION, ordinal);
    unchanged(dir)?;
    unstaged(dir, &[IDENTITY, name.as_str()])?;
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
    let stated = stated.ok_or_else(|| {
        refused("the device's kind states no volume ahead of its bind".to_owned())
    })?;
    let store_dir = std::fs::symlink_metadata(dir.join(crate::soak::STORE_DIR));
    if !store_dir.is_ok_and(|store| store.is_dir()) {
        return Err(refused(
            "the state directory holds no store directory".to_owned(),
        ));
    }
    let line = identity(base, &device.serial, &device.namespace);
    let Some(volume) = successor else {
        let admit = |held: &Held| {
            admitted(held, &stated, tenure)?;
            Ok((held.generation, held.attempts, LOST[0].to_owned()))
        };
        let (before, after) = (store.superseded)(lock, &stated, &admit)?;
        let change = Change {
            former: side_of(former, &before),
            successor: side_of(&device.serial, &after),
            report: Report::Harness,
        };
        published(dir, &name, &change_record(base, ordinal, &change))?;
        return published(dir, IDENTITY, &line);
    };
    let held = (store.held)(lock).map_err(refused)?;
    admitted(&held, &volume, tenure).map_err(refused)?;
    if held.active != stated {
        return Err(refused(
            "the store's shard record names another volume than the cache's name".to_owned(),
        ));
    }
    published(dir, IDENTITY, &line)?;
    ADMITTED.set(Some(Admitted {
        former: former.to_owned(),
        volume,
        ordinal,
    }));
    Ok(())
}

#[cfg(test)]
pub(crate) fn succeeded(
    probed: Result<super::measure::Device, String>,
    (base, event): (&Base, Event),
    stated: Option<String>,
    lock: &super::binding::OwnerLock,
    cut: &std::cell::Cell<Option<(i32, String)>>,
) -> Result<super::measure::Device, String> {
    let store = Store {
        held: &super::binding::shard_held,
        superseded: &super::binding::superseded,
    };
    let volumes = (stated, SUCCESSOR.with_borrow(Clone::clone));
    succeeded_by(probed, (base, event), volumes, &lock.0, cut, &store)
}

#[cfg(test)]
fn told(ended: Result<(), Unsuperseded>) -> Option<(i32, String)> {
    let (exit, why) = match ended {
        Ok(()) => return None,
        Err(Unsuperseded::Refused(why)) => (2, why),
        Err(Unsuperseded::Failed(why)) => (1, why),
    };
    let event = super::inputs::Reader::name("EVENT");
    Some((exit, format!("{event}: replace: {why}")))
}

#[cfg(test)]
pub(crate) fn succeeded_by<L>(
    probed: Result<super::measure::Device, String>,
    (base, event): (&Base, Event),
    volumes: (Option<String>, Option<String>),
    lock: &L,
    cut: &std::cell::Cell<Option<(i32, String)>>,
    store: &Store<'_, L>,
) -> Result<super::measure::Device, String> {
    let device = probed?;
    let former = match standing(base.state.as_path(), base) {
        Some(former) if event == Event::Replace && former != device.serial => former,
        _ => return Ok(device),
    };
    match told(change(base, lock, (&former, &device), volumes, store)) {
        None => Ok(device),
        Some((exit, why)) => {
            cut.set(Some((exit, why.clone())));
            Err(why)
        }
    }
}

#[cfg(test)]
pub(crate) fn observed_by<L>(
    base: &Base,
    lock: &L,
    admitted_as: &Admitted,
    (boot, now_us): (&str, Option<u64>),
    store: &Store<'_, L>,
) -> Result<(), Unsuperseded> {
    use super::exercise::{ending, started};
    let refused = Unsuperseded::Refused;
    let dir = base.state.as_path();
    let (first, ordinal) = last(dir)?;
    let name = record_name(GENERATION, ordinal);
    let successor = standing(dir, base).filter(|serial| *serial != admitted_as.former);
    let successor =
        successor.ok_or_else(|| refused("the identity record names no successor".to_owned()))?;
    if first != admitted_as.ordinal {
        return Err(refused(format!(
            "start {} is not the last start",
            admitted_as.ordinal
        )));
    }
    unchanged(dir)?;
    unstaged(dir, &[name.as_str()])?;
    if super::binding::exercise_serial(dir)
        .map_err(refused)?
        .is_some()
    {
        return Err(refused(format!(
            "a mappings record stands, so start {first} did not hand its device back"
        )));
    }
    super::measure::marked(dir, boot).map_err(refused)?;
    let open = opening(dir, first, base).map_err(refused)?;
    let Some((open, _)) = open else {
        return Err(refused(format!("start {first} left no open record")));
    };
    let lost = open.open == Opened::Refused && LOST.contains(&open.reason_code.as_str());
    let Some(tenure) = open.generation.zip(open.session).filter(|_| lost) else {
        return Err(refused(format!(
            "start {first}'s open record reads {} {}, and a lost disk reads refused {} or {}",
            open.open.word(),
            open.reason_code,
            LOST[0],
            LOST[1]
        )));
    };
    if ending(dir, first, base).map_err(refused)? != Some((1, false)) {
        return Err(refused(format!(
            "the owner of start {first} left no failed end record"
        )));
    }
    let began = started(dir, first, base).map_err(refused)?;
    let elapsed_us = now_us.and_then(|now| now.checked_sub(began.monotonic_us));
    let volume = admitted_as.volume.as_str();
    let admit = |held: &Held| {
        admitted(held, volume, tenure)?;
        Ok((held.generation, held.attempts, open.reason_code.clone()))
    };
    let (before, after) = (store.superseded)(lock, volume, &admit)?;
    let change = Change {
        former: side_of(&admitted_as.former, &before),
        successor: side_of(&successor, &after),
        report: Report::Open {
            ordinal: first,
            code: open.reason_code.clone(),
            elapsed_us,
        },
    };
    published(dir, &name, &change_record(base, ordinal, &change))
}

#[cfg(test)]
fn between(var: super::commands::Var<'_>, admitted_as: &Admitted) -> Result<(), Unsuperseded> {
    use super::commands::{BUSY, LIFECYCLE, lifecycle, pinned, state_held, within};
    let refused = Unsuperseded::Refused;
    let exercise = Exercise::read(var).map_err(refused)?;
    let held = state_held(&exercise.base.state, 0).map_err(refused)?;
    let base = Base {
        state: pinned(&held),
        ..exercise.base
    };
    let _cycle = lifecycle(&within(&held)).map_err(|error| match error.kind() {
        std::io::ErrorKind::WouldBlock => refused(BUSY.to_owned()),
        kind => Unsuperseded::Failed(format!("{LIFECYCLE}: {kind:?}")),
    })?;
    let lock = super::binding::OwnerLock::acquire(&base.state)
        .map_err(|error| refused(format!("the owner lock: {:?}", error.kind())))?;
    super::device::held_dir(&lock, &base.state).map_err(|cut| refused(cut.what))?;
    let host = super::binding::Host::system();
    let (_, boot) = host
        .instance_and_boot()
        .ok_or_else(|| refused("the host's boot id is unreadable".to_owned()))?;
    let store = Store {
        held: &super::binding::shard_held,
        superseded: &super::binding::superseded,
    };
    let now_us = super::measure::clock_us();
    observed_by(&base, &lock.0, admitted_as, (&boot, now_us), &store)
}

#[cfg(test)]
pub(crate) type Pass<'p> = &'p dyn Fn(super::commands::Var<'_>) -> i32;

#[cfg(test)]
pub(crate) fn started_by(
    var: super::commands::Var<'_>,
    pass: Pass<'_>,
    (named, successor): (&str, Result<Option<String>, String>),
    between: &dyn Fn(&Admitted) -> Result<(), Unsuperseded>,
) -> i32 {
    let successor = match successor {
        Ok(successor) => successor,
        Err(reason) => return super::commands::exited(2, &reason),
    };
    ADMITTED.set(None);
    SUCCESSOR.set(successor);
    let first = pass(var);
    SUCCESSOR.set(None);
    let Some(admitted_as) = ADMITTED.take() else {
        return first;
    };
    if let Some((exit, why)) = told(between(&admitted_as)) {
        return super::commands::exited(exit, &why);
    }
    let volume = std::ffi::OsString::from(&admitted_as.volume);
    pass(&|name| match name == named {
        true => Some(volume.clone()),
        false => var(name),
    })
}

#[cfg(test)]
pub(crate) fn started(
    var: super::commands::Var<'_>,
    pass: Pass<'_>,
    volume: (&str, Result<Option<String>, String>),
) -> i32 {
    started_by(var, pass, volume, &|admitted_as| between(var, admitted_as))
}
