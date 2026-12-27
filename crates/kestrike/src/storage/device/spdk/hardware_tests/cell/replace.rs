use std::path::Path;

use serde_json::{Value, json};

use super::exercise::{Exercise, accepted_opens, held, opening, ordinals, record_name, unbound};
use super::inputs::Base;
use super::ledger::Ledger;
use super::ops::Op;
use super::owner::{FORM, Opened};
use super::rules::{Answer, Arm, Composition, Event, Opening};

pub(crate) const GENERATION: &str = "generation";
pub(crate) const INTENT: &str = "intent";
const LOST: &str = "BlankDevice";
const OTHER: &str = "OtherDevice";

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
        other: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Change {
    pub(crate) former: Side,
    pub(crate) successor: Side,
    pub(crate) report: Report,
}

#[cfg(test)]
pub(crate) fn change_record(base: &Base, ordinal: u64, change: &Change) -> String {
    format!("{}\n", change_value(base, ordinal, change))
}

fn change_value(base: &Base, ordinal: u64, change: &Change) -> Value {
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
            other,
        } => {
            let mut open = json!({"ordinal": ordinal, "code": code, "elapsed_us": elapsed_us});
            if let Some(other) = other {
                open["other"] = other.as_str().into();
            }
            ("open", open)
        }
    };
    json!({
        "form": FORM,
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": ordinal,
        "former": side(&change.former),
        "successor": side(&change.successor),
        "report": report,
        "observed": !open.is_null(),
        "open": open,
    })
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
            other: match open.get("other") {
                None => None,
                Some(other) => {
                    let name = other.as_str()?;
                    crate::failover::records::VolumeId::new(name)?;
                    Some(name.to_owned())
                }
            },
        }),
        _ => None,
    }
}

pub(super) fn session_of(generation: u64, attempts: u32) -> Option<u64> {
    let epoch = u64::from(attempts).checked_mul(2)?;
    (generation < 1 << 32 && epoch < 1 << 32).then_some((generation << 32) | epoch)
}

pub(crate) fn standing(dir: &Path, base: &Base) -> Option<String> {
    let text = super::state::read(dir, super::record::IDENTITY).ok()??;
    let value: Value = serde_json::from_str(&text).ok()?;
    let (serial, namespace) = (value["serial"].as_str()?, value["namespace"].as_str()?);
    (super::record::identity(base, serial, namespace) == text).then(|| serial.to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Intent {
    pub(crate) ordinal: u64,
    pub(crate) former: Side,
    pub(crate) active: String,
    pub(crate) label: String,
    pub(crate) successor: String,
}

#[cfg(test)]
impl Intent {
    pub(crate) fn precedes(
        &self,
        (record, active): (&crate::failover::records::ShardRecord, &str),
        slotted: &str,
    ) -> bool {
        let former = &self.former;
        let tenure = (former.generation, former.owner, self.active.as_str());
        tenure == (record.generation.get(), record.owner.get(), active)
            && former.attempts < record.attempts
            && self.successor == slotted
    }
}

pub(crate) fn intent_record(base: &Base, intent: &Intent) -> String {
    let value = json!({
        "form": FORM,
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": intent.ordinal,
        "former": {
            "serial": intent.former.serial,
            "generation": intent.former.generation,
            "owner": intent.former.owner,
            "attempts": intent.former.attempts,
            "volume": intent.active,
            "label": intent.label,
        },
        "successor": {"serial": intent.successor},
    });
    format!("{value}\n")
}

pub(crate) fn intended(dir: &Path, ordinal: u64, base: &Base) -> Result<Option<Intent>, String> {
    let Some(value) = held(dir, INTENT, ordinal, base)? else {
        return Ok(None);
    };
    let text = |value: &Value, member: &str| Some(value.get(member)?.as_str()?.to_owned());
    let (former, successor) = (&value["former"], &value["successor"]);
    let intent = side(former).and_then(|side| {
        Some(Intent {
            ordinal,
            former: side,
            active: text(former, "volume")?,
            label: text(former, "label")?,
            successor: text(successor, "serial")?,
        })
    });
    intent
        .filter(|intent| intent_record(base, intent) == format!("{value}\n"))
        .map(Some)
        .ok_or_else(|| format!("{} is no intent record", record_name(INTENT, ordinal)))
}

pub(crate) fn pending(base: &Base) -> Result<Option<Intent>, String> {
    let dir = base.state.as_path();
    let listed = |kind: &str| {
        ordinals(dir, kind).map_err(|error| format!("the {kind} records: {:?}", error.kind()))
    };
    for ordinal in listed(INTENT)? {
        let name = record_name(INTENT, ordinal);
        let intent = intended(dir, ordinal, base)?.ok_or_else(|| format!("{name}: NotFound"))?;
        let mut finished = false;
        for made in listed(GENERATION)? {
            let change = changed(dir, made, base)?;
            finished |= change.is_some_and(|change| change.former.serial == intent.former.serial);
        }
        if !finished {
            return Ok(Some(intent));
        }
    }
    Ok(None)
}

fn cut(intent: &Intent) -> String {
    let name = record_name(INTENT, intent.ordinal);
    format!(
        "{name} stands with no generation record of its change: a start on its disk under replace or the zone \
         loop's case goes on, and any other step begins again at a wipe"
    )
}

pub(crate) fn unfinished(base: &Base) -> Result<(), String> {
    pending(base)?.map_or(Ok(()), |intent| Err(cut(&intent)))
}

/// `changed` returns `None` where no entry stands at `cell-generation.<ordinal>`.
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
        .filter(|change| {
            let own = change_value(base, ordinal, change);
            let named = |(name, member): (&String, &Value)| value.get(name) == Some(member);
            own.as_object().is_some_and(|own| own.iter().all(named))
        })
        .map(Some)
        .ok_or_else(|| {
            let name = record_name(GENERATION, ordinal);
            format!("{name} is no generation record")
        })
}

fn lost(composition: Composition, other: bool) -> String {
    let outcome = if other { OTHER } else { LOST };
    match composition {
        Composition::Fixture => outcome.to_owned(),
        Composition::Cache { .. } => format!("MetadataOutcome::{outcome}"),
    }
}

/// `recorded` returns `None` for an event other than `Replace` and for `Arm::Control`.
///
/// # Errors
///
/// For `Event::Replace` and an accepted `open`, `recorded` returns the read error of either record, in both arms.
pub(crate) fn recorded(
    exercise: &Exercise,
    ordinal: u64,
    open: &Opening,
) -> Result<Option<bool>, String> {
    if exercise.event != Event::Replace {
        return Ok(None);
    }
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    if exercise.arm == Arm::Event {
        let name = record_name("check", ordinal);
        match std::fs::symlink_metadata(dir.join(&name)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{name}: {:?}", error.kind())),
            Ok(_) => return Err(format!("{name} stands: a replace is checked once")),
        }
    }
    if open.open == Opened::Refused {
        return Ok(None);
    }
    let mut made = ordinal;
    while let Some(before) = made.checked_sub(1).filter(|&before| before > 0) {
        if opening(dir, before, base)?.is_some() || super::exercise::entered(dir, before, base)? {
            break;
        }
        super::exercise::started(dir, before, base)?;
        super::commands::unentered(dir, before)?;
        made = before;
    }
    let change = changed(dir, made, base)?;
    let former = match made.checked_sub(1) {
        Some(before) if before > 0 => opening(dir, before, base)?,
        _ => None,
    };
    if exercise.arm == Arm::Control {
        return Ok(None);
    }
    let named = change.zip(former).is_some_and(|(change, (former, _))| {
        let (before, after) = (&change.former, &change.successor);
        let reported = match &change.report {
            Report::Harness => former.open != Opened::Refused,
            Report::Open {
                ordinal: first,
                code,
                other,
                ..
            } => {
                Some(*first) == made.checked_sub(1)
                    && former.open == Opened::Refused
                    && *code == lost(former.composition, other.is_some())
                    && former.reason_code == *code
            }
        };
        let bumped = former.open == Opened::Refused
            && matches!(former.composition, Composition::Cache { .. });
        let read = before.attempts.checked_sub(u32::from(bumped));
        let stepped = before.generation.checked_add(1) == Some(after.generation)
            && after.attempts == 0
            && before.owner == after.owner
            && before.serial != after.serial;
        let tenures = Some(before.generation) == former.generation
            && read.and_then(|read| session_of(before.generation, read)) == former.session
            && Some(after.generation) == open.generation
            && session_of(after.generation, 1) == open.session;
        let identified = standing(dir, base).as_deref() == Some(after.serial.as_str());
        reported && stepped && tenures && identified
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

pub(crate) fn witnessed(
    exercise: &Exercise,
    last: u64,
    pattern: &super::pattern::Pattern,
    ledger: &Ledger,
) -> Result<(), String> {
    if exercise.event != Event::Replace || exercise.arm != Arm::Event {
        return Ok(());
    }
    if super::rules::unwritten(pattern, ledger).is_some() {
        return Err("the ledger does not hold the pattern's whole fill".to_owned());
    }
    let base = &exercise.base;
    if let Some(why) = unbound(ledger, &accepted_opens(&base.state, base, last)?) {
        return Err(why);
    }
    let mut last = vec![None; usize::try_from(pattern.keys).unwrap_or(0)];
    for line in &ledger.lines {
        if let Some(slot) = last.get_mut(line.key as usize) {
            *slot = Some(line.op);
        }
    }
    for (op, left) in [(Op::Invalidate, "invalidated"), (Op::Fill, "live")] {
        if !last.contains(&Some(op)) {
            return Err(format!("the ledger leaves no key {left}"));
        }
    }
    Ok(())
}

pub(crate) fn invalidated(event: Event, ledger: &Ledger, keys: u64) -> Vec<u64> {
    if event != Event::Replace {
        return Vec::new();
    }
    let mut gone = vec![false; usize::try_from(keys).unwrap_or(0)];
    for line in &ledger.lines {
        if let Some(slot) = gone.get_mut(line.key as usize) {
            *slot = line.op == Op::Invalidate;
        }
    }
    (0..keys).filter(|&key| gone[key as usize]).collect()
}

pub(crate) fn unemptied(open: &Opening, ledger: &Ledger, answers: &[Answer]) -> bool {
    let mut refilled = vec![false; answers.len()];
    for line in &ledger.lines {
        let own = line.op == Op::Fill && Some(line.session) == open.session;
        if let Some(slot) = refilled.get_mut(line.key as usize).filter(|_| own) {
            *slot = true;
        }
    }
    (answers.iter().zip(&refilled))
        .any(|(answer, refilled)| matches!(answer, Answer::Hit(_)) && !refilled)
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
    pub(crate) label: Option<String>,
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unplaced {
    Refused(String),
    Failed(String),
}

#[cfg(test)]
fn admitted(held: &Held, stated: &str, (generation, session): (u64, u64)) -> Result<(), String> {
    let refusal = if !held.single {
        "states shared reach, whose volume the provisioning sequence replaces"
    } else if !held.own {
        "names another host its owner"
    } else if held.active != stated {
        "names another volume than the cache's name"
    } else if held.label.is_none() {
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
pub(crate) fn unstaged(dir: &Path, names: &[&str]) -> Result<(), String> {
    match names.iter().find(|name| super::state::staged(dir, name)) {
        None => Ok(()),
        Some(staged) => Err(format!("an entry stands at the staging name of {staged}")),
    }
}

#[cfg(test)]
pub(crate) fn unchanged(dir: &Path) -> Result<(), String> {
    let made = ordinals(dir, GENERATION)
        .map_err(|error| format!("the generation records: {:?}", error.kind()))?;
    match made.first() {
        None => Ok(()),
        Some(&made) => Err(format!(
            "{} stands, and a state directory takes one generation change",
            record_name(GENERATION, made)
        )),
    }
}

#[cfg(test)]
fn placed(
    base: &Base,
    (former, device): (&str, &super::measure::Device),
    stated: Option<String>,
    held: &dyn Fn() -> Result<Held, String>,
) -> Result<(), Unplaced> {
    use super::exercise::{ending, entered, last_start};
    use super::record::{Binding, IDENTITY, identity};
    let refused = Unplaced::Refused;
    let dir = base.state.as_path();
    let last = last_start(dir)
        .map_err(|error| refused(format!("the start history: {:?}", error.kind())))?;
    let ordinal = last
        .checked_add(1)
        .ok_or_else(|| refused("the start history is full".to_owned()))?;
    let name = record_name(INTENT, ordinal);
    unchanged(dir)
        .and_then(|()| unstaged(dir, &[IDENTITY, &name]))
        .map_err(refused)?;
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
    if !entered(dir, last, &read).map_err(refused)? {
        return Err(refused(format!("start {last} left no tenure record")));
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
    let held = held().map_err(refused)?;
    admitted(&held, &stated, tenure).map_err(refused)?;
    let intent = Intent {
        ordinal,
        former: Side {
            serial: former.to_owned(),
            generation: held.generation,
            owner: held.owner,
            attempts: held.attempts,
        },
        active: held.active.clone(),
        label: held.label.clone().unwrap_or_default(),
        successor: device.serial.clone(),
    };
    let failed =
        |name: &str, error: std::io::Error| Unplaced::Failed(format!("{name}: {:?}", error.kind()));
    super::state::lodged_first(dir, &name, intent_record(base, &intent).as_bytes())
        .map_err(|error| failed(&name, error))?;
    if standing(dir, base).as_deref() != Some(former) {
        let moved = format!("{IDENTITY} changed behind its admission");
        return Err(Unplaced::Failed(moved));
    }
    let line = identity(base, &device.serial, &device.namespace);
    super::state::publish(dir, IDENTITY, line.as_bytes()).map_err(|error| failed(IDENTITY, error))
}

#[cfg(test)]
pub(crate) fn slotted(
    probed: Result<super::measure::Device, String>,
    (base, event): (&Base, Event),
    (parks, stated): (bool, Option<String>),
    held: &dyn Fn() -> Result<Held, String>,
    cut: &std::cell::Cell<Option<(i32, String)>>,
) -> Result<super::measure::Device, String> {
    let device = probed?;
    if let Some(intent) = pending(base)? {
        if event != Event::Replace || device.serial != intent.successor {
            return Err(self::cut(&intent));
        }
        let why = match (parks, stated) {
            (false, _) => UNPARKED.to_owned(),
            (true, Some(volume)) if volume == intent.active => return Ok(device),
            (true, _) => format!("the parked disk stands under {}", intent.active),
        };
        let why = format!("{}: replace: {why}", super::inputs::Reader::name("EVENT"));
        cut.set(Some((2, why.clone())));
        return Err(why);
    }
    if !super::measure::fits(base.bytes, device.size) {
        return Ok(device);
    }
    let former = match standing(base.state.as_path(), base) {
        Some(former) if event == Event::Replace && former != device.serial => former,
        _ => return Ok(device),
    };
    let placed = match parks {
        true => placed(base, (&former, &device), stated, held),
        false => Err(Unplaced::Refused(UNPARKED.to_owned())),
    };
    let (exit, why) = match placed {
        Ok(()) => return Ok(device),
        Err(Unplaced::Refused(why)) => (2, why),
        Err(Unplaced::Failed(why)) => (1, why),
    };
    let why = format!("{}: replace: {why}", super::inputs::Reader::name("EVENT"));
    cut.set(Some((exit, why.clone())));
    Err(why)
}

#[cfg(test)]
const UNPARKED: &str = "another disk takes the former's place under the gated owner of the kinds nvme and hdd \
                        alone, whose parked entry the zone loop reads";
