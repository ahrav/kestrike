//! The reading: the replay of a writes record, the one read function, the report and its facts, and both roads
//! behind a tenure the simulated disk's kill cut, with the planted lost write as the control.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::super::cell::binding::{Binder, Host, Manifest, RecordStep, SCRIPT, Script, Scripted};
use super::super::cell::commands::taken as custody_taken;
use super::super::cell::exercise::{record_name, start_record};
use super::super::cell::inputs::Base;
use super::super::cell::measure::{Steps, Stopped, marked, tagged};
use super::super::cell::owner::Opened;
use super::super::cell::rules::{Arm, Event};
use super::super::cell::sim::{CYCLE, RUN, Sim};
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::check::{READING_TAG, gated};
use super::commands::{Cased, recorded};
use super::commands_tests::{SECOND_BOOT, acts, judge, killed, rebooted, served};
use super::hold::{self, Armed, Header, PIECE, Recording, Tenure, WRITES, Writes};
use super::instant::Instant;
use super::owner::{Inside, Tenured};
use super::owner_tests::{Doubled, Run, rig, shape, tenured_by};
use super::reading::{
    Failed, Medium, Observed, Opened as Node, Opener, Prebind, READING, Report, Road, Settled,
    Start, UNREAD, UNSTORED, observed, replayed, standing, taken,
};
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::storage::Operation;
use crate::storage::device::sim::SimControl;
use crate::storage::owner_fixture::TestPlatform;

const UNIT: u64 = PIECE as u64;
const HELD: Instant = Instant::SegmentWrite;
const SERIAL: &str = "vol0123456789abcdef0";
const NODE: &str = "nvme1n1";

fn header(ordinal: u64) -> Header {
    Header {
        run: RUN.to_owned(),
        cycle: CYCLE,
        ordinal,
        instant: HELD,
    }
}

/// The bytes of a writes record of the start 1: its header and `lines`, each whole.
fn record(lines: &[Value]) -> Vec<u8> {
    let mut text = header(1).line();
    for line in lines {
        text.push_str(&format!("{line}\n"));
    }
    text.into_bytes()
}

fn write(number: u64, start: u64, bytes: &[u8]) -> Value {
    let digests: Vec<String> = bytes.chunks(PIECE).map(sha256_of).collect();
    json!({ "write": number, "start": start, "len": bytes.len(), "sha256": digests })
}

fn completed(number: u64, ok: bool) -> Value {
    json!({ "completed": number, "status": { "nvme": u16::from(!ok) << 1 }, "ok": ok })
}

fn refused(number: u64) -> Value {
    json!({ "refused": number, "reason": "QueueFull" })
}

fn piece(fill: u8) -> Vec<u8> {
    vec![fill; PIECE]
}

fn settled_as(write: u64, start: u64, bytes: &[u8]) -> Settled {
    Settled {
        write,
        start,
        len: bytes.len() as u32,
        sha256: sha256_of(bytes),
    }
}

/// The replay settles a piece by the last write over it whose completion states a whole transfer. A write the
/// device refused changes no piece. A piece is open, and left out, where the last write over it was in flight
/// or completed short or failed. A write's last shorter piece has its own digest. A torn last line reads as
/// absent, at every cut inside it.
#[test]
fn the_replay_settles_a_piece_by_the_last_write_that_completed_whole_over_it() {
    let tail = vec![9; PIECE + 512];
    let lines = [
        write(0, 0, &[piece(1), piece(2)].concat()),
        completed(0, true),
        json!({ "read": { "start": 0, "len": 4096 } }),
        write(1, UNIT, &piece(3)),
        completed(1, true),
        write(2, 2 * UNIT, &piece(4)),
        completed(2, true),
        write(3, 2 * UNIT, &piece(5)),
        refused(3),
        write(4, 3 * UNIT, &piece(6)),
        completed(4, true),
        write(5, 3 * UNIT, &piece(7)),
        write(6, 4 * UNIT, &piece(8)),
        completed(6, false),
        write(7, 5 * UNIT, &tail),
        completed(7, true),
    ];
    let (stated, settled) = replayed(&record(&lines)).unwrap();
    assert_eq!(stated, header(1));
    let held = [
        settled_as(0, 0, &piece(1)),
        settled_as(1, UNIT, &piece(3)),
        settled_as(2, 2 * UNIT, &piece(4)),
        settled_as(7, 5 * UNIT, &tail[..PIECE]),
        settled_as(7, 6 * UNIT, &tail[PIECE..]),
    ];
    assert_eq!(settled, held);
    let (whole, ahead) = (record(&lines), record(&lines[..lines.len() - 1]));
    for cut in ahead.len()..whole.len() {
        let torn = replayed(&whole[..cut]).unwrap().1;
        assert_eq!(torn, held[..3], "a last line cut at byte {cut}");
    }
    assert_eq!(replayed(&record(&[])), Ok((header(1), Vec::new())));
}

/// A whole line that is no line of the record's table refuses the replay, and so does a line that states a
/// write out of the tenure's numbering or a second fate of one write. A first line that is no header does too.
#[test]
fn a_whole_line_that_is_no_line_of_the_record_refuses_the_replay() {
    let stated = write(0, 0, &piece(7));
    let altered = |member: &str, value: Value| {
        let mut line = stated.clone();
        line[member] = value;
        line
    };
    let whole = [stated.clone(), completed(0, true)];
    let plants = [
        ("an object of no line", vec![json!({ "held": 0 })]),
        ("a line that is no object", vec![json!([0])]),
        (
            "a write with a member more",
            vec![altered("kept", json!(true))],
        ),
        (
            "a write out of the numbering",
            vec![altered("write", json!(1))],
        ),
        ("a start off a piece", vec![altered("start", json!(512))]),
        ("a length of nothing", vec![altered("len", json!(0))]),
        ("a digest too few", vec![altered("len", json!(2 * PIECE))]),
        (
            "a digest of another form",
            vec![altered("sha256", json!(["00"]))],
        ),
        ("a completion of no write", vec![completed(0, true)]),
        (
            "a second completion",
            [&whole[..], &[completed(0, false)]].concat(),
        ),
        (
            "a refusal behind a completion",
            [&whole[..], &[refused(0)]].concat(),
        ),
        (
            "a status of no device",
            vec![
                stated.clone(),
                json!({ "completed": 0, "status": {}, "ok": true }),
            ],
        ),
        (
            "a read of no range",
            vec![json!({ "read": { "start": 0 } })],
        ),
    ];
    for (what, lines) in plants {
        let refused = replayed(&record(&lines)).unwrap_err();
        let line = lines.len() + 1;
        assert!(
            refused.contains(&format!("line {line} of {WRITES} is no line of the record")),
            "{what}: {refused}"
        );
    }
    let mut unparsed = record(&whole);
    unparsed.extend_from_slice(b"no line\n");
    assert!(replayed(&unparsed).unwrap_err().contains("line 4"));
    let line = header(1).line();
    for headless in ["", "{}\n", line.trim_end()] {
        let refused = replayed(headless.as_bytes()).unwrap_err();
        assert!(refused.contains("no header"), "{headless:?}: {refused}");
    }
}

/// A medium of bytes for the read function. `short` cuts the read of the unit at its offset to its count, and
/// `refused` gives no read of the unit at its offset.
struct Stored {
    bytes: Vec<u8>,
    short: Option<(u64, usize)>,
    refused: Option<u64>,
}

impl Stored {
    fn of(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes.to_vec(),
            short: None,
            refused: None,
        }
    }
}

impl Medium for Stored {
    fn read(&mut self, start: u64, into: &mut [u8]) -> Result<usize, String> {
        if self.refused == Some(start) {
            return Err("Other errno 52".to_owned());
        }
        let from = start as usize;
        let held = &self.bytes[from..self.bytes.len().min(from + into.len())];
        into[..held.len()].copy_from_slice(held);
        Ok(match self.short {
            Some((at, count)) if at == start => count,
            _ => held.len(),
        })
    }
}

/// ONE-READ: the read function holds each settled piece to its digest. A piece that reads whole with other
/// bytes and a piece that reads short each fail, the first of them standing; a unit the medium gives no read
/// of ends the reads, with the reason. A write's last shorter piece is judged by its own bytes.
#[test]
fn the_read_function_holds_each_settled_piece_to_its_digest_and_a_short_read_as_not_stored() {
    let bytes: Vec<u8> = (0..4 * PIECE + 512)
        .map(|at| (at / PIECE) as u8 + 1)
        .collect();
    let lines = [write(0, 0, &bytes), completed(0, true)];
    let (_, settled) = replayed(&record(&lines)).unwrap();
    assert_eq!(settled.len(), 5);
    let whole = Observed {
        read: 5,
        failed: None,
        unread: None,
    };
    assert_eq!(observed(&mut Stored::of(&bytes), &settled), whole);
    let failed = |start: u64, len: u32, read: u32| {
        let write = 0;
        Some(Failed {
            write,
            start,
            len,
            read,
        })
    };
    let (unit, third) = (PIECE as u32, 2 * UNIT);
    let mut lost = bytes.clone();
    lost[2 * PIECE] ^= 1;
    lost[4 * PIECE + 511] ^= 1;
    let other = observed(&mut Stored::of(&lost), &settled);
    assert_eq!(other.failed, failed(third, unit, unit), "the first failure");
    assert_eq!((other.read, other.unread), (5, None));
    let mut tail = bytes.clone();
    tail[4 * PIECE + 511] ^= 1;
    let other = observed(&mut Stored::of(&tail), &settled);
    assert_eq!(
        other.failed,
        failed(4 * UNIT, 512, 512),
        "the shorter piece"
    );
    let mut short = Stored::of(&bytes);
    short.short = Some((third, PIECE - 1));
    let cut = observed(&mut short, &settled);
    assert_eq!(cut.failed, failed(third, unit, unit - 1), "a short read");
    let mut refused = Stored::of(&lost);
    refused.refused = Some(3 * UNIT);
    let ended = observed(&mut refused, &settled);
    assert_eq!((ended.read, ended.failed), (3, failed(third, unit, unit)));
    let unread = ended.unread.expect("the reads ended");
    assert!(
        unread.contains("the piece at byte 12288: Other errno 52"),
        "{unread}"
    );
}

fn start(ordinal: u64) -> Start {
    Start {
        run: RUN.to_owned(),
        cycle: CYCLE,
        ordinal,
    }
}

/// A report of the start 2 through the kernel's node over a record of nine settled pieces: `read` of them
/// read, with the first failed piece and the reason the reads ended.
fn observing(read: u64, failed: Option<Failed>, unread: Option<&str>) -> Report {
    let unread = unread.map(str::to_owned);
    Report {
        by: start(2),
        road: Road::Kernel,
        writes: Some(1),
        settled: 9,
        observed: Observed {
            read,
            failed,
            unread,
        },
    }
}

fn whole_report() -> Report {
    observing(9, None, None)
}

/// The reports a reading can leave beside the whole one, each with the fact it fails for the start 2.
fn failing_reports() -> Vec<(&'static str, Report, &'static str)> {
    let whole = whole_report();
    let by = |by: Start| Report {
        by,
        ..whole.clone()
    };
    let lost = || {
        Some(Failed {
            write: 3,
            start: 5 * UNIT,
            len: PIECE as u32,
            read: 0,
        })
    };
    let refused = Some("the piece at byte 0: Other errno 52");
    let (other_cycle, other_run) = (CYCLE + 1, "another-run".to_owned());
    let unreplayed = Report {
        writes: None,
        ..whole.clone()
    };
    vec![
        ("a lost piece", observing(9, lost(), None), UNSTORED),
        (
            "a lost piece, then a refused read",
            observing(4, lost(), refused),
            UNSTORED,
        ),
        ("a refused read", observing(4, None, refused), UNREAD),
        (
            "fewer pieces read than settled",
            observing(8, None, None),
            UNREAD,
        ),
        ("a record that did not replay", unreplayed, UNREAD),
        ("another start's reading", by(start(1)), UNREAD),
        (
            "another cycle's reading",
            by(Start {
                cycle: other_cycle,
                ..start(2)
            }),
            UNREAD,
        ),
        (
            "another run's reading",
            by(Start {
                run: other_run,
                ..start(2)
            }),
            UNREAD,
        ),
    ]
}

/// NEVER-UNREAD: a report passes only for its own start, of its run and cycle, with a record that replayed
/// and every settled piece read back. Each report is one line that reads back only as its writer wrote it.
#[test]
fn a_report_passes_only_its_own_start_with_every_settled_piece_read_back() {
    let whole = whole_report();
    assert_eq!(whole.fact(&start(2)), None);
    let stated: Value = serde_json::from_str(whole.line().trim_end()).unwrap();
    let members = json!({
        "record": "cell-reading", "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 2,
        "authority": "gated", "coverage": "store", "road": "kernel", "writes": 1, "settled": 9,
        "read": 9, "failed": null, "unread": null,
    });
    assert_eq!(stated, members, "the report's members");
    let attached = Report {
        road: Road::Attach,
        ..whole.clone()
    };
    assert_eq!(Report::parse(&attached.line()), Some(attached));
    assert_eq!(Report::parse(&whole.line()), Some(whole.clone()));
    for (what, report, fact) in failing_reports() {
        assert_eq!(report.fact(&start(2)), Some(fact), "{what}");
        assert_eq!(Report::parse(&report.line()), Some(report), "{what}");
    }
    let line = whole.line();
    let altered = [
        ("\"form\":1", "\"form\":2"),
        (READING, "cell-other"),
        ("\"kernel\"", "\"wire\""),
        ("\"settled\":9", "\"settled\":\"9\""),
        ("\"gated\"", "\"fixture\""),
        ("{", "{\"held\":null,"),
        ("\n", ""),
    ];
    for (from, to) in altered {
        assert_eq!(line.matches(from).count(), 1, "{from}");
        assert_eq!(Report::parse(&line.replacen(from, to, 1)), None, "{to}");
    }
}

/// A directory of the case's own under the temporary directory, removed with its entries at the drop.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = crate::scratch::own_dir(&std::env::temp_dir(), "gated-reading", 0o700);
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn base(state: &Path) -> Base {
    Base {
        run: RUN.to_owned(),
        cycle: CYCLE,
        ..super::authority::based(state.to_path_buf())
    }
}

/// Publishes the record a start of `ordinal` leaves in `state` ahead of its bind.
fn started(state: &Path, ordinal: u64) {
    let record = start_record(&base(state), ordinal, SECOND_BOOT, (1, None, None), true);
    state::publish(state, &record_name("start", ordinal), record.as_bytes()).unwrap();
}

/// The words of a gated command over `state` with the held instant, under `arm` or with no arm's word.
fn words<'s>(state: &'s Path, arm: Option<&'static str>) -> impl Fn(&str) -> Option<OsString> + 's {
    move |name| {
        let value = match name {
            "KESTRIKE_CELL_STATE" => state.to_str()?.to_owned(),
            "KESTRIKE_CELL_RUN" => RUN.to_owned(),
            "KESTRIKE_CELL_CYCLE" => CYCLE.to_string(),
            "KESTRIKE_CELL_INSTANT" => HELD.name().to_owned(),
            "KESTRIKE_CELL_ARM" => arm?.to_owned(),
            _ => return None,
        };
        Some(OsString::from(value))
    }
}

/// A result of the cell's check that passes, with the open record's format version as the number it holds.
fn passing_cell() -> Value {
    json!({
        "ok": true, "open": "warm", "reason_code": "Warm",
        "format_version": crate::storage::recovery::BLOCK_VERSION,
        "first_hit_ms": null, "refill_s": null,
    })
}

/// `checked` runs the gated check's printing over the cell's result `cell` under the words of `state`, and
/// returns the one `RESULT` object it printed with the tags of its lines in their order.
fn checked(state: &Path, arm: Option<&'static str>, cell: &Value) -> (Value, Vec<String>) {
    let mut printed = Vec::new();
    tagged(&mut printed, "RESULT", &cell.to_string()).unwrap();
    tagged(&mut printed, "CLOCK", "{\"source\":\"none\"}").unwrap();
    let var = words(state, arm);
    let instant = super::commands::named(&var).unwrap();
    let mut out = Vec::new();
    assert_eq!(gated(&var, instant, &printed, &mut out), 0);
    let text = String::from_utf8(out).unwrap();
    let lines: Vec<(&str, &str)> = (text.lines())
        .filter_map(|line| line.split_once(' '))
        .collect();
    let results: Vec<&str> = (lines.iter())
        .filter(|(tag, _)| *tag == "RESULT")
        .map(|(_, text)| *text)
        .collect();
    assert_eq!(results.len(), 1, "one RESULT line: {text}");
    let result: Value = serde_json::from_str(results[0]).unwrap();
    let mut members: Vec<&str> = result
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    members.sort_unstable();
    let six = [
        "first_hit_ms",
        "format_version",
        "ok",
        "open",
        "reason_code",
        "refill_s",
    ];
    assert_eq!(members, six, "the cell's six members and no other");
    let version = crate::storage::recovery::BLOCK_VERSION.to_string();
    assert_eq!(result["format_version"], json!(version), "as text");
    let tags = lines.iter().map(|(tag, _)| (*tag).to_owned()).collect();
    (result, tags)
}

fn verdict(result: &Value) -> (bool, &str) {
    let (ok, reason) = (&result["ok"], &result["reason_code"]);
    (ok.as_bool().unwrap(), reason.as_str().unwrap())
}

/// NEVER-UNREAD at the check: under an instant the gated check passes the cell's passing result only beside
/// the whole report of the start it judges. No report, an entry that is no report, and each failing report
/// print the report's fact with `ok` false. A reading over a writes record that is missing, of another cycle or
/// does not replay leaves a report that states why and reads `check:reading`. Under the control arm the check
/// prints the cell's verdict beside any of them and no `READING` line.
#[test]
fn a_reading_that_is_missing_foreign_or_unreadable_reads_check_reading_and_never_passes() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    started(dir, 2);
    let cell = passing_cell();
    let reads = |what: &str, fact: &str, reported: bool| {
        let (result, tags) = checked(dir, None, &cell);
        assert_eq!(verdict(&result), (false, fact), "{what}");
        let lines: &[&str] = match reported {
            true => &["RESULT", "CLOCK", READING_TAG],
            false => &["RESULT", "CLOCK"],
        };
        assert_eq!(tags, lines, "{what}");
        let (control, tags) = checked(dir, Some("control"), &cell);
        assert_eq!(
            verdict(&control),
            (true, "Warm"),
            "{what}: the cell's verdict"
        );
        assert_eq!(tags, ["RESULT", "CLOCK"], "{what}");
    };
    reads("no report", UNREAD, false);
    for (what, report, fact) in failing_reports() {
        state::publish(dir, READING, report.line().as_bytes()).unwrap();
        reads(what, fact, true);
    }
    let whole = whole_report().line();
    for unparsed in ["", "{}\n", whole.trim_end(), &format!("{whole}{whole}")] {
        state::publish(dir, READING, unparsed.as_bytes()).unwrap();
        reads("an entry that is no report", UNREAD, false);
    }
    let unread =
        |_: &[Settled]| -> Observed { panic!("a record that does not replay has no piece") };
    let foreign = Header {
        cycle: CYCLE + 1,
        ..header(1)
    };
    let mut unreplayed = record(&[]);
    unreplayed.extend_from_slice(b"{\"held\":0}\n");
    let records = [
        ("no record", None, "no cell-writes stands"),
        (
            "another cycle's record",
            Some(foreign.line().into_bytes()),
            "is of run",
        ),
        (
            "a record that does not replay",
            Some(unreplayed),
            "is no line of the record",
        ),
    ];
    for (what, planted, why) in records {
        match planted {
            Some(bytes) => std::fs::write(dir.join(WRITES), bytes).unwrap(),
            None => assert!(!dir.join(WRITES).exists()),
        }
        let report = taken(dir, &start(2), Road::Kernel, unread).unwrap();
        assert_eq!((report.writes, report.settled), (None, 0), "{what}");
        let stated = report.observed.unread.expect("the reason");
        assert!(stated.contains(why), "{what}: {stated}");
        reads(what, UNREAD, true);
    }
    state::publish(dir, READING, whole.as_bytes()).unwrap();
    let (result, tags) = checked(dir, None, &cell);
    assert_eq!(verdict(&result), (true, "Warm"), "the whole report");
    assert_eq!(tags, ["RESULT", "CLOCK", READING_TAG]);
    let failed = json!({ "ok": false, "open": "warm", "reason_code": "check:3" });
    let failed = [
        ("format_version", json!(7)),
        ("first_hit_ms", json!(null)),
        ("refill_s", json!(null)),
    ]
    .into_iter()
    .fold(failed, |mut cell, (member, value)| {
        cell[member] = value;
        cell
    });
    let mut printed = Vec::new();
    tagged(&mut printed, "RESULT", &failed.to_string()).unwrap();
    tagged(&mut printed, "CLOCK", "{}").unwrap();
    state::publish(dir, READING, failing_reports()[0].1.line().as_bytes()).unwrap();
    let (var, mut out) = (words(dir, None), Vec::new());
    assert_eq!(gated(&var, Some(HELD), &printed, &mut out), 0);
    let text = String::from_utf8(out).unwrap();
    assert!(
        text.contains("\"reason_code\":\"check:3\"") && text.contains("\"format_version\":\"7\""),
        "the cell's own failure stands ahead of the reading's: {text}"
    );
}

/// READ-FIRST, the synced act: the report's file is synced ahead of its rename and the directory behind it. A
/// reader that looks at each of those steps finds no report up to the rename and the whole one from the
/// directory's sync on. A reading whose file does not sync leaves no report, and an earlier report stands as it
/// stood; the check then reads `check:reading`.
#[test]
fn a_report_stands_only_behind_its_file_s_sync_and_a_reading_that_cannot_sync_leaves_none() {
    let scratch = Scratch::new();
    let dir = scratch.path().to_path_buf();
    started(&dir, 2);
    let bytes = piece(3);
    let lines = [write(0, 0, &bytes), completed(0, true)];
    std::fs::write(dir.join(WRITES), record(&lines)).unwrap();
    let read = |settled: &[Settled]| observed(&mut Stored::of(&bytes), settled);
    let scripted = |outcomes: Vec<(RecordStep, Scripted)>| {
        let (seen, looked) = (Rc::new(RefCell::new(Vec::new())), dir.clone());
        let noted = Rc::clone(&seen);
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(move |step| {
                let stands = standing(&looked).map(|report| report.is_some());
                noted.borrow_mut().push((step, stands));
            }),
        }));
        let taken = taken(&dir, &start(2), Road::Kernel, read);
        SCRIPT.take();
        (taken, Rc::try_unwrap(seen).unwrap().into_inner())
    };
    let (unsynced, _) = scripted(vec![(RecordStep::FileSync, Scripted::Errno(libc::EIO))]);
    assert!(unsynced.is_err(), "the file's sync failed");
    assert_eq!(standing(&dir), Ok(None), "no report stands");
    let (result, _) = checked(&dir, None, &passing_cell());
    assert_eq!(verdict(&result), (false, UNREAD));
    let (whole, seen) = scripted(Vec::new());
    let whole = whole.unwrap();
    assert_eq!(
        (whole.settled, whole.observed.read, whole.fact(&start(2))),
        (1, 1, None)
    );
    let at = |step: RecordStep| {
        let found = seen.iter().position(|(reached, _)| *reached == step);
        found.unwrap_or_else(|| panic!("{step:?} in {seen:?}"))
    };
    let (synced, renamed, directory) = (
        at(RecordStep::FileSync),
        at(RecordStep::Rename),
        at(RecordStep::DirectorySync),
    );
    assert!(synced < renamed && renamed < directory, "{seen:?}");
    assert!(
        seen[..=renamed]
            .iter()
            .all(|(_, stands)| *stands == Ok(false)),
        "no report up to the rename: {seen:?}"
    );
    assert_eq!(seen[directory].1, Ok(true), "{seen:?}");
    let other = Stored::of(&piece(4));
    let lost = RefCell::new(other);
    let reread = |settled: &[Settled]| observed(&mut *lost.borrow_mut(), settled);
    SCRIPT.set(Some(Script {
        outcomes: vec![(RecordStep::FileSync, Scripted::Errno(libc::EIO))],
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    let unsynced = taken(&dir, &start(2), Road::Kernel, reread);
    SCRIPT.take();
    assert!(unsynced.is_err());
    assert_eq!(standing(&dir), Ok(Some(whole)), "the earlier report stands");
}

/// The first byte outside the metadata prefix: the root slots' eight units and the activation record's one.
const PAYLOAD: usize = 9 * PIECE;
/// The byte the medium holds outside the metadata prefix ahead of the cycle's first tenure.
const OLD: u8 = 0xa5;

/// `interrupted` runs one cycle over the simulated disk as far as its interruption: a medium that reads other
/// than zero outside the metadata prefix, the cycle's first tenure recorded under an instant, filled and cut by
/// a kill, and the custody mark and the start record of a second start in a second boot. It returns the pieces
/// the tenure's record settles, with the tenure's adapter, whose reservations the next tenure finds standing.
fn interrupted<'a>(setup: &Setup, rig: &mut Sim<'a>) -> (Vec<Settled>, Doubled) {
    rig.media.borrow_mut()[PAYLOAD..].fill(OLD);
    started(&setup.state, 1);
    let writes = Writes::begin(&setup.state, &header(1)).unwrap();
    let mut recording = Recording::new(Doubled::new(), writes);
    let first = killed(setup, rig, &mut recording, false);
    assert_eq!(first.tenured.open, Opened::Cold, "{:?}", first.tenured);
    assert!(!recording.latched(), "the record holds each line");
    marked(&setup.state, SECOND_BOOT).unwrap();
    custody_taken(&setup.state, 2, SECOND_BOOT, true).unwrap();
    started(&setup.state, 2);
    let record = std::fs::read(setup.state.join(WRITES)).unwrap();
    let (_, settled) = replayed(&record).unwrap();
    let payload = settled.iter().filter(|piece| piece.start >= PAYLOAD as u64);
    assert!(
        payload.count() > 8,
        "the fill's writes settle payload pieces"
    );
    (settled, recording.into_inner())
}

/// What the double of the kernel's node does with its reads.
#[derive(Clone, Copy)]
enum Fault {
    None,
    /// The read of the unit at this byte is one byte short.
    Short(u64),
    /// Every read is refused, as a reservation conflict is.
    Refused,
}

fn hosted(scratch: &Scratch) -> Host {
    let mappings = crate::bind::mappings_tests::sample(None);
    Host::rooted(
        &scratch.path().join("host"),
        &mappings.instance,
        &mappings.boot,
    )
}

/// `prebind` is a start's reading through a double of the kernel's node over a copy of `medium`, with the
/// entries of `host` that name the node as the block device of the volume's serial.
fn prebind(host: &Host, medium: &[u8], fault: Fault) -> Prebind {
    let entry = host.sys().join("block").join(NODE);
    let device = host.sys().join("dev/block/259:1/device");
    for (dir, name, text) in [(&entry, "dev", "259:1\n"), (&device, "serial", SERIAL)] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), text).unwrap();
    }
    let medium = Arc::new(medium.to_vec());
    let open: Opener = Arc::new(move |path: &Path| {
        assert!(path.ends_with(NODE), "{path:?}");
        let medium = Arc::clone(&medium);
        Ok(Node {
            rdev: libc::makedev(259, 1),
            block: true,
            read: Box::new(move |into, start| {
                if matches!(fault, Fault::Refused) {
                    return Err(io::Error::from_raw_os_error(libc::EBADE));
                }
                let from = start as usize;
                into.copy_from_slice(&medium[from..from + into.len()]);
                let short = matches!(fault, Fault::Short(at) if at == start);
                Ok(into.len() - usize::from(short))
            }),
        })
    });
    Prebind {
        run: RUN.to_owned(),
        cycle: CYCLE,
        namespace: NODE.to_owned(),
        bound: Duration::from_secs(60),
        open,
    }
}

/// `bound` runs the bind step of a start that found the cycle's record of the start 1: the reading through
/// `prebind`, then the binder's own bind, which a host under a scratch root refuses.
fn bound(setup: &Setup, scratch: &Scratch, host: &Host, prebind: Prebind) {
    bound_as(setup, scratch, host, Armed::Later(HELD, 1), prebind);
}

/// `bound_as` runs the bind step of a start whose words arm `armed`.
fn bound_as(setup: &Setup, scratch: &Scratch, host: &Host, armed: Armed, prebind: Prebind) {
    let manifest = format!(
        "kernel=6.1.0-wc\nconfig_sha256={}\npatch=distribution-unpatched\n\
         module=vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:{}:4C1D2E3F4A5B6C7D8E9F0A1\n",
        "aa".repeat(32),
        "bb".repeat(32)
    );
    let path = scratch.path().join("wc");
    std::fs::write(&path, manifest).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let owner = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&path).unwrap());
    let manifest = Manifest::read(&path, owner).unwrap();
    let binder = Binder::new(host.clone(), setup.state.clone());
    let cased = Cased(binder, armed, Some(prebind));
    let refused = Steps::bind(&cased, SERIAL, &manifest, false);
    assert!(refused.is_err(), "a scratch host binds nothing");
}

fn whole_of(settled: &[Settled], road: Road) -> Report {
    let count = settled.len() as u64;
    Report {
        by: start(2),
        road,
        writes: Some(1),
        settled: count,
        observed: Observed {
            read: count,
            failed: None,
            unread: None,
        },
    }
}

/// Behind a tenure a kill cut, over a medium that reads other than zero, the next start reads every settled
/// piece back through the kernel's node ahead of its bind, and its owner runs unrecorded and owes no reading.
/// The gated check then passes the verdict of the cell's judgment over the second tenure: one `RESULT` line
/// of the cell's six members with `ok` true, the `CLOCK` line and the report as one `READING` line.
#[test]
fn behind_a_killed_tenure_the_next_start_reads_each_settled_piece_back_and_check_passes() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (settled, mut doubled) = interrupted(&setup, &mut rig);
    let scratch = Scratch::new();
    let host = hosted(&scratch);
    let medium = rig.media.borrow().clone();
    for unarmed in [Armed::Nothing, Armed::First(HELD)] {
        let node = prebind(&host, &medium, Fault::None);
        bound_as(&setup, &scratch, &host, unarmed, node);
        assert_eq!(
            standing(&setup.state),
            Ok(None),
            "{unarmed:?} reads nothing"
        );
    }
    bound(
        &setup,
        &scratch,
        &host,
        prebind(&host, &medium, Fault::None),
    );
    let report = standing(&setup.state).unwrap().expect("the start's report");
    assert_eq!(report, whole_of(&settled, Road::Kernel));
    let (writes, owed) = recorded(&base(&setup.state), 2, Armed::Later(HELD, 1)).unwrap();
    assert!(
        writes.is_none() && owed.is_none(),
        "nothing is left to read"
    );
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let dir = setup.state.clone();
    let (second, judged) = served(&setup, &mut rig, &mut doubled, |call, open| {
        judge(&dir, call, open, (Event::Plain, Arm::Event))
    });
    assert_ne!(second.open, Opened::Refused, "{second:?}");
    let (cell, _) = judged.unwrap();
    assert_eq!(cell["ok"], true, "the cell's verdict: {cell}");
    let (result, tags) = checked(&dir, None, &cell);
    assert_eq!(
        verdict(&result),
        (true, cell["reason_code"].as_str().unwrap())
    );
    assert_eq!(tags, ["RESULT", "CLOCK", READING_TAG]);
}

/// The control of the completed writes: with one completed write's old bytes put back on the medium, the
/// reading names that write's first lost piece and the check reads `check:completed-write`. A short read of
/// a piece the medium holds reads the same. A write that a cut behind its line left open is not judged: with
/// the record cut behind that write's line, the reading passes over the same lost bytes.
#[test]
fn a_planted_lost_completed_write_and_a_short_read_each_read_check_completed_write() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (settled, _) = interrupted(&setup, &mut rig);
    let (scratch, dir) = (Scratch::new(), setup.state.as_path());
    let host = hosted(&scratch);
    let last = settled.iter().map(|piece| piece.write).max().unwrap();
    let lost: Vec<&Settled> = settled.iter().filter(|piece| piece.write == last).collect();
    let first = lost[0];
    assert!(first.start >= PAYLOAD as u64, "a payload write: {first:?}");
    let held = rig.media.borrow().clone();
    let mut planted = held.clone();
    for piece in &lost {
        planted[piece.start as usize..][..piece.len as usize].fill(OLD);
    }
    assert_ne!(
        planted, held,
        "the write's bytes are other than the old ones"
    );
    let failed = |read: u32| {
        Some(Failed {
            write: first.write,
            start: first.start,
            len: first.len,
            read,
        })
    };
    let rows = [
        ("a lost write", &planted, Fault::None, first.len),
        (
            "a short read",
            &held,
            Fault::Short(first.start),
            first.len - 1,
        ),
    ];
    for (what, medium, fault, read) in rows {
        bound(&setup, &scratch, &host, prebind(&host, medium, fault));
        let report = standing(dir).unwrap().expect("the start's report");
        let observed = &report.observed;
        assert_eq!(observed.failed, failed(read), "{what}");
        assert_eq!(
            (observed.read, &observed.unread),
            (settled.len() as u64, &None)
        );
        let (result, _) = checked(dir, None, &passing_cell());
        assert_eq!(verdict(&result), (false, "check:completed-write"), "{what}");
        assert_eq!(report.fact(&start(2)), Some(UNSTORED), "{what}");
        let (writes, owed) = recorded(&base(dir), 2, Armed::Later(HELD, 1)).unwrap();
        assert!(
            writes.is_none() && owed.is_none(),
            "{what}: a failed piece is read"
        );
    }
    let text = std::fs::read_to_string(dir.join(WRITES)).unwrap();
    let line = (text.split_inclusive('\n'))
        .filter(|line| line.starts_with("{\"len\":"))
        .find(|line| line.contains(&format!("\"write\":{last}}}")))
        .expect("the lost write's line");
    let cut = text.find(line).unwrap() + line.len();
    std::fs::write(dir.join(WRITES), &text[..cut]).unwrap();
    let (_, open) = replayed(&text.as_bytes()[..cut]).unwrap();
    assert!(open.len() < settled.len() && open.iter().all(|piece| piece.write < last));
    bound(
        &setup,
        &scratch,
        &host,
        prebind(&host, &planted, Fault::None),
    );
    assert_eq!(standing(dir), Ok(Some(whole_of(&open, Road::Kernel))));
    let (result, _) = checked(dir, None, &passing_cell());
    assert_eq!(
        verdict(&result),
        (true, "Warm"),
        "an open write is not judged"
    );
}

/// A tenure of the simulated rig through the helper the gated owner's cases run.
pub(super) struct By<'s>(pub(super) &'s Setup, pub(super) Run<'s>);

impl<'a> Tenure<'a, Sim<'a>> for By<'_> {
    fn over<W: Inside<'a, Sim<'a>>>(self, rig: &mut Sim<'a>, inside: &mut W) -> Tenured {
        tenured_by(rig, inside, self.0, self.1)
    }
}

/// READ-FIRST on the second road: where the kernel's node refuses its reads, the start's report states it and
/// reads `check:reading`, and the start's owner owes the reading. Its tenure reads every settled piece through
/// the driver it attached, ahead of that driver's first write, and the whole report stands when the cache
/// opens. A reading neither road gives never passes.
#[test]
fn a_refused_kernel_read_takes_the_road_through_the_driver_the_owner_attached() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (settled, doubled) = interrupted(&setup, &mut rig);
    let (scratch, dir) = (Scratch::new(), setup.state.as_path());
    let host = hosted(&scratch);
    let medium = rig.media.borrow().clone();
    bound(
        &setup,
        &scratch,
        &host,
        prebind(&host, &medium, Fault::Refused),
    );
    let refused = standing(dir).unwrap().expect("the start's report");
    assert_eq!((refused.road, refused.observed.read), (Road::Kernel, 0));
    assert_eq!(refused.settled, settled.len() as u64);
    let why = refused.observed.unread.as_deref().expect("the refusal");
    assert!(why.contains(&format!("errno {}", libc::EBADE)), "{why}");
    let (result, _) = checked(dir, None, &passing_cell());
    assert_eq!(verdict(&result), (false, UNREAD), "neither road has read");
    let (writes, owed) = recorded(&base(dir), 2, Armed::Later(HELD, 1)).unwrap();
    let mut owed = owed.expect("the owner owes the reading");
    assert!(writes.is_none());
    let other = recorded(&base(dir), 3, Armed::Later(HELD, 1)).unwrap();
    assert!(other.1.is_none(), "another start's owner owes none");
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let devices: Rc<RefCell<Vec<SimControl>>> = Rc::default();
    let attached = Rc::clone(&devices);
    rig.watch = Some(Box::new(move |control| {
        attached.borrow_mut().extend(control.cloned());
    }));
    let (turns, written) = (Rc::new(Cell::new(0_u32)), Rc::new(Cell::new(0_usize)));
    let (turned, early) = (Rc::clone(&turns), Rc::clone(&written));
    owed.turn = Box::new(move || {
        turned.set(turned.get() + 1);
        for control in devices.borrow().iter() {
            early.set(early.get() + control.accepted(Operation::Write));
            control.tick(u32::MAX);
        }
    });
    let at_open = RefCell::new(None);
    let opened = |setup: &Setup| {
        *at_open.borrow_mut() = standing(&setup.state).ok().flatten();
    };
    let run = Run {
        opened: &opened,
        pattern: super::commands::counted(&acts()),
        ..Run::of(2)
    };
    let arming = (writes, Some(owed));
    let (second, latched) = hold::tenured(&mut rig, doubled, arming, By(&setup, run));
    assert_ne!(second.open, Opened::Refused, "{second:?}");
    assert_eq!((&second.stopped, latched), (&Stopped::Clean, false));
    let whole = whole_of(&settled, Road::Attach);
    assert_eq!(standing(dir), Ok(Some(whole.clone())));
    assert_eq!(at_open.into_inner(), Some(whole), "at the cache's open");
    assert!(turns.get() > 0, "the reads waited on the device");
    assert_eq!(
        written.get(),
        0,
        "no write of the start ahead of its reading"
    );
    let (result, tags) = checked(dir, None, &passing_cell());
    assert_eq!(verdict(&result), (true, "Warm"));
    assert_eq!(tags, ["RESULT", "CLOCK", READING_TAG]);
    let (_, owed) = recorded(&base(dir), 2, Armed::Later(HELD, 1)).unwrap();
    assert!(owed.is_none(), "a whole reading is made once");
}
