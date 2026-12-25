//! In a return event, the former disk reappears after its successor.

use std::path::Path;

use serde_json::Value;

use super::exercise::{Exercise, blank_book, identity_serial, ordinals};
use super::inputs::Base;
use super::ledger::{Book, Header, Ledger};
use super::owner::Opened;
use super::pattern::Pattern;
use super::replace::{Change, GENERATION, changed, session_of};
use super::rules::{Arm, Composition, Event, Opening};

pub(crate) const SUPERSEDED: &str = "store-superseded";

pub(crate) fn change_of(dir: &Path, base: &Base) -> Result<Option<Change>, String> {
    let made = ordinals(dir, GENERATION)
        .map_err(|error| format!("the generation records: {:?}", error.kind()))?;
    match made.as_slice() {
        [] => Ok(None),
        [ordinal] => changed(dir, *ordinal, base),
        _ => Err("more than one generation record stands in the state directory".to_owned()),
    }
}

fn former(ledger: &Ledger, successor: u64) -> usize {
    let earlier = |line: &&super::ledger::Line| line.session >> 32 < successor;
    ledger.lines.iter().take_while(earlier).count()
}

/// `Some(written)` counts the ledger lines the returned pattern follows. It requires an `opening` accepted at the recorded successor generation and a nonempty ledger whose lines all predate that generation and match the prefix of `pattern` by `op`, `key`, and `version`.
pub(crate) fn second(
    exercise: &Exercise,
    opening: &Opening,
    pattern: Pattern,
) -> Result<(Pattern, Option<usize>), String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let successor = change_of(dir, base)?.map(|change| change.successor.generation);
    let succeeded = opening.open != Opened::Refused && opening.generation == successor;
    let Some(successor) = successor.filter(|_| succeeded) else {
        return Ok((pattern, None));
    };
    let Some((ledger, _)) = Book::open(dir, &exercise.header())? else {
        return Ok((pattern, None));
    };
    let written = ledger.lines.len();
    let held = (ledger.lines.iter()).map(|line| (line.op, line.key, line.version));
    let follows = (pattern.steps().take(written))
        .map(|act| (act.op, act.key, act.version))
        .eq(held);
    if written == 0 || former(&ledger, successor) != written || !follows {
        return Ok((pattern, None));
    }
    let base = pattern.above(written)?;
    Ok((pattern.starting_at(base)?, Some(written)))
}

pub(crate) fn book(dir: &Path, header: &Header, follows: Option<usize>) -> Result<Book, String> {
    let Some(written) = follows else {
        return blank_book(dir, header);
    };
    match Book::open(dir, header)? {
        Some((ledger, book)) if ledger.lines.len() == written => Ok(book),
        _ => Err("the ledger changed behind fill's read of its first pattern".to_owned()),
    }
}

pub(crate) fn patterned(exercise: &Exercise, pattern: Pattern) -> Result<Pattern, String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let Some(change) = change_of(dir, base)? else {
        return Ok(pattern);
    };
    let Some((ledger, _)) = Book::open(dir, &exercise.header())? else {
        return Ok(pattern);
    };
    let written = former(&ledger, change.successor.generation);
    match ledger.lines.get(written) {
        Some(first) if written > 0 => {
            (pattern.behind(written, first.version)).map_err(|why| format!("the ledger: {why}"))
        }
        _ => Ok(pattern),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Former {
    Unchanged,
    Changed,
    Tenured,
    Untenured,
}

/// `recorded` returns `Ok(None)` immediately for non-`Return` events. For `Return` on `Arm::Control`, it propagates `change_of` errors before returning `Ok(None)`. A fixture refusal with reason `SUPERSEDED` qualifies as `Tenured` when the identity serial matches `former.serial`, `open.generation` matches `former.generation`, `open.session` matches the session derived from `former.generation` and `former.attempts`, and every ledger line in the pre-successor prefix belongs to the former generation at or below that session.
pub(crate) fn recorded(exercise: &Exercise, open: &Opening) -> Result<Option<Former>, String> {
    if exercise.event != Event::Return {
        return Ok(None);
    }
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let change = change_of(dir, base)?;
    if exercise.arm == Arm::Control {
        return Ok(None);
    }
    let superseded = open.composition == Composition::Fixture
        && open.open == Opened::Refused
        && open.reason_code == SUPERSEDED;
    let former = match change {
        None if superseded => Former::Untenured,
        None => Former::Unchanged,
        Some(_) if !superseded => Former::Changed,
        Some(change) => {
            let (former, successor) = (change.former, change.successor.generation);
            let tenure = session_of(former.generation, former.attempts);
            let named = identity_serial(dir, base).is_ok_and(|serial| serial == former.serial);
            let tenured = open.generation == Some(former.generation)
                && tenure.is_some_and(|tenure| open.session == Some(tenure));
            let ledger = Book::open(dir, &exercise.header())?.map(|(ledger, _)| ledger);
            let first = ledger.as_ref().map_or(&[][..], |ledger| {
                &ledger.lines[..self::former(ledger, successor)]
            });
            let under = first.iter().all(|line| {
                line.session >> 32 == former.generation
                    && tenure.is_some_and(|tenure| line.session <= tenure)
            });
            match named && tenured && under {
                true => Former::Tenured,
                false => Former::Untenured,
            }
        }
    };
    Ok(Some(former))
}

pub(crate) fn ruled(mut result: Value, former: Option<Former>) -> Value {
    let passed = result["ok"] == true;
    match former {
        None | Some(Former::Unchanged) => {}
        Some(Former::Tenured) if passed => {}
        Some(Former::Changed) if passed => result["order"] = "unshown".into(),
        Some(Former::Changed | Former::Tenured | Former::Untenured) => {
            result["ok"] = false.into();
            result["reason_code"] = "check:5".into();
            if let Some(members) = result.as_object_mut() {
                members.remove("order");
            }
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
    if change.former.serial != device.serial || change.successor.serial != named {
        return Ok(());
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

/// On `Event::Return`, `refused` attributes a sessionless `store` refusal to the former generation when `former.serial == serial`, `former.generation < successor.generation`, and `held()` returns the successor generation with an active volume distinct from the supplied `Some(volume)`. If `session_of(former.generation, former.attempts)` yields an activated session, `refused` sets `reason_code` to `SUPERSEDED` and records the former generation and that session. Otherwise `refused` preserves `record`.
#[cfg(test)]
pub(crate) fn refused(
    exercise: &Exercise,
    (serial, volume): (&str, Option<String>),
    held: impl FnOnce() -> Result<super::replace::Held, String>,
    record: super::owner::OpenRecord,
) -> super::owner::OpenRecord {
    let unsessioned =
        record.open == Opened::Refused && record.reason_code == "store" && record.session.is_none();
    if exercise.event != Event::Return || !unsessioned {
        return record;
    }
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let read = change_of(dir, base).ok().flatten().zip(held().ok());
    let tenure = read.and_then(|(change, held)| {
        let (former, successor) = (change.former, change.successor);
        let superseded = former.serial == serial
            && former.generation < successor.generation
            && held.generation == successor.generation
            && volume.is_some_and(|volume| volume != held.active);
        let session = session_of(former.generation, former.attempts)
            .filter(|session| crate::storage::Session::is_activated(*session));
        session
            .filter(|_| superseded)
            .map(|session| (former.generation, session))
    });
    let Some((generation, session)) = tenure else {
        return record;
    };
    super::owner::OpenRecord {
        reason_code: SUPERSEDED.to_owned(),
        generation: Some(generation),
        session: Some(session),
        ..record
    }
}
