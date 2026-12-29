//! A bounded child of the aggregate hands its parent one JSON document on standard output:
//! `{"value": <result>}` for a result, or `{"fault": "<class>: <reason>"}` for a judgment that
//! ended in a fault. The parent accepts an object that holds `value` and no `fault`, whatever
//! the exit code. A `fault` decides ahead of a `value`, and any other output is a crash that
//! names the child's wait status. A fault that stands for a refused reservation crosses with
//! its mark: the child writes the member `no_room`, true, beside `fault`, and the parent's
//! crash for that document carries the mark on. An output whose read finds no room in the
//! parent is a crash of the same mark that names the reservation and tells nothing of the
//! output. Parent and child are starts of one image, so each reads what the other writes.

use super::fault::Fault;
use super::shared::Crash;
use super::starts::Limit;
use crate::json::{self, Object, Text, Value};
use crate::text::text;

/// The most code points of a fault's reason that a child's document carries.
const FAULT_REASON: usize = 2000;

/// The member a child's document holds, true, beside the `fault` of a refused reservation.
const NO_ROOM: &str = "no_room";

/// `child_document` wraps an `Ok` value under `value` and an `Err` fault under `fault` as
/// `<class>: <reason>`, with the reason cut at [`FAULT_REASON`] code points. A fault of
/// [`Fault::found_no_room`] also writes the member [`NO_ROOM`] as true.
pub fn child_document(result: Result<Value, Fault>) -> Value {
    let mut document = Object::new();
    match result {
        Ok(value) => document.insert("value", value),
        Err(fault) => {
            let reason = Text::from_code_points(fault.reason().code_points().take(FAULT_REASON))
                .expect("the code points of a text");
            document.insert("fault", Value::String(text!(fault.class(), ": ", reason)));
            if fault.found_no_room() {
                document.insert(NO_ROOM, Value::Bool(true));
            }
        }
    }
    Value::Object(document)
}

/// `child_value` reads the document a child printed and returns its result. `what` names the
/// child's work and `code` is the child's exit code.
///
/// # Errors
///
/// `child_value` returns the crash `<what> ended with wait status <status> and no result` for
/// an output that is no JSON object with a `value` or a `fault`, where the status is the exit
/// code multiplied by 256, and `<what> failed: <fault>` for a document with a `fault`, as a
/// crash of [`Crash::no_room`] where the document holds [`NO_ROOM`] as true. A parse
/// of the output that finds no room is the crash `<what> printed an output whose read found no
/// room: <n> more bytes do not fit in memory`, of [`Crash::no_room`] as well: such a read says
/// nothing of what the child printed, so it is no output without a result.
pub fn child_value(what: &Text, code: u8, printed: &[u8]) -> Result<Value, Crash> {
    let document = match str::from_utf8(printed) {
        Ok(text) => {
            let read = json::try_parse(text.trim_end_matches('\n'));
            read.map_err(|unfit| no_room(what, unfit))?.ok()
        }
        Err(_) => None,
    };
    let Some(Value::Object(mut document)) = document else {
        return Err(no_result(what, code));
    };
    if let Some(fault) = document.remove("fault") {
        let fault = match fault {
            Value::String(fault) => fault,
            other => Text::from(json::line(&other)),
        };
        let sentence = text!(what, " failed: ", fault);
        return Err(match document.get(NO_ROOM) {
            Some(Value::Bool(true)) => Crash::no_room(sentence),
            _ => Crash::new(sentence),
        });
    }
    document
        .remove("value")
        .ok_or_else(|| no_result(what, code))
}

fn no_result(what: &Text, code: u8) -> Crash {
    let status = usize::from(code) * 256;
    Crash::new(text!(
        what,
        " ended with wait status ",
        status,
        " and no result"
    ))
}

/// `no_room` is the crash of a parse of a child's output that the allocator refused a
/// reservation, a crash of [`Crash::no_room`].
fn no_room(what: &Text, unfit: json::Unfit) -> Crash {
    let room = " printed an output whose read found no room: ";
    Crash::no_room(text!(what, room, unfit.to_string()))
}

/// `ran_past` is the crash of a child that the start stopped at `limit`'s seconds.
pub fn ran_past(what: &Text, limit: Limit) -> Crash {
    let seconds = usize::try_from(limit.seconds()).unwrap_or(usize::MAX);
    Crash::new(text!(what, " ran past ", seconds, " s"))
}

/// `returned_more` is the crash of a child that wrote more than `limit`'s bytes.
pub fn returned_more(what: &Text, limit: Limit) -> Crash {
    let bytes = usize::try_from(limit.bytes()).unwrap_or(usize::MAX);
    Crash::new(text!(what, " returned more than ", bytes, " bytes"))
}

#[cfg(test)]
#[path = "contained_tests.rs"]
mod tests;
