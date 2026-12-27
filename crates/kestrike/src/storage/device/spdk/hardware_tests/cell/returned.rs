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

pub(crate) const RETIRED: Option<&str> = None;

pub(crate) fn code_of(composition: Composition) -> Option<&'static str> {
    match composition {
        Composition::Fixture => Some(SUPERSEDED),
        Composition::Cache { .. } => RETIRED,
    }
}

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

pub(crate) fn succeeded(exercise: &Exercise, opening: &Opening) -> Result<Option<u64>, String> {
    if !reads(exercise.event) {
        return Ok(None);
    }
    let changed = change_of(&exercise.base.state, &exercise.base)?;
    let successor = changed
        .filter(|changed| stepped(&changed.change).is_some())
        .map(|changed| changed.change.successor.generation);
    Ok(successor.filter(|_| opening.open != Opened::Refused && opening.generation == successor))
}

pub(crate) fn second(
    exercise: &Exercise,
    opening: &Opening,
    pattern: Pattern,
) -> Result<(Pattern, Option<Book>), String> {
    let dir = exercise.base.state.as_path();
    let successor = succeeded(exercise, opening)?;
    let recorded = super::state::read(dir, super::commands::PATTERN)
        .map_err(|error| format!("the pattern record: {:?}", error.kind()))?;
    let Some(successor) = successor.filter(|_| recorded.is_some()) else {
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

fn held(exercise: &Exercise, last: u64, (open, code): (&Opening, &str), changed: &Changed) -> bool {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let (former, successor) = (&changed.change.former, &changed.change.successor);
    let accepted = |open: &Opening, generation: u64| {
        open.open != Opened::Refused && open.generation == Some(generation)
    };
    let superseded = |open: &Opening| open.open == Opened::Refused && open.reason_code == code;
    let passed = |start: &Option<Option<Opening>>| *start == Some(None);
    let tenure = stepped(&changed.change);
    let named = identity_serial(dir, base).is_ok_and(|serial| serial == former.serial);
    let named_tenure = match open.composition {
        Composition::Fixture => (Some(former.generation), tenure),
        Composition::Cache { .. } => (Some(successor.generation), open.session),
    };
    let tenured = tenure.is_some() && (open.generation, open.session) == named_tenure;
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
    let code = code_of(open.composition);
    let returned = recorded_as(exercise, last, (open, code), changed)?;
    if code.is_none() && open.open == Opened::Refused {
        super::commands::told(format_args!(
            "start {last} of the returned disk ended refused as {}, and no code is stated for this owner",
            open.reason_code
        ));
    }
    Some(returned)
}

pub(crate) fn recorded_as(
    exercise: &Exercise,
    last: u64,
    (open, code): (&Opening, Option<&str>),
    changed: Option<&Changed>,
) -> Option<bool> {
    if exercise.event != Event::Return || exercise.arm == Arm::Control {
        return None;
    }
    let named = |code: &&str| open.open == Opened::Refused && open.reason_code == *code;
    match (changed, code) {
        (None, Some(_)) => code.filter(named).map(|_| false),
        (None, None) => None,
        (Some(changed), _) => Some(
            code.filter(named)
                .is_some_and(|code| held(exercise, last, (open, code), changed)),
        ),
    }
}

pub(crate) fn tenured(exercise: &Exercise, open: Opening, changed: Option<&Changed>) -> Opening {
    let refused = exercise.event == Event::Return
        && open.open == Opened::Refused
        && matches!(open.composition, Composition::Cache { .. });
    let read = |changed: &&Changed| open.generation == Some(changed.change.successor.generation);
    match changed.filter(|_| refused).filter(read) {
        Some(Changed { change, .. }) => Opening {
            generation: Some(change.former.generation),
            session: stepped(change),
            ..open
        },
        None => open,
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
