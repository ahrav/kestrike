//! The gated check's result and its lines: the cell's object with the format version as text, the reading's
//! fact where the cell passes, and the statuses that print nothing.

use std::cell::Cell;
use std::ffi::OsString;

use serde_json::{Value, json};

use super::super::cell::commands::own_euid;
use super::super::cell::measure::tagged;
use super::check::{READING_TAG, Read, Witness, check_by, printed, resulted};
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
    let mut returned = passed.clone();
    returned["order"] = json!("unshown");
    assert_eq!(
        resulted(&returned, None),
        Some(texted(&returned)),
        "a passed return that no fact fails keeps the cell's order"
    );
    for fact in [UNREAD, UNSTORED] {
        assert_eq!(
            resulted(&returned, Some(fact)),
            Some(texted(&cell(false, fact))),
            "{fact}: a result that the fact fails holds the six members and no order"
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

#[test]
fn the_case_passes_on_each_invalidated_line_of_the_cell_s_check_behind_its_clock() {
    let (result, clock) = (cell(true, "Warm").to_string(), "{\"source\":\"none\"}");
    let stated = [
        "{\"answer\":\"miss\",\"key\":3,\"version\":1}",
        "{\"answer\":\"stale\",\"key\":5,\"version\":1}",
    ];
    let mut whole = printed_by(&[&result], &[clock]);
    for line in stated {
        tagged(&mut whole, "INVALIDATED", line).unwrap();
    }
    let texted = result.replace("32772", "\"32772\"");
    let relayed = format!(
        "\nRESULT {texted}\n\nCLOCK {clock}\n\nINVALIDATED {}\n\nINVALIDATED {}\n",
        stated[0], stated[1]
    );
    let lines = |read: Option<&Read>| {
        let mut out = Vec::new();
        printed(&whole, read, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    };
    assert_eq!(lines(None), relayed);
    let read = Read::Stands {
        line: "{\"record\":\"cell-reading\"}\n".to_owned(),
        fact: None,
    };
    let reported = format!("{relayed}\n{READING_TAG} {{\"record\":\"cell-reading\"}}\n");
    assert_eq!(lines(Some(&read)), reported, "ahead of the reading's line");
}

/// A gated check reads no crash. Under the event arm, set or by default, it judges the reading of a cycle
/// that holds a state of the write path, and a word of a crash's instant names none: the check exits 2 with
/// the cell's check not run and nothing printed. Read as no instant, the word would leave the check with no
/// hold and no reading, and the cell's passing result would stand as an event check's verdict. Under the
/// control arm the case reads no instant's word: it runs the cell's check and prints the cell's verdict.
#[test]
fn an_event_check_refuses_a_word_of_a_crash_s_instant_and_a_control_check_reads_none() {
    let whole = printed_by(&[&cell(true, "Warm").to_string()], &["{}"]);
    let crashes = [
        "payload-write-outstanding",
        "suffix-write-outstanding",
        "streaming",
    ];
    for word in crashes {
        let crash = super::instants::Instant::parse(word);
        assert!(crash.is_some(), "{word}: a crash's instant");
        for (arm, exit, ran) in [(None, 2, 0), (Some("event"), 2, 0), (Some("control"), 0, 1)] {
            let var = |name: &str| match name {
                "KESTRIKE_CELL_INSTANT" => Some(OsString::from(word)),
                "KESTRIKE_CELL_ARM" => arm.map(OsString::from),
                _ => None,
            };
            let runs = Cell::new(0);
            let cell = |printed: &mut Vec<u8>, _: &Witness| {
                runs.set(runs.get() + 1);
                printed.extend_from_slice(&whole);
                0
            };
            let mut out = Vec::new();
            let ended = check_by(&var, own_euid(), cell, &mut out);
            assert_eq!(
                (ended, runs.get()),
                (exit, ran),
                "{word} under the arm {arm:?}: the exit and the runs of the cell's check"
            );
            let text = String::from_utf8(out).unwrap();
            let passed = text.contains("\"ok\":true") && text.contains("\"reason_code\":\"Warm\"");
            assert_eq!(passed, exit == 0, "{word} under {arm:?}: {text}");
            assert_eq!(text.is_empty(), exit == 2, "{word} under {arm:?}: {text}");
        }
    }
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
        let cell = |printed: &mut Vec<u8>, _: &Witness| {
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
    let body = |open: &str| {
        let from = &source[source.find(open).unwrap_or_else(|| panic!("{open}"))..];
        &from[..from.find("\n}\n").unwrap()]
    };
    // The command is the one wiring that its cases run, for root and the process's own user and host.
    let command = body("\npub(crate) fn check_command(");
    let wired = "check_for(var, (0, (own_euid(), &Host::system())), &mut Printed)";
    assert_eq!(command.matches(wired).count(), 1, "{command}");
    let wiring = body("\npub(crate) fn check_for(");
    for call in [
        "super::covered::checked(",
        "&mut clock_us, printed)",
        "check_under(var, caller.0, cell, out)",
    ] {
        assert_eq!(wiring.matches(call).count(), 1, "{call}: {wiring}");
    }
    // ONE-DIRECTORY: the case names the state directory once, in the hold it takes ahead of the cell's check,
    // and the reading's judgment takes that hold and no words.
    let by = &source[source.find("\npub(crate) fn check_by(").unwrap()..];
    let by = &by[..by.find("\n}\n").unwrap()];
    let steps = [
        "Held::admitted(var, owner)",
        "cell(&mut printed, &seen)",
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

#[test]
fn a_check_of_the_reading_refuses_a_point_under_either_arm() {
    let whole = printed_by(&[&cell(true, "Warm").to_string()], &["{}"]);
    for arm in [None, Some("event"), Some("control")] {
        let var = |name: &str| match name {
            "KESTRIKE_CELL_POINT" => Some(OsString::from("segment-write")),
            "KESTRIKE_CELL_ARM" => arm.map(OsString::from),
            _ => None,
        };
        let runs = Cell::new(0);
        let cell = |printed: &mut Vec<u8>, _: &Witness| {
            runs.set(runs.get() + 1);
            printed.extend_from_slice(&whole);
            0
        };
        let mut out = Vec::new();
        let ended = check_by(&var, own_euid(), cell, &mut out);
        assert_eq!((ended, runs.get(), out.len()), (2, 0, 0), "{arm:?}");
    }
}
