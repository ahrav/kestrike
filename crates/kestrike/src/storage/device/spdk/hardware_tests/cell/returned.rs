//! In a return event, the former disk reappears after its successor.

use std::path::Path;

use serde_json::Value;

use super::exercise::{Exercise, identity_serial, opening, ordinals, started};
use super::inputs::Base;
use super::ledger::{Book, Ledger, Line};
use super::owner::Opened;
use super::pattern::Pattern;
use super::replace::{Change, GENERATION, changed, session_of};
use super::rules::{Arm, Composition, Event, Opening, follows};

pub(crate) const SUPERSEDED: &str = "store-superseded";

/// `Changed` is the cycle's generation record with its ordinal. `rounds` holds the sessions of the ledger's two rounds when each round is whole and stands under one session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Changed {
    pub(crate) ordinal: u64,
    pub(crate) change: Change,
    pub(crate) rounds: Option<(u64, u64)>,
}

pub(crate) fn listed(dir: &Path, base: &Base, made: &[u64]) -> Result<Option<Changed>, String> {
    let ordinal = match made {
        [] => return Ok(None),
        [ordinal] => *ordinal,
        _ => {
            return Err("more than one generation record stands in the state directory".to_owned());
        }
    };
    let change = changed(dir, ordinal, base)?.ok_or_else(|| {
        let name = super::exercise::record_name(GENERATION, ordinal);
        format!("{name} stood in the listing and stands no longer")
    })?;
    let rounds = None;
    Ok(Some(Changed {
        ordinal,
        change,
        rounds,
    }))
}

pub(crate) fn change_of(dir: &Path, base: &Base) -> Result<Option<Changed>, String> {
    let made = ordinals(dir, GENERATION)
        .map_err(|error| format!("the generation records: {:?}", error.kind()))?;
    listed(dir, base, &made)
}

fn reads(event: Event) -> bool {
    matches!(event, Event::Replace | Event::Return)
}

fn stepped(change: &Change) -> Option<u64> {
    let (former, successor) = (&change.former, &change.successor);
    let next = former.generation.checked_add(1) == Some(successor.generation);
    session_of(former.generation, former.attempts)
        .filter(|session| crate::storage::Session::is_activated(*session))
        .filter(|_| next && successor.attempts == 0)
}

fn rows<'l>(lines: &'l [Line]) -> impl Iterator<Item = (super::ops::Op, u64, u64)> + 'l {
    lines.iter().map(|line| (line.op, line.key, line.version))
}

fn prefix(pattern: &Pattern, ledger: &Ledger, successor: u64) -> Option<usize> {
    let earlier = |line: &&Line| line.session >> 32 < successor;
    let written = ledger.lines.iter().take_while(earlier).count();
    let acts = (pattern.steps().take(written)).map(|act| (act.op, act.key, act.version));
    (written > 0 && acts.eq(rows(&ledger.lines[..written]))).then_some(written)
}

pub(crate) fn second(
    exercise: &Exercise,
    opening: &Opening,
    pattern: Pattern,
) -> Result<(Pattern, Option<Book>), String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    if !reads(exercise.event) {
        return Ok((pattern, None));
    }
    let change = change_of(dir, base)?.map(|changed| changed.change);
    let successor = (change.as_ref())
        .filter(|change| stepped(change).is_some())
        .map(|change| change.successor.generation);
    let succeeded = opening.composition == Composition::Fixture
        && opening.open != Opened::Refused
        && opening.generation == successor;
    let recorded = super::state::read(dir, super::commands::PATTERN)
        .map_err(|error| format!("the pattern record: {:?}", error.kind()))?;
    let Some(successor) = successor.filter(|_| succeeded && recorded.is_some()) else {
        return Ok((pattern, None));
    };
    let Some((ledger, book)) = Book::open(dir, &exercise.header())? else {
        return Ok((pattern, None));
    };
    let written = ledger.lines.len();
    if prefix(&pattern, &ledger, successor) != Some(written) {
        return Ok((pattern, None));
    }
    let base = pattern.above(written)?;
    Ok((pattern.starting_at(base)?, Some(book)))
}

pub(crate) fn patterned(
    exercise: &Exercise,
    pattern: Pattern,
) -> Result<(Pattern, Option<Changed>), String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    if !reads(exercise.event) {
        return Ok((pattern, None));
    }
    let Some(mut changed) = change_of(dir, base)? else {
        return Ok((pattern, None));
    };
    if exercise.event == Event::Return && exercise.arm == Arm::Event {
        let recorded = super::state::read(dir, super::commands::PATTERN)
            .map_err(|error| format!("the pattern record: {:?}", error.kind()))?;
        if recorded.is_none() {
            let absent = "no pattern record stands behind the cycle's generation change";
            return Err(absent.to_owned());
        }
    }
    let Some((ledger, _)) = Book::open(dir, &exercise.header())? else {
        return Ok((pattern, Some(changed)));
    };
    let successor = changed.change.successor.generation;
    let written = prefix(&pattern, &ledger, successor);
    let rest = written.map_or(&[][..], |written| &ledger.lines[written..]);
    let second = rest.first().filter(|_| !follows(&pattern, &ledger));
    let Some((written, first)) = written.zip(second) else {
        return Ok((pattern, Some(changed)));
    };
    let cycle = (pattern.clone().behind(written, first.version))
        .map_err(|why| format!("the ledger: {why}"))?;
    let read = rows(&ledger.lines);
    let whole = written == pattern.steps().count()
        && read.eq(cycle.steps().map(|act| (act.op, act.key, act.version)));
    let under = |lines: &[Line]| {
        let session = lines.first().map(|line| line.session);
        session.filter(|session| lines.iter().all(|line| line.session == *session))
    };
    changed.rounds = (under(&ledger.lines[..written]).zip(under(rest))).filter(|_| whole);
    Ok((cycle, Some(changed)))
}

fn start_of(dir: &Path, base: &Base, ordinal: u64) -> Option<Option<Opening>> {
    let base = &Base {
        launch: None,
        ..base.clone()
    };
    match opening(dir, ordinal, base) {
        Ok(Some((open, _))) => Some(Some(open)),
        Ok(None) => {
            let whole = started(dir, ordinal, base).is_ok();
            (whole && super::commands::unentered(dir, ordinal).is_ok()).then_some(None)
        }
        Err(_) => None,
    }
}

fn held(exercise: &Exercise, last: u64, open: &Opening, changed: &Changed) -> bool {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let (former, successor) = (&changed.change.former, &changed.change.successor);
    let accepted = |open: &Opening, generation: u64| {
        open.open != Opened::Refused && open.generation == Some(generation)
    };
    let superseded =
        |open: &Opening| open.open == Opened::Refused && open.reason_code == SUPERSEDED;
    let passed = |start: &Option<Option<Opening>>| *start == Some(None);
    let tenure = stepped(&changed.change);
    let named = identity_serial(dir, base).is_ok_and(|serial| serial == former.serial);
    let tenured = open.generation == Some(former.generation)
        && tenure.is_some_and(|tenure| open.session == Some(tenure));
    let mut behind = (changed.ordinal..=last).map(|ordinal| start_of(dir, base, ordinal));
    let b = behind.find(|start| !passed(start)).flatten().flatten();
    let b = b.filter(|b| accepted(b, successor.generation));
    let refused =
        behind.all(|start| start.is_some_and(|open| open.is_none_or(|open| superseded(&open))));
    let mut earlier = (1..changed.ordinal)
        .rev()
        .map(|ordinal| start_of(dir, base, ordinal));
    let unopened = |start: &Option<Option<Opening>>| {
        passed(start) || matches!(start, Some(Some(open)) if open.open == Opened::Refused)
    };
    let a = earlier.find(|start| !unopened(start)).flatten().flatten();
    let a = a.filter(|a| accepted(a, former.generation));
    let rounds = a.zip(b).and_then(|(a, b)| a.session.zip(b.session));
    let whole = rounds.is_some_and(|(a, _)| Some(a) <= tenure) && rounds == changed.rounds;
    named && tenured && refused && whole
}

pub(crate) fn recorded(
    exercise: &Exercise,
    last: u64,
    open: &Opening,
    changed: Option<&Changed>,
) -> Option<bool> {
    if exercise.event != Event::Return || exercise.arm == Arm::Control {
        return None;
    }
    let superseded = open.composition == Composition::Fixture
        && open.open == Opened::Refused
        && open.reason_code == SUPERSEDED;
    match changed {
        None => superseded.then_some(false),
        Some(changed) => Some(superseded && held(exercise, last, open, changed)),
    }
}

pub(crate) fn ruled(mut result: Value, held: Option<bool>) -> Value {
    let Some(held) = held else {
        return result;
    };
    if !(held && result["ok"] == true && result["order"] == "shown") {
        result["ok"] = false.into();
        result["reason_code"] = "check:5".into();
        if let Some(members) = result.as_object_mut() {
            members.remove("order");
        }
    }
    result
}

#[cfg(test)]
fn taken_again(base: &Base, device: &super::measure::Device) -> Result<(), (i32, String)> {
    use super::record::{Binding, IDENTITY, identity};
    let refused = |why: String| (2, why);
    let dir = base.state.as_path();
    let named = identity_serial(dir, base).ok();
    let Some(named) = named.filter(|named| *named != device.serial) else {
        return Ok(());
    };
    let Some(change) = change_of(dir, base).map_err(refused)? else {
        return Ok(());
    };
    let change = change.change;
    let other = change.former.serial != device.serial || change.successor.serial != named;
    if other || !super::measure::fits(base.bytes, device.size) {
        return Ok(());
    }
    if stepped(&change).is_none() {
        let unstepped = "the generation record's successor is not the generation behind its former";
        return Err(refused(unstepped.to_owned()));
    }
    if super::state::staged(dir, IDENTITY) {
        let staged = format!("an entry stands at the staging name of {IDENTITY}");
        return Err(refused(staged));
    }
    if device.step != Binding::Bind || device.bound.is_some() {
        return Err(refused(
            "a mappings record stands, so the successor's device was not released".to_owned(),
        ));
    }
    super::measure::marked(dir, &device.boot).map_err(refused)?;
    let line = identity(base, &device.serial, &device.namespace);
    super::state::publish(dir, IDENTITY, line.as_bytes())
        .map_err(|error| (1, format!("{IDENTITY}: {:?}", error.kind())))
}

#[cfg(test)]
pub(crate) fn readmitted(
    probed: Result<super::measure::Device, String>,
    (base, event): (&Base, Event),
    cut: &std::cell::Cell<Option<(i32, String)>>,
) -> Result<super::measure::Device, String> {
    let device = probed?;
    if event != Event::Return {
        return Ok(device);
    }
    let Err((exit, why)) = taken_again(base, &device) else {
        return Ok(device);
    };
    let why = format!("{}: return: {why}", super::inputs::Reader::name("EVENT"));
    cut.set(Some((exit, why.clone())));
    Err(why)
}

#[cfg(test)]
fn intended_names(dir: &Path, base: &Base, change: &Change) -> Option<(String, String)> {
    let made = ordinals(dir, super::replace::INTENT).ok()?;
    let read = |ordinal: u64| super::replace::intended(dir, ordinal, base).ok().flatten();
    let mut of = made.into_iter().filter_map(read).filter(|intent| {
        intent.former.serial == change.former.serial && intent.successor == change.successor.serial
    });
    of.next().map(|intent| (intent.active, intent.volume))
}
#[cfg(test)]
fn named(reason: &str) -> Option<(String, String)> {
    let stated = reason.strip_prefix("soak store: shard ")?;
    let (_, stated) = stated.split_once(" names ")?;
    let (active, stated) = stated.split_once(", not ")?;
    let (volume, _) = stated.split_once("; ")?;
    Some((active.to_owned(), volume.to_owned()))
}

#[cfg(test)]
pub(crate) fn refused(
    exercise: &Exercise,
    (serial, volume): (&str, Option<String>),
    held: impl FnOnce() -> Result<super::replace::Held, String>,
    record: super::owner::OpenRecord,
) -> super::owner::OpenRecord {
    let sessionless =
        record.open == Opened::Refused && record.reason_code == "store" && record.session.is_none();
    let said = (record.reason.as_deref().filter(|_| sessionless)).and_then(named);
    let Some((active, refused)) = said else {
        return record;
    };
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let Some(changed) = change_of(dir, base).ok().flatten() else {
        return record;
    };
    let (ordinal, change) = (changed.ordinal, changed.change);
    let tenure = stepped(&change).filter(|_| change.former.serial == serial);
    let Some(session) = tenure else {
        return record;
    };
    let stated = volume.is_some_and(|volume| volume == refused);
    if !stated || intended_names(dir, base, &change) != Some((refused, active.clone())) {
        return record;
    }
    let last = super::exercise::last_start(dir).unwrap_or(0);
    let mut behind = (ordinal..=last).map(|ordinal| start_of(dir, base, ordinal));
    let b = behind
        .find(|start| *start != Some(None))
        .flatten()
        .flatten();
    let opened = b.and_then(|b| b.session.filter(|_| b.open != Opened::Refused));
    let successor = change.successor.generation;
    let stands = |held: super::replace::Held| {
        held.generation == successor
            && held.active == active
            && opened.is_some()
            && session_of(held.generation, held.attempts) == opened
    };
    if !held().is_ok_and(stands) {
        return record;
    }
    super::owner::OpenRecord {
        reason_code: SUPERSEDED.to_owned(),
        generation: Some(change.former.generation),
        session: Some(session),
        ..record
    }
}
