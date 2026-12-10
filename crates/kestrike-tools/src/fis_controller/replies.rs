//! Shape checks of decoded `ec2` and `fis` replies, and [`TERMINAL`], the ended experiment states.
//! Reply readers that return `Option` use `None` for a shape mismatch.
//! [`faulting`] and [`partial`] return `Some` for every experiment [`observed`] accepts.
//!
//! [`experiment`] makes up to three `get-experiment` calls and sleeps one poll after each reply
//! [`observed`] refuses, the third included.

use std::ffi::OsString;

use super::aws::words;
use super::deadline::{Deadlines, call};
use super::failure::Failure;
use super::operator::Operator;
use super::seam::Seam;
use crate::host_stop::Record;
use crate::json::{Object, Value};
use crate::text::Text;

pub const TERMINAL: [&str; 4] = ["completed", "stopped", "failed", "cancelled"];

pub fn terminal(status: &Text) -> bool {
    TERMINAL.iter().any(|state| *status == *state)
}

pub(super) fn object(value: &Value) -> Option<&Object> {
    match value {
        Value::Object(members) => Some(members),
        _ => None,
    }
}

fn is(value: Option<&Value>, text: &str) -> bool {
    matches!(value, Some(Value::String(found)) if *found == text)
}

/// Whether a listing reply is one page of several: an object whose `nextToken` or `NextToken` is
/// present and not null. The empty string, zero and `false` each mark a page.
pub fn paged(response: &Value) -> bool {
    object(response).is_some_and(|members| {
        ["nextToken", "NextToken"]
            .iter()
            .any(|key| !matches!(members.get(key), None | Some(Value::Null)))
    })
}

/// The nonempty string `id` of the object `kind` in an object reply. None marks a lost reply.
pub fn acknowledged<'a>(reply: &'a Value, kind: &str) -> Option<&'a Text> {
    let found = object(reply)?.get(kind)?;
    match object(found)?.get("id")? {
        Value::String(id) if !id.is_empty() => Some(id),
        _ => None,
    }
}

/// Whether a `describe-volumes` reply has the shape the target check reads: an object whose `Volumes`
/// is an array of objects, each with a string `VolumeId` and `VolumeType`, a `MultiAttachEnabled`
/// that is a boolean or null where present, `Attachments`, where present, an array of objects each
/// with a string `InstanceId` and a string `State` where present, and `Tags`, where present, an array
/// of objects each with a string `Key` and `Value`.
pub fn readable(described: &Value) -> bool {
    let Some(Value::Array(volumes)) = object(described).and_then(|reply| reply.get("Volumes"))
    else {
        return false;
    };
    volumes.iter().all(|volume| {
        let Some(fields) = object(volume) else {
            return false;
        };
        let string = |key| matches!(fields.get(key), Some(Value::String(_)));
        let listed = |key, item: &dyn Fn(&Object) -> bool| match fields.get(key) {
            None => true,
            Some(Value::Array(items)) => items.iter().all(|one| object(one).is_some_and(item)),
            Some(_) => false,
        };
        let attachment = |one: &Object| {
            matches!(one.get("InstanceId"), Some(Value::String(_)))
                && matches!(one.get("State"), None | Some(Value::String(_)))
        };
        let tag = |one: &Object| {
            matches!(one.get("Key"), Some(Value::String(_)))
                && matches!(one.get("Value"), Some(Value::String(_)))
        };
        string("VolumeId")
            && string("VolumeType")
            && matches!(
                fields.get("MultiAttachEnabled"),
                None | Some(Value::Bool(_) | Value::Null)
            )
            && listed("Attachments", &attachment)
            && listed("Tags", &tag)
    })
}

/// The object `experiment` of a `get-experiment` reply, when its `state` is an object with a string
/// `status` and its `actions`, where present, is an object of objects, each with a `state` that is an
/// object where present.
pub fn observed(got: &Value) -> Option<&Value> {
    let experiment = object(got)?.get("experiment")?;
    let fields = object(experiment)?;
    let state = object(fields.get("state")?)?;
    if !matches!(state.get("status"), Some(Value::String(_))) {
        return None;
    }
    if let Some(actions) = fields.get("actions") {
        let sound = object(actions)?.iter().all(|(_, action)| {
            object(action)
                .is_some_and(|action| matches!(action.get("state"), None | Some(Value::Object(_))))
        });
        if !sound {
            return None;
        }
    }
    Some(experiment)
}

/// The entries of the array `collection` in an object reply, when each entry is an object with a
/// string `id` and each member of the entry that `objects` names is an object where present.
pub fn listed<'a>(response: &'a Value, collection: &str, objects: &[&str]) -> Option<&'a [Value]> {
    let Value::Array(entries) = object(response)?.get(collection)? else {
        return None;
    };
    admitted(entries, objects).then_some(entries.as_slice())
}

/// Whether each of `entries` is an object with a string `id` whose members that `objects` names
/// are objects where present.
pub(super) fn admitted(entries: &[Value], objects: &[&str]) -> bool {
    entries.iter().all(|entry| {
        object(entry).is_some_and(|found| {
            matches!(found.get("id"), Some(Value::String(_)))
                && objects
                    .iter()
                    .all(|field| matches!(found.get(field), None | Some(Value::Object(_))))
        })
    })
}

/// Python's `value.get(key, {})`: the member, `empty` where absent, and none where `value` is no
/// object.
fn get_or_empty<'a>(value: &'a Value, key: &str, empty: &'a Value) -> Option<&'a Value> {
    Some(object(value)?.get(key).unwrap_or(empty))
}

/// Whether the experiment's state and its `fault` action's state both have the status `running`.
/// A status other than `running` gives false before the actions are read. None for an experiment
/// with no state object holding a `status`, and, at a status of `running`, for an `actions`, a
/// `fault` or a fault's `state` that is present and no object.
pub fn faulting(experiment: &Value) -> Option<bool> {
    let state = object(object(experiment)?.get("state")?)?;
    if !is(Some(state.get("status")?), "running") {
        return Some(false);
    }
    let empty = Value::Object(Object::new());
    let actions = get_or_empty(experiment, "actions", &empty)?;
    let fault = get_or_empty(actions, "fault", &empty)?;
    let fault_state = get_or_empty(fault, "state", &empty)?;
    Some(is(object(fault_state)?.get("status"), "running"))
}

/// Whether an action reports the status `failed`: `Some(true)` at the first such action in document
/// order, `Some(false)` when no action reports it.
/// The experiment, its `actions` and each action and action `state` read before that stop must be
/// objects where present; any other type gives `None`.
pub fn partial(experiment: &Value) -> Option<bool> {
    let empty = Value::Object(Object::new());
    let actions = object(get_or_empty(experiment, "actions", &empty)?)?;
    for (_, action) in actions.iter() {
        let state = get_or_empty(action, "state", &empty)?;
        if is(object(state)?.get("status"), "failed") {
            return Some(true);
        }
    }
    Some(false)
}

/// `experiment` makes up to three `fis get-experiment` calls for `id` within `deadline`, and returns
/// the first experiment that [`observed`] accepts.
/// If [`words`] returns `None`, `experiment` treats all three tries as unread replies.
///
/// # Errors
///
/// `experiment` propagates the errors of [`call`] at each try and of [`Deadlines::nap`] at each
/// sleep. A request that an argument cannot carry returns the signal `record.read()` raises and
/// the failure of [`Seam::command`].
pub fn experiment(
    seam: &mut impl Seam,
    deadlines: &Deadlines,
    record: &mut Record<'_>,
    operator: &Operator,
    id: &Text,
    deadline: Option<f64>,
) -> Result<Option<Value>, Failure> {
    let (fis, get, flag) = (
        Text::from("fis"),
        Text::from("get-experiment"),
        Text::from("--id"),
    );
    let request = words(&[&fis, &get, &flag, id], operator);
    for _ in 0..3 {
        let got = ask(seam, deadlines, record, request.as_deref(), deadline)?;
        if let Some(got) = got
            && observed(&got).is_some()
            && let Value::Object(mut reply) = got
        {
            return Ok(reply.remove("experiment"));
        }
        deadlines.nap(seam.clocks(), record, &[deadline])?;
    }
    Ok(None)
}

/// `words` is `None` for a request that an argument cannot carry. That request still meets
/// [`Seam::command`], so an `--aws` command that does not split into words fails the phase at its
/// first request, whatever the request holds.
///
/// # Errors
///
/// `ask` propagates errors from [`call`]. For `None`, it propagates the signal `record.read()`
/// raises and the failure of [`Seam::command`].
pub(super) fn ask(
    seam: &mut impl Seam,
    deadlines: &Deadlines,
    record: &mut Record<'_>,
    words: Option<&[OsString]>,
    deadline: Option<f64>,
) -> Result<Option<Value>, Failure> {
    match words {
        Some(words) => call(seam, deadlines, record, words, deadline),
        None => {
            record.read()?;
            seam.command()?;
            Ok(None)
        }
    }
}
