//! With `KESTRIKE_CELL_EVENT=replace`, `start` records a generation change when the supplied device differs from
//! the device in the identity record. `start` records the change in `cell-generation.<ordinal>`, which `check` reads.

use std::path::Path;

use serde_json::{Value, json};

use super::exercise::{Exercise, held, opening, ordinals, record_name};
use super::inputs::Base;
use super::ledger::Ledger;
use super::ops::Op;
use super::owner::{FORM, Opened};
use super::rules::{Answer, Arm, Event, Opening};

pub(crate) const GENERATION: &str = "generation";
pub(crate) const INTENT: &str = "intent";
const LOST: &str = "BlankDevice";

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
        } => (
            "open",
            json!({"ordinal": ordinal, "code": code, "elapsed_us": elapsed_us}),
        ),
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
        }),
        _ => None,
    }
}

pub(super) fn session_of(generation: u64, attempts: u32) -> Option<u64> {
    let epoch = u64::from(attempts).checked_mul(2)?;
    (generation < 1 << 32 && epoch < 1 << 32).then_some((generation << 32) | epoch)
}

fn standing(dir: &Path, base: &Base) -> Option<String> {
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
    pub(crate) volume: String,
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
        "successor": {"serial": intent.successor, "volume": intent.volume},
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
            volume: text(successor, "volume")?,
        })
    });
    intent
        .filter(|intent| intent_record(base, intent) == format!("{value}\n"))
        .map(Some)
        .ok_or_else(|| format!("{} is no intent record", record_name(INTENT, ordinal)))
}

fn pending(base: &Base) -> Result<Option<Intent>, String> {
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
            finished |= change.is_some_and(|change| {
                change.former.serial == intent.former.serial
                    && change.successor.serial == intent.successor
            });
        }
        if !finished {
            return Ok(Some(intent));
        }
    }
    Ok(None)
}

fn cut(intent: &Intent) -> String {
    let name = record_name(INTENT, intent.ordinal);
    format!("{name} stands with no generation record of its change: the cycle is cut")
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

/// `recorded` returns `None` for an event other than `Replace`, for a refused `open` and for `Arm::Control`.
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
                ..
            } => {
                Some(*first) == made.checked_sub(1)
                    && former.open == Opened::Refused
                    && code == LOST
                    && former.reason_code == LOST
            }
        };
        let stepped = before.generation.checked_add(1) == Some(after.generation)
            && after.attempts == 0
            && before.owner == after.owner
            && before.serial != after.serial;
        let tenures = Some(before.generation) == former.generation
            && session_of(before.generation, before.attempts) == former.session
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
    pattern: &super::pattern::Pattern,
    ledger: &Ledger,
) -> Result<(), String> {
    if exercise.event != Event::Replace || exercise.arm != Arm::Event {
        return Ok(());
    }
    if super::rules::unwritten(pattern, ledger).is_some() {
        return Err("the ledger does not hold the pattern's whole fill".to_owned());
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
pub(crate) enum Unsuperseded {
    Refused(String),
    Failed(String),
}

#[cfg(test)]
thread_local! {
    static SUCCESSOR: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    static ADMITTED: std::cell::Cell<Option<Intent>> = const { std::cell::Cell::new(None) };
    static LAUNCHED: std::cell::Cell<Option<super::inputs::Launch>> =
        const { std::cell::Cell::new(None) };
    static REPORTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn reported(unopened: &Result<(), Vec<String>>) {
    REPORTED.set(matches!(unopened, Err(reasons) if reasons.is_empty()));
}

#[cfg(test)]
pub(crate) fn admitted_now() -> Option<Intent> {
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
fn admitted(held: &Held, volume: &str, (generation, session): (u64, u64)) -> Result<(), String> {
    let refusal = if !held.single {
        "states shared reach, whose volume the provisioning sequence replaces"
    } else if !held.own {
        "names another host its owner"
    } else if held.active == volume {
        "names the successor's volume active"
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
fn intended_of(held: &Held, intent: &Intent) -> Result<(), String> {
    let same = held.generation == intent.former.generation
        && held.active == intent.active
        && held.label.as_deref() == Some(intent.label.as_str());
    match same {
        true => Ok(()),
        false => Err(format!(
            "the store's shard record names another generation, active volume or label than {}",
            record_name(INTENT, intent.ordinal)
        )),
    }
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
    let made = ordinals(dir, GENERATION)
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
    super::state::lodged_first(dir, name, line.as_bytes())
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
    let made = match successor {
        None => Some(ordinal),
        Some(_) => ordinal.checked_add(1),
    };
    let made = made.ok_or_else(|| refused("the start history is full".to_owned()))?;
    let (name, intent_name) = (record_name(GENERATION, made), record_name(INTENT, ordinal));
    unchanged(dir)?;
    unstaged(dir, &[IDENTITY, name.as_str(), intent_name.as_str()])?;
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
    if !super::exercise::entered(dir, last, &read).map_err(refused)? {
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
    let held = (store.held)(lock).map_err(refused)?;
    let volume = successor.clone().unwrap_or_else(|| stated.clone());
    admitted(&held, &volume, tenure).map_err(refused)?;
    if successor.is_some() && held.active != stated {
        return Err(refused(
            "the store's shard record names another volume than the cache's name".to_owned(),
        ));
    }
    if successor.is_none() && held.active.replacen("vol-", "vol", 1) != former {
        return Err(refused(
            "the store's shard record names another volume active than the former device's"
                .to_owned(),
        ));
    }
    let intent = Intent {
        ordinal,
        former: side_of(former, &held),
        active: held.active.clone(),
        label: held.label.clone().unwrap_or_default(),
        successor: device.serial.clone(),
        volume,
    };
    published(dir, &intent_name, &intent_record(base, &intent))?;
    let line = identity(base, &device.serial, &device.namespace);
    let replaced = |line: &str| {
        if standing(dir, base).as_deref() != Some(former) {
            let moved = format!("{IDENTITY} changed behind its admission");
            return Err(Unsuperseded::Failed(moved));
        }
        super::state::publish(dir, IDENTITY, line.as_bytes())
            .map_err(|error| Unsuperseded::Failed(format!("{IDENTITY}: {:?}", error.kind())))
    };
    if successor.is_some() {
        replaced(&line)?;
        ADMITTED.set(Some(intent));
        LAUNCHED.set(base.launch.clone());
        return Ok(());
    }
    let admit = |held: &Held| {
        admitted(held, &intent.volume, tenure)?;
        intended_of(held, &intent)?;
        Ok((held.generation, held.attempts, LOST.to_owned()))
    };
    let (before, after) = (store.superseded)(lock, &intent.volume, &admit)?;
    let change = Change {
        former: side_of(former, &before),
        successor: side_of(&device.serial, &after),
        report: Report::Harness,
    };
    published(dir, &name, &change_record(base, made, &change))?;
    replaced(&line)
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
fn resumed<L>(
    base: &Base,
    lock: &L,
    (device, event): (&super::measure::Device, Event),
    intent: &Intent,
    (stated, successor): &(Option<String>, Option<String>),
    store: &Store<'_, L>,
) -> Result<bool, String> {
    use super::record::{Binding, IDENTITY};
    let dir = base.state.as_path();
    let named = event == Event::Replace
        && successor.as_deref() == Some(intent.volume.as_str())
        && stated.as_deref() == Some(intent.active.as_str())
        && device.serial == intent.successor
        && standing(dir, base).as_deref() == Some(intent.successor.as_str())
        && device.step == Binding::Bind
        && device.bound.is_none()
        && super::measure::fits(base.bytes, device.size);
    let store_dir = std::fs::symlink_metadata(dir.join(crate::soak::STORE_DIR));
    let clear = unchanged(dir).is_ok()
        && unstaged(dir, &[IDENTITY]).is_ok()
        && super::measure::marked(dir, &device.boot).is_ok()
        && store_dir.is_ok_and(|store| store.is_dir());
    if !named || !clear {
        return Ok(false);
    }
    let read = Base {
        launch: None,
        ..base.clone()
    };
    let last = super::exercise::last_start(dir)
        .map_err(|error| format!("the start history: {:?}", error.kind()))?;
    for ordinal in intent.ordinal..=last {
        if opening(dir, ordinal, &read)?.is_some() || super::exercise::entered(dir, ordinal, &read)?
        {
            return Ok(false);
        }
    }
    let held = (store.held)(lock)?;
    let former = &intent.former;
    let tenure = session_of(former.generation, former.attempts);
    let tenure = tenure.map(|session| (former.generation, session));
    Ok(
        tenure.is_some_and(|tenure| admitted(&held, &intent.volume, tenure).is_ok())
            && intended_of(&held, intent).is_ok()
            && held.owner == former.owner,
    )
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
    if let Some(intent) = pending(base)? {
        if !resumed(base, lock, (&device, event), &intent, &volumes, store)? {
            return Err(self::cut(&intent));
        }
        ADMITTED.set(Some(intent));
        LAUNCHED.set(base.launch.clone());
        return Ok(device);
    }
    if !super::measure::fits(base.bytes, device.size) {
        return Ok(device);
    }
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
    intent: &Intent,
    (boot, now_us): (&str, Option<u64>),
    store: &Store<'_, L>,
) -> Result<(), Unsuperseded> {
    use super::exercise::{ending, started};
    let refused = Unsuperseded::Refused;
    let dir = base.state.as_path();
    let (first, ordinal) = last(dir)?;
    let name = record_name(GENERATION, ordinal);
    if standing(dir, base).as_deref() != Some(intent.successor.as_str()) {
        return Err(refused(
            "the identity record names another device than the successor".to_owned(),
        ));
    }
    if first < intent.ordinal {
        return Err(refused(format!(
            "start {} is not on record",
            intent.ordinal
        )));
    }
    let read = Base {
        launch: None,
        ..base.clone()
    };
    for ordinal in intent.ordinal..first {
        let owned = opening(dir, ordinal, &read).map_err(refused)?.is_some()
            || super::exercise::entered(dir, ordinal, &read).map_err(refused)?;
        if owned {
            return Err(refused(format!(
                "start {ordinal} reached its owner and is not the last start"
            )));
        }
    }
    if intended(dir, intent.ordinal, base)
        .map_err(refused)?
        .as_ref()
        != Some(intent)
    {
        return Err(refused(format!(
            "{} is not the record this start wrote",
            record_name(INTENT, intent.ordinal)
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
    let lost = open.open == Opened::Refused && open.reason_code == LOST;
    let Some(tenure) = open.generation.zip(open.session).filter(|_| lost) else {
        return Err(refused(format!(
            "start {first}'s open record reads {} {}, and a blank disk reads refused {LOST}",
            open.open.word(),
            open.reason_code
        )));
    };
    if ending(dir, first, base).map_err(refused)? != Some((1, false)) {
        return Err(refused(format!(
            "the owner of start {first} left no failed end record"
        )));
    }
    if !super::exercise::entered(dir, first, base).map_err(refused)? {
        return Err(refused(format!("start {first} left no tenure record")));
    }
    let began = started(dir, first, base).map_err(refused)?;
    let elapsed_us = now_us.and_then(|now| now.checked_sub(began.monotonic_us));
    let admit = |held: &Held| {
        admitted(held, &intent.volume, tenure)?;
        intended_of(held, intent)?;
        Ok((held.generation, held.attempts, open.reason_code.clone()))
    };
    let (before, after) = (store.superseded)(lock, &intent.volume, &admit)?;
    let change = Change {
        former: side_of(&intent.former.serial, &before),
        successor: side_of(&intent.successor, &after),
        report: Report::Open {
            ordinal: first,
            code: open.reason_code.clone(),
            elapsed_us,
        },
    };
    published(dir, &name, &change_record(base, ordinal, &change))
}

#[cfg(test)]
pub(crate) type Locked<'l> =
    &'l dyn Fn(&super::binding::OwnerLock, &Base, &str) -> Result<(), Unsuperseded>;

#[cfg(test)]
pub(crate) fn between_by(
    var: super::commands::Var<'_>,
    (owner, boot): (u32, Option<String>),
    launch: Option<super::inputs::Launch>,
    locked: Locked<'_>,
) -> Result<(), Unsuperseded> {
    use super::commands::{BUSY, LIFECYCLE, launch_of, lifecycle, pinned, state_held, within};
    let refused = Unsuperseded::Refused;
    let exercise = Exercise::read(var).map_err(refused)?;
    let held = state_held(&exercise.base.state, owner).map_err(refused)?;
    let reopened = launch_of(&held).map_err(refused)?;
    if launch
        .as_ref()
        .is_some_and(|first| first.state != reopened.state)
    {
        return Err(refused(
            "the state directory is another than the first owner's start held".to_owned(),
        ));
    }
    let base = Base {
        state: pinned(&held),
        launch,
        ..exercise.base
    };
    let cycle = lifecycle(&within(&held)).map_err(|error| match error.kind() {
        std::io::ErrorKind::WouldBlock => refused(BUSY.to_owned()),
        kind => Unsuperseded::Failed(format!("{LIFECYCLE}: {kind:?}")),
    })?;
    let lock = super::binding::OwnerLock::acquire(&base.state)
        .map_err(|error| refused(format!("the owner lock: {:?}", error.kind())))?;
    super::device::held_dir(&lock, &base.state).map_err(|cut| refused(cut.what))?;
    let boot = boot.ok_or_else(|| refused("the host's boot id is unreadable".to_owned()))?;
    let ended = locked(&lock, &base, &boot);
    drop(lock);
    drop(cycle);
    ended
}

#[cfg(test)]
fn between(var: super::commands::Var<'_>, intent: &Intent) -> Result<(), Unsuperseded> {
    let host = super::binding::Host::system();
    let boot = host.instance_and_boot().map(|(_, boot)| boot);
    between_by(var, (0, boot), LAUNCHED.take(), &|lock, base, boot| {
        let store = Store {
            held: &super::binding::shard_held,
            superseded: &super::binding::superseded,
        };
        let now_us = super::measure::clock_us();
        observed_by(base, &lock.0, intent, (boot, now_us), &store)
    })
}

#[cfg(test)]
pub(crate) type Pass<'p> = &'p dyn Fn(super::commands::Var<'_>) -> i32;

#[cfg(test)]
pub(crate) fn finished_of(base: &Base) -> Option<String> {
    let dir = base.state.as_path();
    let serial = standing(dir, base)?;
    unfinished(base).ok()?;
    let intents = ordinals(dir, INTENT).ok()?;
    (intents.into_iter())
        .filter_map(|ordinal| intended(dir, ordinal, base).ok().flatten())
        .find(|intent| intent.successor == serial)
        .map(|intent| intent.volume)
}

#[cfg(test)]
fn finished(var: super::commands::Var<'_>) -> Option<String> {
    let exercise = Exercise::read(var).ok()?;
    let held = super::commands::state_held(&exercise.base.state, 0).ok()?;
    finished_of(&Base {
        state: super::commands::pinned(&held),
        ..exercise.base
    })
}

#[cfg(test)]
pub(crate) type Between<'b> = (
    &'b dyn Fn() -> Option<String>,
    &'b dyn Fn(&Intent) -> Result<(), Unsuperseded>,
);

#[cfg(test)]
pub(crate) fn started_by(
    var: super::commands::Var<'_>,
    pass: Pass<'_>,
    (named, successor): (&str, Result<Option<String>, String>),
    (finished, between): Between<'_>,
) -> i32 {
    let successor = match successor {
        Ok(successor) => successor,
        Err(reason) => return super::commands::exited(2, &reason),
    };
    let under = |volume: &str| {
        let volume = std::ffi::OsString::from(volume);
        pass(&|name| match name == named {
            true => Some(volume.clone()),
            false => var(name),
        })
    };
    if let Some(volume) = successor.as_ref().and_then(|_| finished()) {
        return under(&volume);
    }
    ADMITTED.set(None);
    REPORTED.set(false);
    SUCCESSOR.set(successor);
    let first = pass(var);
    SUCCESSOR.set(None);
    let refused_open = REPORTED.replace(false) && first == 1;
    let Some(intent) = ADMITTED.take().filter(|_| refused_open) else {
        return first;
    };
    if let Some((exit, why)) = told(between(&intent)) {
        return super::commands::exited(exit, &why);
    }
    under(&intent.volume)
}

#[cfg(test)]
pub(crate) fn started(
    var: super::commands::Var<'_>,
    pass: Pass<'_>,
    volume: (&str, Result<Option<String>, String>),
) -> i32 {
    started_by(
        var,
        pass,
        volume,
        (&|| finished(var), &|intent| between(var, intent)),
    )
}
