//! A bounded child of the aggregate hands its parent one JSON document on standard output:
//! `{"value": <result>}` for a result, or `{"fault": "<class>: <reason>"}` for a judgment that
//! ended in a fault. The parent accepts an object that holds `value` and no `fault`, whatever
//! the exit code. A `fault` decides ahead of a `value`, and any other output is a crash that
//! names the child's wait status.

use super::fault::Fault;
use super::shared::Crash;
use super::starts::Limit;
use crate::json::{self, Object, Text, Value};
use crate::text::text;

/// The most code points of a fault's reason that a child's document carries.
const FAULT_REASON: usize = 2000;

/// `child_document` wraps an `Ok` value under `value` and an `Err` fault under `fault` as
/// `<class>: <reason>`, with the reason cut at [`FAULT_REASON`] code points.
pub fn child_document(result: Result<Value, Fault>) -> Value {
    let mut document = Object::new();
    match result {
        Ok(value) => document.insert("value", value),
        Err(fault) => {
            let reason = Text::from_code_points(fault.reason().code_points().take(FAULT_REASON))
                .expect("the code points of a text");
            document.insert("fault", Value::String(text!(fault.class(), ": ", reason)));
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
/// code multiplied by 256, and `<what> failed: <fault>` for a document with a `fault`.
pub fn child_value(what: &Text, code: u8, printed: &[u8]) -> Result<Value, Crash> {
    let document = str::from_utf8(printed)
        .ok()
        .and_then(|text| json::parse(text.trim_end_matches('\n')).ok());
    let Some(Value::Object(mut document)) = document else {
        return Err(no_result(what, code));
    };
    if let Some(fault) = document.remove("fault") {
        let fault = match fault {
            Value::String(fault) => fault,
            other => Text::from(json::line(&other)),
        };
        return Err(Crash::new(text!(what, " failed: ", fault)));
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
