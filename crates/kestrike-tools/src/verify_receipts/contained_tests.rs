//! The parent accepts a `value` whatever the child's exit code. A `fault` takes precedence
//! over a `value`, and an output with neither reports the exit code multiplied by 256 as the
//! wait status.

use std::num::NonZeroU32;

use super::{child_document, child_value, ran_past, returned_more};
use crate::json::{self, Text, Value};
use crate::verify_receipts::fault::Fault;
use crate::verify_receipts::starts::{Limit, REJUDGE};

#[test]
fn a_parent_reads_a_result_from_a_value_document_alone() {
    let what = Text::from("reading evidence-x");
    let read = |code: u8, printed: &str| {
        child_value(&what, code, printed.as_bytes())
            .map(|value| json::line(&value))
            .map_err(|crash| crash.to_string())
    };
    let unread = json::parse(r#"{"unread": true}"#).unwrap();
    let printed = json::line(&child_document(Ok(unread)));
    assert_eq!(
        read(0, &format!("{printed}\n")).unwrap(),
        r#"{"unread": true}"#
    );
    assert_eq!(read(4, r#"{"value": null}"#).unwrap(), "null");
    for (code, printed) in [
        (0, ""),
        (1, "{"),
        (3, "[1]"),
        (0, r#"{"other": 1}"#),
        (0, "\u{0}"),
    ] {
        let wanted = format!(
            "reading evidence-x ended with wait status {} and no result",
            u32::from(code) * 256
        );
        assert_eq!(read(code, printed).unwrap_err(), wanted, "{printed:?}");
    }
    let long = "é".repeat(2500);
    let fault = child_document(Err(Fault::new("KeyError", long.as_str())));
    let Value::Object(mut both) = fault else {
        panic!("no document");
    };
    both.insert("value", Value::Null);
    let failed = read(1, &json::line(&Value::Object(both))).unwrap_err();
    let wanted = format!("reading evidence-x failed: KeyError: {}", "é".repeat(2000));
    assert_eq!(failed, wanted);
}

#[test]
fn a_stopped_child_is_named_with_the_bound_it_passed() {
    let what = Text::from("judging evidence-x");
    let limit = Limit::new(NonZeroU32::new(7).unwrap(), REJUDGE.bytes());
    assert_eq!(
        ran_past(&what, limit).to_string(),
        "judging evidence-x ran past 7 s"
    );
    assert_eq!(
        returned_more(&what, limit).to_string(),
        "judging evidence-x returned more than 67108864 bytes"
    );
}

/// A child's document whose parse finds no room is a crash of the read, which names the
/// child's work and the reservation, and no output without a result. The document holds a
/// `value` of 16,384 numbers. Under the thread's limit the reader is refused the one
/// reservation that takes the array past 4,096 values, room for one more value, and with the
/// limit lifted the same output is the child's result. The control is an output that is no
/// JSON ahead of its wide array, which is the crash of an output with no result under the
/// limit, on no refused request, and without it. A reader on the parser that takes no refusal
/// ends the test executable at the refused reservation, through the allocation error handler.
/// The crash carries the mark of a refused reservation (`Crash::found_no_room`) and the
/// control's carries none; a reader that builds its crash with no mark fails.
#[test]
fn a_document_whose_parse_finds_no_room_is_a_crash_of_the_read_and_no_missing_result() {
    use crate::heap::{limited, refusals};
    use crate::verify_receipts::test_support::{ROOM, no_room, wide};

    let what = Text::from("judging evidence-x");
    let document = |first: &str| format!(r#"{{"value": {}}}"#, wide(first, "0"));
    let read = |printed: &str| {
        let value = child_value(&what, 0, printed.as_bytes());
        value
            .map(|value| matches!(value, Value::Array(_)))
            .map_err(|crash| (crash.to_string(), crash.found_no_room()))
    };

    let valid = document("0");
    let fault = format!(
        "judging evidence-x printed an output whose read found no room: {}",
        no_room(&valid)
    );
    let under = refusals(|| limited(ROOM, || read(&valid)));
    assert_eq!(under, (Err((fault, true)), 1));
    assert_eq!(read(&valid), Ok(true));

    let no_json = document("nope");
    let blamed = "judging evidence-x ended with wait status 0 and no result".to_owned();
    let blamed = Err((blamed, false));
    let under = refusals(|| limited(ROOM, || read(&no_json)));
    assert_eq!(under, (blamed.clone(), 0));
    assert_eq!(read(&no_json), blamed);
}

/// A fault of a refused reservation crosses the child's document with its mark, and no other
/// fault gains one. The child writes the member `no_room` beside the fault, and the parent's
/// crash for that document holds the mark and the child's words. A fault of the same words
/// that is no refused reservation crosses without the member and without the mark, and a
/// document whose member holds another value than true carries no mark. A document that left
/// the member out, and a parent that read the mark from the fault's words, each fail a row.
#[test]
fn a_fault_of_a_refused_reservation_crosses_the_child_s_document_with_its_mark() {
    let what = Text::from("judging evidence-x");
    let reason = "run.txt: 8192 more bytes do not fit in memory";
    let failed = format!("judging evidence-x failed: OSError: {reason}");
    let read = |printed: &str| {
        let crash = child_value(&what, 1, printed.as_bytes()).unwrap_err();
        (crash.to_string(), crash.found_no_room())
    };
    let printed = |fault: Fault| json::line(&child_document(Err(fault)));

    let marked = printed(Fault::no_room("OSError", reason));
    assert_eq!(
        marked,
        format!(r#"{{"fault": "OSError: {reason}", "no_room": true}}"#)
    );
    assert_eq!(read(&marked), (failed.clone(), true));

    let plain = printed(Fault::new("OSError", reason));
    assert_eq!(plain, format!(r#"{{"fault": "OSError: {reason}"}}"#));
    assert_eq!(read(&plain), (failed.clone(), false));

    for other in ["false", "1", r#""true""#, "null"] {
        let document = format!(r#"{{"fault": "OSError: {reason}", "no_room": {other}}}"#);
        assert_eq!(read(&document), (failed.clone(), false), "{other}");
    }
}
