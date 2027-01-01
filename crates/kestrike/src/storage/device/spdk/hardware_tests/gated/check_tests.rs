//! The gated check's result and its lines: the cell's object with the format version as text, the reading's
//! fact where the cell passes, and the statuses that print nothing.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};

use super::super::cell::binding::Host;
use super::super::cell::commands::{self, Var, own_euid};
use super::super::cell::exercise::{Exercise, record_name};
use super::super::cell::measure::{clock_us, tagged};
use super::super::cell::ops::Op;
use super::super::cell::owner::Opened;
use super::super::cell::pattern::Pattern;
use super::super::cell::rules::{Arm, Opening};
use super::super::cell::state;
use super::check::{
    Held, READING_TAG, Read, Witness, check_by, check_under, checked_for, connected, listened,
    printed, resulted,
};
use super::commands_tests::rebooted;
use super::crash::filled;
use super::crash_tests::{
    Changing, Cycle, check_with, fill, later, refuse, second_session, tenure_over, untouched,
};
use super::instants::{Armed, Given, crashless};
use super::owner_tests::{Doubled, rig, shape};
use super::reading::{UNREAD, UNSTORED};
use crate::storage::owner_fixture::TestPlatform;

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
    let command = "checked_for(var, (0, (own_euid(), &Host::system())), &mut Printed)";
    assert_eq!(source.matches(command).count(), 1, "{command}");
    let command = &source[source.find("\npub(crate) fn checked_for(").unwrap()..];
    let command = &command[..command.find("\n}\n").unwrap()];
    for call in [
        "super::covered::checked(",
        "&mut clock_us, printed)",
        "check_under(var, caller.0, cell, out)",
    ] {
        assert_eq!(command.matches(call).count(), 1, "{call}: {command}");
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

/// A state directory of the case's own, of mode 0700 exactly as the cell admits one, that holds an entry at each
/// name of `entries`: a directory where the name ends in `/`, a regular file elsewhere.
fn laid(root: &Path, row: usize, entries: &[&str]) -> std::path::PathBuf {
    let state = root.join(format!("state-{row}"));
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
    for entry in entries {
        match entry.strip_suffix('/') {
            Some(name) => std::fs::create_dir(state.join(name)).unwrap(),
            None => std::fs::write(state.join(entry), "{}\n").unwrap(),
        }
    }
    state
}

/// NO-CRASH-CYCLE, by the listing. A state directory that holds `cell-armed`, `cell-instant`, `cell-reuse`,
/// `cell-ask`, `cell-reuse-attempt`, `cell-missed` or `cell-second-fill` at a start's ordinal ends the case
/// with 2 and no line, with the cell's check not run: under either arm, with a
/// state's word, with a crash's word under the control arm and with none. The refusal names the record, the
/// first kind's by its lowest ordinal, and the crash exercise's case. A listing that does not read ends the
/// case the same way: a name under such a prefix with no ordinal, an ordinal of 0 among them, and an entry at
/// a record's name that is no regular file. A staging name and the records that a cycle of the reading exercise
/// holds refuse nothing, the record of a start that was given no instant among them, which each plain gated
/// start leaves: the cell's check then runs once. So it does over a directory that the cell does
/// not admit, whatever it holds, which the cell's own admission refuses.
#[test]
fn the_case_exits_2_ahead_of_the_cell_s_check_over_a_record_of_a_crash_exercise_and_over_a_listing_that_does_not_read()
 {
    let whole = printed_by(&[&cell(true, "Warm").to_string()], &["{}"]);
    let root = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "gated-check", 0o700);
    let case = "storage::device::spdk::hardware_tests::gated::crash::check";
    let judged =
        format!(": {case} judges a crash exercise's cycle, and this check gives it no verdict");
    let stands = |name: &str| Some(format!("{name} stands{judged}"));
    let unlisted = |kind: &str, why: &str| Some(format!("the {kind} records: {why}"));
    let reading = [
        "cell-start.1",
        "cell-given.1",
        "cell-tenure.1",
        "cell-open.1",
        "cell-ready.1",
        "cell-start.2",
        "cell-given.2",
        "cell-check.2",
        "cell-writes",
        "cell-reading",
        "cell-trip",
    ];
    let rows: [(&str, &[&str], Option<String>); 14] = [
        ("an armed record", &["cell-armed.1"], stands("cell-armed.1")),
        (
            "an owner's record of a hold or of an ask",
            &["cell-start.1", "cell-instant.1"],
            stands("cell-instant.1"),
        ),
        (
            "a reuse record at a later start",
            &["cell-start.1", "cell-start.2", "cell-reuse.2"],
            stands("cell-reuse.2"),
        ),
        (
            "an ask that no owner answered",
            &["cell-start.1", "cell-ask.1"],
            stands("cell-ask.1"),
        ),
        (
            "the reservation of a reuse that left no record",
            &["cell-start.1", "cell-start.2", "cell-reuse-attempt.2"],
            stands("cell-reuse-attempt.2"),
        ),
        (
            "a record of the misses that a crash exercise's check refilled",
            &["cell-start.1", "cell-start.2", "cell-missed.2"],
            stands("cell-missed.2"),
        ),
        (
            "the claim of a second fill that was cut ahead of its first act",
            &["cell-start.1", "cell-start.2", "cell-second-fill.2"],
            stands("cell-second-fill.2"),
        ),
        (
            "the first kind's lowest ordinal",
            &[
                "cell-reuse.1",
                "cell-instant.1",
                "cell-armed.3",
                "cell-armed.2",
            ],
            stands("cell-armed.2"),
        ),
        (
            "a name with no ordinal",
            &["cell-instant.x"],
            unlisted("instant", "a name under cell-instant. holds no ordinal"),
        ),
        (
            "an ordinal of 0",
            &["cell-armed.0"],
            unlisted("armed", "a name under cell-armed. holds no ordinal"),
        ),
        (
            "a directory at a record's name",
            &["cell-reuse.1/"],
            unlisted("reuse", "cell-reuse.1 is no regular file"),
        ),
        ("a staging name", &["cell-armed.1.tmp"], None),
        ("the records of a reading's cycle", &reading, None),
        ("no entry", &[], None),
    ];
    let words = [
        (None, None),
        (Some("control"), None),
        (Some("event"), Some("segment-write")),
        (Some("control"), Some("payload-write-outstanding")),
    ];
    let checked = |state: &Path, (arm, instant): (Option<&str>, Option<&str>)| {
        let var = |name: &str| match name {
            "KESTRIKE_CELL_STATE" => Some(state.as_os_str().to_owned()),
            "KESTRIKE_CELL_ARM" => arm.map(OsString::from),
            "KESTRIKE_CELL_INSTANT" => instant.map(OsString::from),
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
        (ended, runs.get(), out.is_empty())
    };
    let laid_rows = rows.len();
    for (row, (what, entries, refusal)) in rows.into_iter().enumerate() {
        let state = laid(&root, row, entries);
        assert_eq!(
            crashless(&state, None).err(),
            refusal,
            "{what}: the refusal"
        );
        let ended = match refusal {
            Some(_) => (2, 0, true),
            None => (0, 1, false),
        };
        for given in words {
            assert_eq!(
                checked(&state, given),
                ended,
                "{what} under {given:?}: the exit, the runs of the cell's check and no line"
            );
        }
    }
    let other = laid(&root, laid_rows, &["cell-armed.1"]);
    std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o750)).unwrap();
    for given in words {
        assert_eq!(
            checked(&other, given),
            (0, 1, false),
            "a directory of another mode under {given:?}: the cell's check runs, and its admission refuses"
        );
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// The words of a gated check of `exercise` in the state directory `dir`, with the arm's word and the
/// instant's word where one is given.
fn worded(
    exercise: &Exercise,
    dir: &Path,
    (arm, instant): (Option<&str>, Option<&str>),
) -> impl Fn(&str) -> Option<OsString> {
    let base = &exercise.base;
    let mut words = vec![
        ("RUN", base.run.clone()),
        ("CYCLE", base.cycle.to_string()),
        ("DEVICE", "/dev/nvme1n1".to_owned()),
        ("BYTES", base.bytes.to_string()),
        ("STATE", dir.to_str().unwrap().to_owned()),
        ("LIMIT_S", "2".to_owned()),
        ("WC_MANIFEST", "/etc/kestrike/wc.json".to_owned()),
        ("WORKLOAD", exercise.workload.to_str().unwrap().to_owned()),
        ("SEED", exercise.seed.to_string()),
        ("KEYS", exercise.keys.to_string()),
    ];
    words.extend(arm.map(|arm| ("ARM", arm.to_owned())));
    words.extend(instant.map(|instant| ("INSTANT", instant.to_owned())));
    move |name: &str| {
        let short = name.strip_prefix("KESTRIKE_CELL_")?;
        let (_, value) = words.iter().find(|(word, _)| *word == short)?;
        Some(value.into())
    }
}

/// What a case notes of the cell's check that [`composed`] runs: how often that check entered its listener's
/// probe and its connector, each behind the command's seam, and the act and the key of each request it sent.
#[derive(Default)]
struct Noted {
    probes: Cell<u32>,
    connects: Cell<u32>,
    sent: RefCell<Vec<(Op, u64)>>,
}

/// `composed` runs the gated check as its command composes it, over the cell's own check of `exercise` in the
/// directory that check holds, with the command's two seams, where the owner's answer to a read of `miss` is
/// a miss. The cell's check runs with no rule on its caller, so the case runs as any user in any PID
/// namespace. It returns the exit, the lines, the lines that the cell's check wrote and how often that check
/// ran, and notes in `noted` what the cell's check entered and sent behind the command's seams.
fn composed(
    exercise: &Exercise,
    var: Var<'_>,
    miss: Option<u64>,
    noted: Option<&Noted>,
) -> (i32, String, String, u32) {
    let (runs, lines) = (Cell::new(0), RefCell::new(Vec::new()));
    let cell = |_: Var<'_>, printed: &mut Vec<u8>, seen: &Witness| {
        runs.set(runs.get() + 1);
        let connect = |exercise: &Exercise, acts: &Pattern, opening: &Opening| {
            if let Some(noted) = noted {
                noted.connects.set(noted.connects.get() + 1);
            }
            let call = commands::remote(exercise, acts, opening)?;
            Ok(Changing {
                call,
                miss,
                other: None,
                sent: noted.map(|noted| &noted.sent),
            })
        };
        let probe = |dir: &Path| {
            if let Some(noted) = noted {
                noted.probes.set(noted.probes.get() + 1);
            }
            commands::answering(dir)
        };
        let answers = listened(seen, Ok(exercise.base.clone()), probe);
        let seams = (answers, connected(seen, connect));
        let booted = commands::Seen {
            boot: None,
            host_time: false,
        };
        let (held, owner) = (exercise.clone(), own_euid());
        let exit = commands::checked_held(held, owner, &booted, seams, &mut clock_us, printed);
        lines.replace(printed.clone());
        exit
    };
    let mut out = Vec::new();
    let exit = check_under(var, own_euid(), cell, &mut out);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
    (exit, text(out), text(lines.into_inner()), runs.get())
}

/// `exercise` under the arm that the word `arm` names, as the cell's reader of a command's exercise takes it.
fn armed(exercise: &Exercise, arm: Option<&str>) -> Exercise {
    Exercise {
        arm: Arm::parse(arm).expect("an arm's word"),
        ..exercise.clone()
    }
}

/// NO-CRASH-CYCLE, over a cycle that the crash exercise's own commands left. Its `fill` was given no instant,
/// so the cycle holds no armed record: the fill's ask and the owner's answer to it are its records of a crash
/// exercise. Behind the kill, with the second start serving, the command exits 2 with no line and leaves no
/// report, with the instant unset, under the control arm and under a state's word. The composition does so
/// too where the owner answers the read of an owed key with a miss, and the cell's check does not run, so
/// it refills nothing. The crash exercise's check over the same cycle and the same miss fails it as
/// `check:missed-fill`. A check with no such refusal runs the cell's check here, which refills the key and
/// passes the cycle: it prints a passing `RESULT` over the owed miss and leaves a report.
///
/// The recovery that lost its own word: with the record on the instant of start 2 taken away, the crash
/// exercise's check is no result where the owner answers every read, and over the owed key's miss it fails the
/// cycle as `check:missed-fill` and names the lost word beside the failure. A check that refused the start
/// ahead of its grading printed no `RESULT` over that miss, and one that dropped the refusal passed the cycle
/// with no miss.
#[test]
fn the_case_exits_2_over_a_crash_exercise_s_cycle_whose_owed_miss_the_crash_exercise_s_check_fails()
{
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let rigs = (&mut rig, &mut doubled);
    let (_, sent, _) = tenure_over(&cycle, rigs, (1, &given), untouched(), |kill| {
        let sent = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        sent
    });
    assert_eq!(sent, (0, String::new()), "the crash exercise's fill");
    let stands = |kind: &str| dir.join(record_name(kind, 1)).is_file();
    assert_eq!(
        ["armed", "instant", "reuse", "ask"].map(stands),
        [false, true, false, true],
        "premise: the fill's ask and the owner's answer to it are the cycle's records of a crash exercise"
    );
    let (key, _) = filled(&cycle.ledger())[0];
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let rigs = (&mut rig, &mut doubled);
    let words = [
        ("the instant unset", (None, None)),
        ("the control arm", (Some("control"), None)),
        ("a state's word", (None, Some("segment-write"))),
    ];
    let commands = |_: &std::sync::atomic::AtomicBool| {
        let rows = words.map(|(what, given)| {
            let var = worded(exercise, dir, given);
            let mut out = Vec::new();
            let exit = checked_for(&var, (own_euid(), (0, &Host::system())), &mut out);
            let (over, lines, _, runs) = composed(&armed(exercise, given.0), &var, Some(key), None);
            let report = state::read(dir, &record_name("check", 2)).unwrap();
            let command = (exit, String::from_utf8(out).unwrap());
            (what, command, (over, lines, runs), report)
        });
        let word = record_name("given", 2);
        let plain = state::read(dir, &word)
            .unwrap()
            .expect("the word of start 2");
        std::fs::remove_file(dir.join(&word)).unwrap();
        let unworded = (
            check_with(exercise, None, 2),
            check_with(exercise, Some(key), 2),
        );
        state::publish(dir, &word, plain.as_bytes()).unwrap();
        (rows, unworded, check_with(exercise, Some(key), 2))
    };
    let (second, (rows, unworded, failing), _) =
        tenure_over(&cycle, rigs, (2, &given), untouched(), commands);
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    for (what, command, missed, report) in rows {
        assert_eq!(
            (command, missed, report),
            ((2, String::new()), (2, String::new(), 0), None),
            "{what}: the command's exit and lines; the composition's, over the owed key's miss, with the \
             runs of the cell's check; and the report"
        );
    }
    let lost = "start 2 left neither cell-armed.2 nor cell-given.2";
    let ((exit, result, report), proven) = unworded;
    let why = report["no_result"].as_str().unwrap_or_default();
    assert_eq!((exit, &result), (1, &Value::Null), "no miss: {report}");
    assert!(why.starts_with(lost), "the lost word withholds: {report}");
    let (exit, result, report) = proven;
    assert_eq!(
        (exit, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:missed-fill")),
        "the owed key's miss beside the lost word of start 2: {report}"
    );
    let named = report["refused"].as_str().unwrap_or_default();
    assert!(named.starts_with(lost), "the refusal beside it: {report}");
    let (exit, result, report) = failing;
    assert_eq!(
        (exit, result["ok"].as_bool(), &result["reason_code"]),
        (0, Some(false), &json!("check:missed-fill")),
        "the crash exercise's check over the same cycle and the same miss: {report}"
    );
}

/// NO-CRASH-CYCLE, from inside the cell's check. The words name a state directory that the first look does
/// not admit, a path at which nothing stands, and the cell's check holds the cycle's own directory, as it
/// does where the first open fails and its own succeeds. The cycle is the crash exercise's of the case above,
/// and the owner answers the read of an owed key with a miss. The command's seams list the crash exercise's
/// records in the directory that the cell's check holds, ahead of its connection: the composition exits 2
/// with no line, the cell's check ran once and wrote none, it entered neither its connector nor its
/// listener's probe, so nothing reached the owner's socket, no request was sent and no report stands. With no
/// listing in the seams the cell's check judges the cycle there: it prints a passing `RESULT` over the owed
/// miss and leaves a report. The second row stands behind the second tenure's end and a third start whose
/// open was refused, with no owner that listens: the cell's check reaches the listener's seam and no
/// connector, and the composition ends the same way, where a seam with no listing prints the cell's verdict
/// on the refused open.
#[test]
fn the_case_exits_2_from_inside_the_cell_s_check_over_a_crash_exercise_s_cycle_that_its_first_look_did_not_open()
 {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let rigs = (&mut rig, &mut doubled);
    let (_, sent, _) = tenure_over(&cycle, rigs, (1, &given), untouched(), |kill| {
        let sent = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        sent
    });
    assert_eq!(sent, (0, String::new()), "the crash exercise's fill");
    assert!(
        crashless(dir, None).is_err(),
        "premise: the cycle holds a record of a crash exercise"
    );
    let (key, _) = filled(&cycle.ledger())[0];
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let rigs = (&mut rig, &mut doubled);
    let absent = dir.join("no-directory");
    // The composition over the cell's check of the last start, with the first look's answer, what the cell's
    // check entered and sent behind the seams, and the report of that start.
    let refused = |miss: Option<u64>, ordinal: u64| {
        let var = worded(exercise, &absent, (None, None));
        let first = Held::admitted(&var, own_euid()).map(|held| held.is_some());
        let noted = Noted::default();
        let over = composed(exercise, &var, miss, Some(&noted));
        let entered = (noted.probes.get(), noted.connects.get());
        let report = state::read(dir, &record_name("check", ordinal)).unwrap();
        (first, over, entered, noted.sent.into_inner(), report)
    };
    let commands = |_: &std::sync::atomic::AtomicBool| (refused(Some(key), 2), second_session(dir));
    let (second, (connected, session), _) =
        tenure_over(&cycle, rigs, (2, &given), untouched(), commands);
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    cycle.ended(2);
    later(exercise, (3, session + 2), false);
    refuse(dir, 3);
    let listened = refused(None, 3);
    // Each row: the first look's answer; the exit and the lines, the lines and the runs of the cell's check;
    // its entries to the listener's probe and to the connector; the requests it sent; and the report.
    let ended = (
        Ok(false),
        (2, String::new(), String::new(), 1),
        (0, 0),
        Vec::new(),
        None,
    );
    assert_eq!(
        [connected, listened],
        [ended.clone(), ended],
        "behind the warm open of start 2, and behind the refused open of start 3 with no owner that listens: \
         the first look admits no directory, and the seams end the cell's check ahead of its socket"
    );
}

/// NO-CRASH-CYCLE, by the record on each start's instant. Start 1 filled and was killed, and its ordinal
/// holds no record on its instant and no record of a crash exercise: what a start that was given an instant
/// leaves where its armed record is gone and it answered no ask. Start 2 was given no instant and serves,
/// and the owner answers the read of a key whose fill start 1 owes with a miss. The first look lists no
/// record of a crash exercise and admits the directory. The seams of the cell's check then ask each accepted
/// start of the cache's own owner for the one record on its instant, ahead of the connection: start 1 left
/// none, so the composition exits 2 with no line, nothing reaches the owner's socket and no report stands.
/// With the record of a start that was given no instant at start 1 the cycle is one of plain starts, and
/// the cell's check runs and judges it. A check that lists the crash exercise's kinds alone runs the cell's
/// check over the first cycle, which refills the owed key and passes.
#[test]
fn the_case_exits_2_over_a_cycle_whose_interrupted_start_left_no_record_on_its_instant() {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let rigs = (&mut rig, &mut doubled);
    let (_, sent, _) = tenure_over(&cycle, rigs, (1, &given), untouched(), |kill| {
        let sent = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        sent
    });
    assert_eq!(sent, (0, String::new()), "the fill of start 1");
    for kind in ["given", "ask", "instant"] {
        std::fs::remove_file(dir.join(record_name(kind, 1))).unwrap();
    }
    assert_eq!(
        crashless(dir, None),
        Ok(()),
        "premise: no record of a crash exercise stands"
    );
    let (key, _) = filled(&cycle.ledger())[0];
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let rigs = (&mut rig, &mut doubled);
    // The composition over the cell's check of start 2, with the first look's answer, what the cell's check
    // entered and sent behind the seams, and whether a report of that start stands.
    let checked = || {
        let var = worded(exercise, dir, (None, None));
        let first = Held::admitted(&var, own_euid()).map(|held| held.is_some());
        let noted = Noted::default();
        let (exit, lines, _, runs) = composed(exercise, &var, Some(key), Some(&noted));
        let sent = noted.sent.into_inner().len();
        let report = state::read(dir, &record_name("check", 2)).unwrap();
        (
            first,
            (exit, lines, runs),
            (noted.connects.get(), sent),
            report.is_some(),
        )
    };
    let commands = |_: &std::sync::atomic::AtomicBool| {
        let unworded = checked();
        Armed::lodged(dir, &exercise.base, 1, &given).unwrap();
        (unworded, checked())
    };
    let (second, (unworded, plain), _) =
        tenure_over(&cycle, rigs, (2, &given), untouched(), commands);
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    assert_eq!(
        unworded,
        (Ok(true), (2, String::new(), 1), (0, 0), false),
        "an accepted start of the cache's own owner with no record on its instant: the first look admits \
         the directory, and the seams end the cell's check ahead of its connection, with no line and no \
         report"
    );
    let (first, (exit, lines, runs), (connects, sent), reported) = plain;
    assert_eq!(
        (first, exit, runs, connects, reported),
        (Ok(true), 0, 1, 1, true),
        "a cycle of starts that were given no instant: the cell's check runs and leaves its report: {lines}"
    );
    assert!(
        sent > 0 && lines.contains("RESULT {"),
        "the cell's check judged the cycle: {lines}"
    );
}

/// A cycle that holds no record of a crash exercise keeps its verdict to the byte. The cell's standing fill
/// wrote the pattern, and the gated check, with the instant unset and under the control arm, runs the cell's
/// check once and prints that check's `RESULT` and `CLOCK` lines as they stand but for the format version,
/// which it states as text. A refusal that took a record of every cycle for a crash exercise's would end
/// this check with 2.
#[test]
fn the_case_prints_the_cell_s_lines_to_the_byte_over_a_cycle_with_no_record_of_a_crash_exercise() {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let rigs = (&mut rig, &mut doubled);
    let words = [
        ("the instant unset", (None, None)),
        ("the control arm", (Some("control"), None)),
    ];
    let commands = |_: &std::sync::atomic::AtomicBool| {
        let mut line = Vec::new();
        let sent = commands::filled_to(exercise, commands::remote, &mut line);
        let rows = words.map(|(what, given)| {
            let var = worded(exercise, dir, given);
            (what, composed(&armed(exercise, given.0), &var, None, None))
        });
        (sent, rows)
    };
    let (first, (sent, rows), _) = tenure_over(&cycle, rigs, (1, &given), untouched(), commands);
    assert_eq!((first.open, sent), (Opened::Cold, 0), "{first:?}");
    let stands = |kind: &str| dir.join(record_name(kind, 1)).exists();
    assert_eq!(
        ["armed", "instant", "reuse", "ask"].map(stands),
        [false; 4],
        "premise: the standing fill leaves no record of a crash exercise"
    );
    for (what, (exit, out, cell, runs)) in rows {
        let result = super::crash_tests::tagged(&cell, "RESULT").expect("the cell's result");
        let version = result["format_version"].as_u64().expect("a whole version");
        let (number, text) = (
            format!("\"format_version\":{version}"),
            format!("\"format_version\":\"{version}\""),
        );
        assert_eq!(cell.matches(&number).count(), 1, "{what}: {cell}");
        assert_eq!(
            (exit, runs, out, result["ok"].as_bool()),
            (0, 1, cell.replace(&number, &text), Some(true)),
            "{what}: the exit, the runs of the cell's check, the lines and the cell's verdict"
        );
    }
}
