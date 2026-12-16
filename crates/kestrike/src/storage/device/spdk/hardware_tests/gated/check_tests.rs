//! The gated check's result and its lines: the cell's object with the format version as text, the reading's
//! fact where the cell passes, and the statuses that print nothing.

use std::cell::Cell;
use std::ffi::OsString;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::binding::Host;
use super::super::cell::channel::Remote;
use super::super::cell::commands::own_euid;
use super::super::cell::exercise::Exercise;
use super::super::cell::measure::tagged;
use super::super::cell::pattern::Pattern;
use super::super::cell::rules::Opening;
use super::check::{READING_TAG, Read, check_under, printed, resulted};
use super::reading::{UNREAD, UNSTORED};

fn cell(ok: bool, reason: &str) -> Value {
    json!({
        "ok": ok, "open": "warm", "reason_code": reason, "format_version": 32772,
        "first_hit_ms": 12, "refill_s": null,
    })
}

/// ONE-RESULT: the gated result is the cell's object with the format version as its decimal text. A reading's
/// failing fact replaces the verdict of a cell that passed and leaves the verdict of a cell that failed. An
/// object with no whole format version or no verdict gives none.
#[test]
fn the_gated_result_is_the_cell_s_object_with_the_version_as_text_and_the_reading_s_fact() {
    let texted = |cell: &Value| {
        let mut cell = cell.clone();
        cell["format_version"] = json!("32772");
        cell
    };
    let (passed, failed) = (cell(true, "Warm"), cell(false, "check:3"));
    assert_eq!(resulted(&passed, None), Some(texted(&passed)));
    assert_eq!(resulted(&failed, None), Some(texted(&failed)));
    for fact in [UNREAD, UNSTORED] {
        let unread = resulted(&passed, Some(fact)).unwrap();
        assert_eq!(unread, texted(&cell(false, fact)), "{fact}");
        assert_eq!(
            resulted(&failed, Some(fact)),
            Some(texted(&failed)),
            "{fact}"
        );
    }
    let mut unversioned = passed.clone();
    for version in [json!(null), json!("32772"), json!(-1), json!(1.5)] {
        unversioned["format_version"] = version;
        assert_eq!(resulted(&unversioned, None), None, "{unversioned}");
    }
    let mut unjudged = passed;
    unjudged["ok"] = json!("true");
    assert_eq!(resulted(&unjudged, Some(UNREAD)), None);
}

fn printed_by(result: &[&str], clock: &[&str]) -> Vec<u8> {
    let mut cell = Vec::new();
    for line in result {
        tagged(&mut cell, "RESULT", line).unwrap();
    }
    for line in clock {
        tagged(&mut cell, "CLOCK", line).unwrap();
    }
    cell
}

/// A writer that takes `room` bytes and then fails.
struct Full(usize);

impl std::io::Write for Full {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        match self.0.checked_sub(bytes.len()) {
            Some(left) => {
                self.0 = left;
                Ok(bytes.len())
            }
            None => Err(std::io::ErrorKind::BrokenPipe.into()),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The case prints the gated `RESULT` line, the cell's `CLOCK` line as it stands and, where a check under an
/// instant found a report, one `READING` line. Output of the cell's check that holds no one line of each tag,
/// or no result the gated one is made of, prints nothing, and a writer that fails is told.
#[test]
fn the_case_prints_one_result_the_cell_s_clock_and_the_report_s_line_or_nothing() {
    let (result, clock) = (cell(true, "Warm").to_string(), "{\"source\":\"none\"}");
    let whole = printed_by(&[&result], &[clock]);
    let lines = |read: Option<&Read>| {
        let mut out = Vec::new();
        printed(&whole, read, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    };
    let texted = result.replace("32772", "\"32772\"");
    assert_eq!(lines(None), format!("\nRESULT {texted}\n\nCLOCK {clock}\n"));
    let unread = Read {
        fact: Some(UNREAD),
        line: None,
    };
    let refused = texted
        .replace("\"ok\":true", "\"ok\":false")
        .replace("\"Warm\"", "\"check:reading\"");
    assert_eq!(
        lines(Some(&unread)),
        format!("\nRESULT {refused}\n\nCLOCK {clock}\n")
    );
    let read = Read {
        fact: None,
        line: Some("{\"record\":\"cell-reading\"}\n".to_owned()),
    };
    let reported = format!(
        "\nRESULT {texted}\n\nCLOCK {clock}\n\n{READING_TAG} {{\"record\":\"cell-reading\"}}\n"
    );
    assert_eq!(lines(Some(&read)), reported);
    let unversioned = result.replace("32772", "null");
    let plants = [
        ("no RESULT line", printed_by(&[], &[clock])),
        (
            "two RESULT lines",
            printed_by(&[&result, &result], &[clock]),
        ),
        ("no CLOCK line", printed_by(&[&result], &[])),
        ("a result that is no object", printed_by(&["[]"], &[clock])),
        ("no format version", printed_by(&[&unversioned], &[clock])),
        ("no text", vec![0xff]),
    ];
    for (what, cell) in plants {
        let mut out = Vec::new();
        let refused = printed(&cell, None, &mut out).unwrap_err();
        assert!(refused.starts_with("the cell's"), "{what}: {refused}");
        assert!(out.is_empty(), "{what}");
    }
    let refused = printed(&whole, Some(&read), &mut Full(reported.len() - 1)).unwrap_err();
    assert_eq!(refused, "standard output: BrokenPipe");
}

type Unreached = Remote<fn() -> Option<u64>>;

/// A word the gated start refuses exits 2 ahead of the cell's check, and a status other than 0 of the cell's
/// check passes through: each prints no line and reaches neither seam.
#[test]
fn a_refused_word_and_a_cell_check_that_ends_other_than_0_print_no_line() {
    let host = Host::system();
    let rows = [
        ("an instant outside the nine names", Some("no state"), None),
        ("no point of this kind", Some("root-slot-landed"), None),
        ("another arm's word", Some("segment-write"), Some("events")),
        ("a caller the cell refuses", Some("segment-write"), None),
        (
            "a caller the cell refuses under control",
            None,
            Some("control"),
        ),
    ];
    for (what, instant, arm) in rows {
        let var = |name: &str| match name {
            "KESTRIKE_CELL_INSTANT" => instant.map(OsString::from),
            "KESTRIKE_CELL_ARM" => arm.map(OsString::from),
            _ => None,
        };
        let reached = Cell::new(0);
        let listening = |_: &Path| {
            reached.set(reached.get() + 1);
            Ok(true)
        };
        let connect = |_: &Exercise, _: &Pattern, _: &Opening| {
            reached.set(reached.get() + 1);
            Err::<Unreached, _>("no owner".to_owned())
        };
        let (mut clock, mut out) = (|| Some(1), Vec::new());
        let caller = (own_euid(), (1, &host));
        let exit = check_under(&var, caller, (listening, connect), &mut clock, &mut out);
        assert_eq!((exit, reached.get()), (2, 0), "{what}");
        assert!(out.is_empty(), "{what}: {out:?}");
    }
}
