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
