//! The gated check's result and its lines: the cell's object with the format version as text, the reading's
//! fact where the cell passes, and the statuses that print nothing.

use std::cell::Cell;
use std::ffi::OsString;

use serde_json::{Value, json};

use super::super::cell::commands::own_euid;
use super::super::cell::measure::tagged;
use super::check::{READING_TAG, Read, check_by, printed, resulted};
use super::instant::WORDS;
use super::instant_tests::{crash_list, heard};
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
    let unread = Read::Missing;
    let refused = texted
        .replace("\"ok\":true", "\"ok\":false")
        .replace("\"Warm\"", "\"check:reading\"");
    assert_eq!(
        lines(Some(&unread)),
        format!("\nRESULT {refused}\n\nCLOCK {clock}\n")
    );
    let read = Read::Stands {
        line: "{\"record\":\"cell-reading\"}\n".to_owned(),
        fact: None,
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

/// The case runs the cell's check once, behind its own reading of the two words, and prints only behind a
/// status of 0. An arm's or an instant's word the gated start refuses exits 2 with the cell's check not run. A
/// status other than 0 passes through and prints no line, whatever the cell's check wrote. Behind a status of 0
/// the case prints one `RESULT` line: `check:reading` under an instant with no report, and the cell's verdict
/// under the control arm and with no instant. The command runs the cell's own check in that place.
#[test]
fn the_case_runs_the_cell_s_check_once_and_prints_only_behind_its_status_0() {
    let whole = printed_by(&[&cell(true, "Warm").to_string()], &["{}"]);
    let (held, unread) = (Some("segment-write"), Some((false, "check:reading")));
    let passed = Some((true, "Warm"));
    let rows = [
        (
            "an instant outside the nine names",
            Some("no state"),
            None,
            0,
            (2, 0, None),
        ),
        (
            "no point of this kind",
            Some("root-slot-landed"),
            None,
            0,
            (2, 0, None),
        ),
        ("another arm's word", held, Some("events"), 0, (2, 0, None)),
        ("a cell check that failed", held, None, 1, (1, 1, None)),
        (
            "a cell check that refused",
            None,
            Some("control"),
            2,
            (2, 1, None),
        ),
        ("an instant and no report", held, None, 0, (0, 1, unread)),
        ("the control arm", held, Some("control"), 0, (0, 1, passed)),
        ("no instant", None, None, 0, (0, 1, passed)),
    ];
    for (what, instant, arm, status, (exit, ran, verdict)) in rows {
        let var = |name: &str| match name {
            "KESTRIKE_CELL_INSTANT" => instant.map(OsString::from),
            "KESTRIKE_CELL_ARM" => arm.map(OsString::from),
            _ => None,
        };
        let runs = Cell::new(0);
        let cell = |printed: &mut Vec<u8>| {
            runs.set(runs.get() + 1);
            printed.extend_from_slice(&whole);
            status
        };
        let mut out = Vec::new();
        let ended = check_by(&var, own_euid(), cell, &mut out);
        assert_eq!((ended, runs.get()), (exit, ran), "{what}");
        let text = String::from_utf8(out).unwrap();
        let results: Vec<&str> = (text.lines())
            .filter_map(|line| line.strip_prefix("RESULT "))
            .collect();
        let printed = results.first().map(|result| {
            let result: Value = serde_json::from_str(result).unwrap();
            let reason = result["reason_code"].as_str().unwrap().to_owned();
            (result["ok"].as_bool().unwrap(), reason)
        });
        let printed = printed.as_ref().map(|(ok, reason)| (*ok, reason.as_str()));
        assert_eq!(printed, verdict, "{what}: {text}");
        assert_eq!(results.len(), usize::from(verdict.is_some()), "{what}");
        assert_eq!(text.is_empty(), verdict.is_none(), "{what}: {text}");
    }
    let source = include_str!("check.rs");
    let command = &source[source.find("\npub(crate) fn check_command(").unwrap()..];
    let command = &command[..command.find("\n}\n").unwrap()];
    for call in [
        "commands::check_as(",
        "&mut clock_us, printed)",
        "check_by(var, caller.0, cell, &mut Printed)",
    ] {
        assert_eq!(command.matches(call).count(), 1, "{call}: {command}");
    }
    // ONE-DIRECTORY: the case names the state directory once, in the hold it takes ahead of the cell's check,
    // and the reading's judgment takes that hold and no words.
    let by = &source[source.find("\npub(crate) fn check_by(").unwrap()..];
    let by = &by[..by.find("\n}\n").unwrap()];
    let steps = [
        "Held::admitted(var, owner)",
        "cell(&mut printed)",
        "judged(under, &printed, out)",
    ];
    let places = steps.map(|step| by.find(step).unwrap_or_else(|| panic!("{step}")));
    assert!(
        places.is_sorted(),
        "the hold stands ahead of the cell's check: {places:?}"
    );
    for once in [
        "reader.path(\"STATE\")",
        "state_held(&",
        "last_start(&within)",
    ] {
        assert_eq!(source.matches(once).count(), 1, "{once}");
    }
    let read = &source[source.find("\nfn read(").unwrap()..];
    let read = &read[..read.find("\n}\n").unwrap()];
    assert!(read.starts_with("\nfn read(held: &Held, instant: Instant, result: &Value) -> Read {"));
    let tie = read.find("if !tied(held, result) {").expect("the tie");
    let report = read.find("reading::standing(&dir)").expect("the report");
    assert!(tie < report, "the tie stands ahead of every read: {read}");
    assert_eq!(read.matches("pinned(&held.dir)").count(), 1, "{read}");
    assert!(
        !read.contains("Reader("),
        "the judgment reads no word: {read}"
    );
}

/// The check calls no reader of a crash's instant. Under the event arm, named or left unset, each word of the
/// crash reader's own list ends the case with 2, with the cell's check not run and nothing printed, and tells
/// one refusal: the instant's variable with the reason, the gated module's text of the two words and the
/// cell's usage text, each once. Read as no instant, as the writes record's reader reads it for a start,
/// such a word would print the cell's pass with no hold and no reading. Under the control arm, which reads
/// no instant's word, the same word prints the cell's verdict.
#[test]
fn the_check_refuses_a_crash_s_instant_under_the_event_arm_and_reads_none_under_control() {
    // The child writes the cell's lines to its own descriptors, so its standard error holds what was told.
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::check_tests::the_check_refuses_a_crash_s_instant_under_the_event_arm_and_reads_none_under_control",
        std::time::Duration::from_secs(120),
        || {
            let whole = printed_by(&[&cell(true, "Warm").to_string()], &["{}"]);
            let crash = crash_list();
            assert!(!crash.is_empty(), "the crash reader lists its words");
            let arms = [(None, 2, 0), (Some("event"), 2, 0), (Some("control"), 0, 1)];
            for (word, (arm, exit, ran)) in
                crash.iter().flat_map(|word| arms.map(|arm| (word, arm)))
            {
                let var = |name: &str| match name {
                    "KESTRIKE_CELL_INSTANT" => Some(OsString::from(word)),
                    "KESTRIKE_CELL_ARM" => arm.map(OsString::from),
                    _ => None,
                };
                let runs = Cell::new(0);
                let cell = |printed: &mut Vec<u8>| {
                    runs.set(runs.get() + 1);
                    printed.extend_from_slice(&whole);
                    0
                };
                let mut out = Vec::new();
                let (ended, told) = heard(|| check_by(&var, own_euid(), cell, &mut out));
                let what = format!("{word} under {arm:?}");
                assert_eq!((ended, runs.get()), (Some(exit), ran), "{what}: {told}");
                let text = String::from_utf8(out).unwrap();
                if exit == 0 {
                    let passed =
                        text.contains("\"ok\":true") && text.contains("\"reason_code\":\"Warm\"");
                    assert!(passed, "{what}: the cell's verdict: {text}");
                    assert!(told.is_empty(), "{what}: {told}");
                    continue;
                }
                assert!(text.is_empty(), "{what}: nothing printed: {text}");
                let line =
                    "KESTRIKE_CELL_INSTANT: a crash's instant names no state of the write path";
                let usage = super::super::cell::exercise::USAGE;
                for (part, stated) in [("line", line), ("words", WORDS), ("usage", usage)] {
                    assert_eq!(
                        told.matches(stated).count(),
                        1,
                        "{what}: the {part}: {told}"
                    );
                }
            }
        },
    );
}
