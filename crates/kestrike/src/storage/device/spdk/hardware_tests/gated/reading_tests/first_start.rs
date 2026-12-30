//! A cycle of the exercise `power-interruption` that was cut inside its first start, through the gated check's
//! command: the held first start, the second start and its reading as the reading's cases run them over the
//! simulated disk, and the composition the command runs, `check_under` over the cell's check with that
//! check's own record reads. The cell's commands refuse a caller outside the host's PID namespace, so each
//! case that runs the command runs there alone; a case that calls the cell's check below its command runs
//! in every namespace.

use std::collections::HashMap;
use std::sync::atomic::AtomicU32;

use super::super::super::cell::channel::{Call, Replied, Reply};
use super::super::super::cell::commands::{self, Seam, Seen, Var, readied};
use super::super::super::cell::exercise::{Ended, Exercise, GATED_READ, end_record};
use super::super::super::cell::inputs::Reader;
use super::super::super::cell::ledger::{Book, LEDGER, SCANNED};
use super::super::super::cell::measure::clock_us;
use super::super::super::cell::ops::{Op, Request};
use super::super::super::cell::pattern::{Act, Pattern as Acts};
use super::super::super::cell::rules::{OPENED_FRESH, OPENED_WARM, Opening};
use super::super::check::{check_for, held_ahead};
use super::super::commands_tests::{KEYS, SPAN};
use super::super::hold::{PENDING, PUBLICATION};
use super::super::owner::RESTART_PLAYED;
use super::super::owner_tests::SEED;
use super::super::replace_tests::{Cell, opening_of};
use super::super::status::{STATUS, kept};
use super::*;
use crate::failover::report::Phase;
use crate::failover::restart::tests::volume_id;
use crate::failover::zone_loop::tests::observe;
use crate::host::link::Status;
use crate::host::link::tests::run;
use crate::storage::store_tests::shard;

const FIXTURE: &str = "src/storage/device/spdk/hardware_tests/cell/fixtures/workload.json";
const PATTERN_RECORD: &str = "cell-pattern";

/// The workload file the cycle's commands name.
fn fixture() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE)
}

/// What the second start reads of the held unit.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    /// The unit as the interruption left it.
    Left,
    /// The unit's other image: bytes of the case's own over the kept write's range, which the trip record
    /// then states as the write's.
    Other,
    /// The start makes no reading.
    Unread,
}

/// A cycle that was cut inside its first start, as it stands while the owner of its last start serves.
struct Cut {
    host: Host,
    base: Base,
    instant: Instant,
    /// The last start, whose open the check judges.
    reader: u64,
    /// The refused open record of start 1 that the case's returning park left, which the case took out.
    refused: Vec<u8>,
    /// The attach facts of the simulated device, as the simulation gives them to each attach of the cycle.
    facts: AttachFacts,
}

/// What one run of the check's command gave: its exit, its one `RESULT` object, the tags of its lines and its
/// whole output.
#[derive(Debug)]
struct Printed {
    exit: i32,
    result: Option<Value>,
    tags: Vec<String>,
    text: String,
}

impl Printed {
    /// The exit with the verdict and the code of the `RESULT` line, where one was printed. A run that printed
    /// lines and no `RESULT` line among them reads as a failed verdict whose code is that output, so a
    /// comparison with a refusal, which prints nothing, does not take it.
    fn read(&self) -> (i32, Option<(bool, String)>) {
        let stated = |result: &Value| {
            let (ok, reason) = verdict(result);
            (ok, reason.to_owned())
        };
        let stray = || (!self.text.is_empty()).then(|| (false, format!("printed: {}", self.text)));
        (self.exit, self.result.as_ref().map(stated).or_else(stray))
    }
}

impl Cut {
    fn dir(&self) -> &Path {
        &self.base.state
    }

    /// The words of the cycle's commands, with the instant the cycle was armed under.
    fn words(&self) -> HashMap<String, String> {
        let base = &self.base;
        let words = [
            ("RUN", base.run.clone()),
            ("CYCLE", base.cycle.to_string()),
            ("DEVICE", base.device.to_str().unwrap().to_owned()),
            ("BYTES", base.bytes.to_string()),
            ("STATE", base.state.to_str().unwrap().to_owned()),
            ("LIMIT_S", base.limit_s.to_string()),
            ("WC_MANIFEST", "/etc/kestrike/wc.json".to_owned()),
            ("WORKLOAD", fixture().to_str().unwrap().to_owned()),
            ("SEED", SEED.to_string()),
            ("KEYS", KEYS.to_string()),
            ("INSTANT", self.instant.name().to_owned()),
        ];
        (words.into_iter())
            .map(|(name, word)| (Reader::name(name), word))
            .collect()
    }

    fn exercise(&self) -> Exercise {
        let words = self.words();
        Exercise::read(&|name| words.get(name).map(OsString::from)).unwrap()
    }

    /// The gated check's command under `words`.
    fn check(&self, words: &HashMap<String, String>) -> Printed {
        self.check_with(&|name: &str| words.get(name).map(OsString::from))
    }

    /// The gated check's command under the lookup `var`, through the command's own wiring ([`check_for`]):
    /// the case's user owns the state directory, and the caller is root on the case's host.
    fn check_with(&self, var: Var<'_>) -> Printed {
        let mut out = Vec::new();
        let exit = check_for(var, (own_euid(), (0, &self.host)), &mut out);
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<(&str, &str)> = (text.lines())
            .filter_map(|line| line.split_once(' '))
            .collect();
        let mut results = (lines.iter())
            .filter(|(tag, _)| *tag == "RESULT")
            .map(|(_, result)| serde_json::from_str::<Value>(result).unwrap());
        let result = results.next();
        assert!(results.next().is_none(), "one RESULT line at most: {text}");
        let tags = lines.iter().map(|(tag, _)| (*tag).to_owned()).collect();
        Printed {
            exit,
            result,
            tags,
            text,
        }
    }

    /// The check under the cycle's own words.
    fn checked(&self) -> Printed {
        self.check(&self.words())
    }

    /// The check under the cycle's own words with `name` set to `word`, or unset.
    fn checked_under(&self, name: &str, word: Option<&str>) -> Printed {
        let mut words = self.words();
        match word {
            Some(word) => words.insert(Reader::name(name), word.to_owned()),
            None => words.remove(&Reader::name(name)),
        };
        self.check(&words)
    }

    /// The record `name` of the state directory, as the JSON object of its one line.
    fn record(&self, name: &str) -> Value {
        let text = state::read(self.dir(), name).unwrap().expect(name);
        serde_json::from_str(text.trim_end()).unwrap()
    }

    /// One fill of `act` that the serving owner acknowledges, with no row in a ledger: an entry that the
    /// cycle's own records know nothing of.
    fn fill_unrecorded(&self, act: Act) {
        let exercise = self.exercise();
        let (acts, _) = exercise.loaded().unwrap();
        let open = opening_of(&self.base, self.reader, KEYS);
        let mut owner = commands::remote(&exercise, &acts, &open).unwrap();
        let request = Request {
            op: Op::Fill,
            key: act.key,
            version: act.version,
            class: acts.class(act.key),
        };
        assert_eq!(owner.call(request).unwrap().replied, Replied::Acked);
    }
}

/// `cut` is [`cut_direct`] for a case that runs the check's command: the cell's commands refuse a caller
/// outside the host's PID namespace, so such a case runs there alone. `None` where the commands cannot run.
fn cut<T: Send>(
    instant: Instant,
    of: (u64, Unit),
    commands: impl FnOnce(&Cut) -> T + Send,
) -> Option<T> {
    if Host::system().in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the commands need the host's PID namespace");
        return None;
    }
    Some(cut_direct(instant, of, commands))
}

/// `cut_direct` runs one cycle over the simulated disk up to the open of its last start, and `commands` beside
/// the owner that start serves: the first start held at `instant`, the park's state restored, the start
/// `reader` with its records and, at start 2, its reading of `unit`, and that start's tenure. A reader of 3
/// stands behind a start 2 that left its start record alone, as a start refused at its bind does. The gated
/// start's record of start 1 is the first owner's own, written ahead of its open: the fixture takes its bytes
/// at the park, holds the entry to those bytes behind the park's return, and lays nothing at that name. It
/// asks nothing of the caller's PID namespace, so a case that runs no command of the cell runs everywhere.
fn cut_direct<T: Send>(
    instant: Instant,
    (reader, unit): (u64, Unit),
    commands: impl FnOnce(&Cut) -> T + Send,
) -> T {
    let host = Host::system();
    let name = instant.name();
    let cell = Cell::sized(1 << 30);
    let (setup, dir) = (&cell.setup, cell.base.state.as_path());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let Hung {
        tenured,
        at_park,
        mut doubled,
        ..
    } = hung(setup, &mut rig, instant, true);
    let at_park = at_park.unwrap_or_else(|| panic!("{name}: {tenured:?}"));
    assert_eq!(tenured.open, Opened::Refused, "{name}: no open");
    // A unit's park never returns. The case's does, into a tenure that leaves a refused open record and
    // what it wrote behind it; those entries go, so the directory stands as at the park.
    let refused = std::fs::read(dir.join(record_name("open", 1))).unwrap();
    for entry in entries_of(dir) {
        if !at_park.entries.contains(&entry) {
            std::fs::remove_file(dir.join(entry)).unwrap();
        }
    }
    assert_eq!(entries_of(dir), at_park.entries, "{name}: behind the park");
    // The first owner wrote its start's record ahead of the held write, and nothing wrote it again.
    assert!(
        matches!(at_park.gated, Ok(Some(_))),
        "{name}: the gated record of start 1 at the park: {:?}",
        at_park.gated
    );
    let gated = at_park.gated.as_ref().ok().and_then(Option::as_deref);
    let behind = stood(&dir.join(record_name("gated", 1)));
    assert_eq!(
        behind.as_ref().map(Option::as_deref),
        Ok(gated),
        "{name}: the gated record of start 1 behind the park's return"
    );
    let trip = at_park.trip.expect("the trip record at the park");
    assert!(trip.kept, "{name}: a kept write");
    let mut medium = rig.media.borrow().clone();
    if unit == Unit::Other {
        let range = trip.start as usize..(trip.start + u64::from(trip.len)) as usize;
        medium[range.clone()].fill(0x5a);
        let new = medium[range].chunks(PIECE).map(sha256_of).collect();
        let restated = Trip { new, ..trip };
        state::publish(dir, TRIP, restated.line().as_bytes()).unwrap();
    }
    match reader {
        2 => restarted(dir),
        _ => {
            started(dir, 2);
            started(dir, reader);
        }
    }
    let scratch = Scratch::new();
    if reader == 2 && unit != Unit::Unread {
        let host = hosted(&scratch);
        let bytes = cell.base.bytes;
        let node = Prebind {
            bytes,
            ..prebind(&host, &medium, Fault::None)
        };
        bound(setup, &scratch, &host, Some(node));
    }
    // The records the cell's owner command leaves of the start beside the simulated tenure's own.
    let entered = tenure_record(&cell.base, reader);
    state::publish(dir, &record_name("tenure", reader), entered.as_bytes()).unwrap();
    let workload = std::fs::read(fixture()).unwrap();
    readied(&cell.base, reader, &sha256_of(&workload)).unwrap();
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let cut = Cut {
        host,
        base: cell.base.clone(),
        instant,
        reader,
        refused,
        facts: crate::storage::volume_fixture::facts_for(
            shape().bytes,
            arena.config().pool(PoolKind::ReceiveWrite).buffer_len,
        ),
    };
    let requested = AtomicBool::new(false);
    let open = dir.join(record_name("open", reader));
    let (tenured, done) = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let _requested = Raised(&requested);
            let begun = std::time::Instant::now();
            while !open.exists() && begun.elapsed() < SPAN {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(open.exists(), "{name}: no open record of start {reader}");
            commands(&cut)
        });
        let run = Run {
            pattern: counted(&acts()),
            requested: Some(&requested),
            stops_at_open: false,
            ..Run::of(reader)
        };
        let tenured = tenured_by(&mut rig, &mut doubled, setup, run);
        (tenured, client.join().unwrap())
    });
    assert_eq!(tenured.open, Opened::Cold, "{name}: {tenured:?}");
    done
}

/// One part of the proof made wrong: what is wrong, the entry, the bytes planted at it, or none where it is
/// taken away, and the bytes put back behind the check, or none where no entry stood.
type Wrong<'w> = (&'static str, &'w str, Option<Vec<u8>>, Option<&'w [u8]>);

/// The row of the proof's table whose writes record the proof still takes.
const INSIDE: &str = "a read's line that ends at the exercise's last byte";
/// The rows of the proof's table whose writes record states, ahead of the held line, a write of another
/// shape than the state's that the device failed: with a failed `nvme` status, and with the status of a
/// write of which it took only a prefix of the parts. The proof takes each.
const FAILED_AHEAD: &str = "a write of another shape that failed with an nvme status";
const UNSENT_AHEAD: &str = "a write of another shape whose completion states unsent";

/// The rows of the writes record's own statements: a write of the payload that the record states as completed
/// ahead of the held line, whole or failed, and the two edges of the arming line's payload; a record that
/// replays as pointed; and a held root slot's write of a part of its unit. `DELTA` and `BELOW` are the two
/// that the proof still takes.
const FED: &str = "a completed payload write ahead of the held line";
const FED_FAILED: &str = "a failed payload write ahead of the held line";
const DELTA: &str =
    "a completed write that ends at the payload's first byte ahead of the held line";
const EDGE: &str = "an arming line whose payload begins at the exercise's bytes";
const BELOW: &str = "an arming line whose payload begins one unit below the exercise's bytes";
const POINTED: &str = "a record armed behind a publication, which replays as pointed";
const SHORT: &str = "a held root slot's write of 512 bytes at byte 0, with its trip record";

const STATES: [Instant; 2] = [Instant::RootSlotWrite, Instant::ActivationWrite];
const REFUSED: (i32, Option<(bool, String)>) = (2, None);

fn passed() -> (i32, Option<(bool, String)>) {
    (0, Some((true, "opened cold".to_owned())))
}

fn failed(rule: &str) -> (i32, Option<(bool, String)>) {
    (0, Some((false, rule.to_owned())))
}

/// The lines of a check that judged a cycle whose reading stands.
const JUDGED: [&str; 3] = ["RESULT", "CLOCK", READING_TAG];

/// Behind `instant`, one of the two states, the second start opens cold, and the check's command, through its
/// own record reads, prints one `RESULT` line with `ok` true and the second open's word and code, one `CLOCK`
/// line and one `READING` line, and exits 0: with no pattern record, no fill and no ledger behind the cut. It
/// writes no pattern record, leaves a ledger of its header alone, and its report states the printed result.
/// With the cold restart's checkpoint note then changed to a named checkpoint, the same cycle is still
/// judged, exit 0, and fails rule 3: the admission is no pass of the open.
fn judged_with_no_fill(instant: Instant) {
    let name = instant.name();
    cut(instant, (2, Unit::Left), |cut| {
        let dir = cut.dir();
        for entry in [PATTERN_RECORD, LEDGER] {
            assert!(!dir.join(entry).exists(), "{name}: {entry} ahead of it");
        }
        let printed = cut.checked();
        assert_eq!(printed.read(), passed(), "{name}: {printed:?}");
        assert_eq!(printed.tags, JUDGED, "{name}");
        let result = printed.result.as_ref().unwrap();
        let open = cut.record(&record_name("open", 2));
        let stated = (&result["open"], &result["reason_code"]);
        assert_eq!(stated, (&open["open"], &open["reason_code"]), "{name}");
        assert_eq!(result["open"], json!("cold"), "{name}");
        assert!(!dir.join(PATTERN_RECORD).exists(), "{name}: the record");
        let (ledger, _) = Book::open(dir, &cut.exercise().header())
            .unwrap()
            .expect("the ledger the check created");
        assert!(ledger.lines.is_empty(), "{name}: {:?}", ledger.lines);
        let mut report = cut.record(&record_name("check", 2))["result"].clone();
        report["format_version"] = json!(report["format_version"].as_u64().unwrap().to_string());
        assert_eq!(&report, result, "{name}: the report states the result");

        let gated = record_name("gated", 2);
        let mut named = cut.record(&gated);
        // The owner states the note and the first Publish's cause from one value, so the case changes both.
        let stated = (&named["checkpoint_named"], &named["first_publish"]["cause"]);
        assert_eq!(stated, (&json!(false), &json!("cold-open")), "{name}");
        named["checkpoint_named"] = json!(true);
        named["first_publish"]["cause"] = json!("time-ceiling");
        state::publish(dir, &gated, format!("{named}\n").as_bytes()).unwrap();
        let printed = cut.checked();
        assert_eq!(printed.read(), failed("check:3"), "{name}: {printed:?}");
        assert_eq!(printed.tags, JUDGED, "{name}");
    });
}

#[test]
fn a_cycle_cut_at_its_root_slot_write_is_judged_with_no_pattern_record_and_no_fill() {
    judged_with_no_fill(Instant::RootSlotWrite);
}

#[test]
fn a_cycle_cut_at_its_activation_write_is_judged_with_no_pattern_record_and_no_fill() {
    judged_with_no_fill(Instant::ActivationWrite);
}

/// A cut cycle with its trip record gone holds no pattern record and no open record of start 1 either, and
/// the check keeps its refusal, exit 2, with no line, no ledger and no report. With the trip record put back
/// the same records pass: the cut is read from a record of the first start and never from a missing one.
#[test]
fn without_its_trip_record_the_cut_cycle_keeps_the_refusal_for_a_missing_pattern_record() {
    for instant in STATES {
        let name = instant.name();
        let Some(()) = cut(instant, (2, Unit::Left), |cut| {
            let dir = cut.dir();
            let trip = std::fs::read(dir.join(TRIP)).unwrap();
            std::fs::remove_file(dir.join(TRIP)).unwrap();
            let absent = [PATTERN_RECORD.to_owned(), record_name("open", 1)];
            for entry in &absent {
                assert!(!dir.join(entry).exists(), "{name}: {entry}");
            }
            let printed = cut.checked();
            assert_eq!(printed.read(), REFUSED, "{name}: {printed:?}");
            assert!(printed.tags.is_empty(), "{name}: {:?}", printed.tags);
            for entry in [LEDGER.to_owned(), record_name("check", 2)] {
                assert!(!dir.join(&entry).exists(), "{name}: {entry} behind it");
            }
            state::publish(dir, TRIP, &trip).unwrap();
            let printed = cut.checked();
            assert_eq!(printed.read(), passed(), "{name}: {printed:?}");
        }) else {
            return;
        };
    }
}

/// The proof with one thing wrong at a time, each over the records that pass before it and behind it: a
/// writes record with a read's line past the exercise's bytes, where one whose read ends at their last byte
/// is still taken and judged, and so is one that states, ahead of the held line, a write of another shape
/// than the state's with a failed completion, of an `nvme` status or of the status `unsent`; a writes record of another cycle; a start record at the writer's ordinal that is not the one the header
/// states; no tenure record of the writer; a trip record of another tenure and, where the state admits a
/// second range, one for another hold than the record's last line; the mark of a pending publish, at its name
/// and moved aside; an entry at the name of start 1's open, ready or endings record; and a writes record
/// that states no hold beside no trip record. Each keeps the refusal, exit 2 with no line.
#[test]
fn each_part_of_the_proof_that_fails_keeps_the_refusal() {
    for instant in STATES {
        let name = instant.name();
        let Some(read) = cut(instant, (2, Unit::Left), |cut| {
            let dir = cut.dir();
            let put = |entry: &str, bytes: &[u8]| state::publish(dir, entry, bytes).unwrap();
            let read = |entry: &str| std::fs::read(dir.join(entry)).unwrap();
            let (writes, trip, start) = (read(WRITES), read(TRIP), read(&record_name("start", 1)));
            let of = Header::of(&writes).expect("the writes record's header");
            let stood = Trip::standing(dir).unwrap().expect("the trip record");
            let behind = &writes[of.line().len()..];
            let restated = |header: Header| [header.line().as_bytes(), behind].concat();
            let other_cycle = restated(Header {
                cycle: of.cycle + 1,
                ..of.clone()
            });
            let other_start = start_record(&base(dir), 1, SECOND_BOOT, (2, None, None), true);
            let other_tenure = Trip {
                of: Header {
                    started: sha256_of(other_start.as_bytes()),
                    ..stood.of.clone()
                },
                ..stood.clone()
            };
            // A root slot's write is one block at byte 0 or at the byte of its own length, so the other
            // slot's range is a hold of the same state that the record's last line does not state. The
            // activation record has one place.
            let other_hold = (instant == Instant::RootSlotWrite).then(|| Trip {
                start: u64::from(stood.len) - stood.start,
                ..stood.clone()
            });
            let (aside, open, ready, endings) = (
                format!("{PENDING}.{}.aside", std::process::id()),
                record_name("open", 1),
                record_name("ready", 1),
                record_name("endings", 1),
            );
            let (first, entered) = (record_name("start", 1), record_name("tenure", 1));
            let tenure = read(&entered);
            let (started, tripped) = (other_start.into_bytes(), other_tenure.line().into_bytes());
            let mark = b"pending\n".to_vec();
            let blank = b"{}\n".to_vec();
            // A root read's line ahead of the held line, which is the record's last: one that ends at the
            // exercise's last byte, and one that ends a unit past it.
            let held = writes[..writes.len() - 1]
                .iter()
                .rposition(|byte| *byte == b'\n');
            let held = held.expect("a line ahead of the held line") + 1;
            let reading_to = |end: u64| {
                let len = u32::try_from(end).expect("a read's length");
                let line = format!("{}\n", json!({ "read": { "start": 0, "len": len } }));
                [&writes[..held], line.as_bytes(), &writes[held..]].concat()
            };
            let (inside, past) = (cut.base.bytes, cut.base.bytes + PIECE as u64);
            // A write of one unit at unit 16, which is no root slot's shape and not the activation
            // record's, with its failed completion, ahead of the held line: the record's next write, of
            // its first attach, with the `qualified` that the profile of that attach's facts gives.
            let failing = |status: Value| {
                let text = std::str::from_utf8(&writes[..held]).unwrap();
                let lines = text.lines().skip(1);
                let lines: Vec<Value> = lines
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect();
                let attach = lines.iter().find(|line| line.get("facts").is_some());
                let attach = attach.expect("the attach's line");
                let facts = hold::attested(&attach["facts"]).expect("the attach's facts");
                let range = DeviceRange::new(16 * UNIT, PIECE as u32).unwrap();
                let profile = PersistenceProfile::derive(&facts).ok();
                let qualified = profile.is_some_and(|profile| profile.qualifies(range));
                let number = lines
                    .iter()
                    .filter(|line| line.get("write").is_some())
                    .count();
                let stated = json!({
                    "write": number, "attach": attach["attach"], "start": range.start(), "len": PIECE,
                    "sha256": [sha256_of(&piece(0x16))], "qualified": qualified,
                });
                let ended = json!({ "completed": number, "status": status, "ok": false });
                let planted = format!("{stated}\n{ended}\n");
                [&writes[..held], planted.as_bytes(), &writes[held..]].concat()
            };
            let mut rows: Vec<Wrong<'_>> = vec![
                (
                    INSIDE,
                    WRITES,
                    Some(reading_to(inside)),
                    Some(writes.as_slice()),
                ),
                (
                    FAILED_AHEAD,
                    WRITES,
                    Some(failing(json!({ "nvme": 2 }))),
                    Some(writes.as_slice()),
                ),
                (
                    UNSENT_AHEAD,
                    WRITES,
                    Some(failing(json!({ "unsent": true }))),
                    Some(writes.as_slice()),
                ),
                (
                    "a read's line past the exercise's bytes",
                    WRITES,
                    Some(reading_to(past)),
                    Some(writes.as_slice()),
                ),
                (
                    "a writes record of another cycle",
                    WRITES,
                    Some(other_cycle),
                    Some(writes.as_slice()),
                ),
                (
                    "another start record at the writer's ordinal",
                    first.as_str(),
                    Some(started),
                    Some(start.as_slice()),
                ),
                (
                    "no tenure record of the writer",
                    entered.as_str(),
                    None,
                    Some(tenure.as_slice()),
                ),
                (
                    "a trip record of another tenure",
                    TRIP,
                    Some(tripped),
                    Some(trip.as_slice()),
                ),
                (
                    "the mark of a pending publish",
                    PENDING,
                    Some(mark.clone()),
                    None,
                ),
                ("the mark moved aside", aside.as_str(), Some(mark), None),
                (
                    "an open record of start 1",
                    open.as_str(),
                    Some(cut.refused.clone()),
                    None,
                ),
                (
                    "a ready record of start 1",
                    ready.as_str(),
                    Some(blank.clone()),
                    None,
                ),
                (
                    "an endings record of start 1",
                    endings.as_str(),
                    Some(blank),
                    None,
                ),
            ];
            if let Some(other) = &other_hold {
                let line = other.line().into_bytes();
                rows.push((
                    "a trip record of another hold",
                    TRIP,
                    Some(line),
                    Some(trip.as_slice()),
                ));
            }
            let mut read = vec![("ahead of the rows", cut.checked().read())];
            for (what, entry, planted, restored) in rows {
                match planted {
                    Some(bytes) => put(entry, &bytes),
                    None => std::fs::remove_file(dir.join(entry)).unwrap(),
                }
                read.push((what, cut.checked().read()));
                match restored {
                    Some(bytes) => put(entry, bytes),
                    None => std::fs::remove_file(dir.join(entry)).unwrap(),
                }
                read.push(("restored", cut.checked().read()));
            }
            // The record's lines behind its header, each the one text of its value: the arming line first and
            // the held line last.
            let text = std::str::from_utf8(behind).unwrap();
            let lines: Vec<Value> = (text.lines())
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            let record_of = |lines: &[Value]| {
                let behind: String = lines.iter().map(|line| format!("{line}\n")).collect();
                [of.line().as_bytes(), behind.as_bytes()].concat()
            };
            assert_eq!(record_of(&lines), writes, "{name}: the record's lines");
            let (ahead, last) = lines.split_at(lines.len() - 1);
            let edge = |name: &str| lines[0]["armed"][name].as_u64().expect("a region's edge");
            let (delta, payload, unit) = (edge("delta"), edge("payload"), PIECE as u64);
            let bytes = cut.base.bytes;
            assert!(
                delta + unit <= payload && payload < bytes,
                "{name}: {delta} {payload}"
            );
            let attach = (ahead.iter()).find_map(|line| line.get("facts").and(line.get("attach")));
            let attach = attach.cloned().expect("an attach's line with its facts");
            let wrote = |line: &&Value| line.get("write").is_some();
            let next = ahead.iter().filter(wrote).count() as u64;
            // A write's line states `qualified` as its attach's facts derive it. The case derives the flag from
            // the simulation's own facts of the device and the write's range, by the cache's rule and as the
            // wrapper does, and from no answer of the replay, which it then holds to that line.
            let profile = PersistenceProfile::derive(&cut.facts).ok();
            let written = |ahead: &[Value], number: u64, start: u64| {
                let digest = sha256_of(&[0x3c; PIECE]);
                let range = DeviceRange::new(start, PIECE as u32).expect("a unit's range");
                let qualified = profile
                    .as_ref()
                    .is_some_and(|profile| profile.qualifies(range));
                let line = json!({
                    "write": number, "attach": attach, "start": start, "len": PIECE,
                    "sha256": [digest], "qualified": qualified,
                });
                let lines = [ahead, std::slice::from_ref(&line)].concat();
                let taken = reading::replay(&record_of(&lines)).is_ok();
                assert!(
                    taken,
                    "{name}: the replay takes a write of a unit at {start}"
                );
                line
            };
            // One write of a unit at `start` ahead of the held line, with a completion's line or with none.
            let fed = |start: u64, ok: Option<bool>| {
                let write = written(ahead, next, start);
                let ended = ok.map(|ok| completed(next, ok));
                let lines =
                    (ahead.iter().cloned().chain([write]).chain(ended)).chain(last.to_vec());
                record_of(&lines.collect::<Vec<_>>())
            };
            let edged = |payload: u64| {
                let mut lines = lines.clone();
                lines[0]["armed"]["payload"] = json!(payload);
                record_of(&lines)
            };
            // A record armed behind a publication, which states one ahead of its held write: a payload
            // write with no terminal and a completed block of the delta region behind it.
            let pointed = {
                let fill = written(ahead, next, payload);
                let mut lines: Vec<Value> = ahead.iter().cloned().chain([fill]).collect();
                let block = written(&lines, next + 1, payload - unit);
                lines.extend([block, completed(next + 1, true)]);
                lines.extend(last.to_vec());
                lines[0]["armed"]["behind"] = json!(PUBLICATION);
                record_of(&lines)
            };
            let records = [
                (FED, fed(payload, Some(true))),
                (FED_FAILED, fed(payload, Some(false))),
                (DELTA, fed(payload - unit, Some(true))),
                (EDGE, edged(bytes)),
                (BELOW, edged(bytes - unit)),
                (POINTED, pointed),
            ];
            for (what, planted) in records {
                put(WRITES, &planted);
                // Each record replays for start 2 beside the standing trip record, so what refuses it is the
                // proof's own rule.
                let replayed = reading::record(dir, &super::start(2), bytes);
                let replayed = replayed.unwrap_or_else(|why| panic!("{name}: {what}: {why}"));
                let tripped = reading::tripped(dir, &replayed);
                assert!(
                    matches!(tripped, Ok(Some(_))),
                    "{name}: {what}: {tripped:?}"
                );
                let stated = (replayed.pointed, replayed.fed);
                let expected = (what == POINTED, [FED, FED_FAILED].contains(&what));
                assert_eq!(stated, expected, "{name}: {what}");
                read.push((what, cut.checked().read()));
                put(WRITES, &writes);
                read.push(("restored", cut.checked().read()));
            }
            if instant == Instant::RootSlotWrite {
                // A kept hold of 512 bytes at byte 0 with its trip record: a root slot's shape, which the
                // replay and the trip record's reader take, and a part of the slot's unit alone.
                let mut short = lines.clone();
                let held = short.last_mut().expect("the held line");
                held["held"]["start"] = json!(0);
                held["held"]["len"] = json!(512);
                let part = Trip {
                    start: 0,
                    len: 512,
                    old: vec![sha256_of(&[0; 512])],
                    new: vec![sha256_of(&[0x3c; 512])],
                    ..stood.clone()
                };
                put(WRITES, &record_of(&short));
                put(TRIP, part.line().as_bytes());
                let replayed = reading::record(dir, &super::start(2), bytes);
                let replayed = replayed.unwrap_or_else(|why| panic!("{name}: {SHORT}: {why}"));
                let tripped = reading::tripped(dir, &replayed);
                assert_eq!(tripped.as_ref(), Ok(&Some(part)), "{name}: {SHORT}");
                read.push((SHORT, cut.checked().read()));
                put(WRITES, &writes);
                put(TRIP, &trip);
                read.push(("restored", cut.checked().read()));
            }
            // The writes record cut back ahead of its held line, beside no trip record: a record that states no
            // hold, which the trip record's reader takes as one.
            put(WRITES, &writes[..held]);
            std::fs::remove_file(dir.join(TRIP)).unwrap();
            let unheld = reading::record(dir, &super::start(2), cut.base.bytes);
            let unheld = unheld.unwrap_or_else(|why| panic!("{name}: {why}"));
            let stated = reading::tripped(dir, &unheld);
            assert!(matches!(stated, Ok(None)), "{name}: {stated:?}");
            read.push(("no held line and no trip record", cut.checked().read()));
            put(WRITES, &writes);
            put(TRIP, &trip);
            read.push(("restored", cut.checked().read()));
            read
        }) else {
            return;
        };
        for (at, (what, read)) in read.into_iter().enumerate() {
            let expected = match what {
                "ahead of the rows" | "restored" => passed(),
                // The proof takes the record, and the reading's report states another record's digest.
                INSIDE | FAILED_AHEAD | UNSENT_AHEAD | DELTA | BELOW => failed("check:reading"),
                _ => REFUSED,
            };
            assert_eq!(read, expected, "{name}: row {at}: {what}");
        }
    }
}

/// A cycle whose last start is start 3, behind a start 2 that left its start record alone, holds every record
/// of the proof as start 3 reads it, and the check keeps the refusal: the proof is held to the exercise's
/// second start.
#[test]
fn a_cut_cycle_whose_last_start_is_the_third_keeps_the_refusal() {
    for instant in STATES {
        let name = instant.name();
        let Some(()) = cut(instant, (3, Unit::Unread), |cut| {
            let dir = cut.dir();
            let replay = reading::record(dir, &start(3), cut.base.bytes);
            let replay = replay.unwrap_or_else(|why| panic!("{name}: {why}"));
            assert_eq!(replay.header.ordinal, 1, "{name}: the writer");
            let trip = reading::tripped(dir, &replay);
            assert!(matches!(trip, Ok(Some(_))), "{name}: {trip:?}");
            let printed = cut.checked();
            assert_eq!(printed.read(), REFUSED, "{name}: {printed:?}");
            assert!(printed.tags.is_empty(), "{name}: {:?}", printed.tags);
        }) else {
            return;
        };
    }
}

/// No fill was sent in such a cycle, so a hit of any key fails it. One entry that no record of the cycle
/// states, and a miss of every other key: the entry of the pattern's first act, at that act's version with
/// its intact bytes, which rule 1 credits in every other cycle as an act whose row may be lost; and the first
/// fill of another key. Each reads `check:1`, exit 0.
#[test]
fn a_hit_of_any_key_behind_the_cut_reads_check_1() {
    for instant in STATES {
        for first in [true, false] {
            let what = format!("{}, the first act: {first}", instant.name());
            let Some(printed) = cut(instant, (2, Unit::Left), |cut| {
                let (acts, _) = cut.exercise().loaded().unwrap();
                let begun = acts.steps().next().expect("the pattern's first act");
                assert_eq!(begun.op, Op::Fill, "{what}: the first act");
                let other = |act: &Act| act.op == Op::Fill && act.key != begun.key;
                let act = match first {
                    true => begun,
                    false => acts.steps().find(other).expect("a fill of another key"),
                };
                cut.fill_unrecorded(act);
                cut.checked()
            }) else {
                return;
            };
            assert_eq!(printed.read(), failed("check:1"), "{what}: {printed:?}");
            assert_eq!(printed.tags, JUDGED, "{what}");
        }
    }
}

/// The held unit is judged behind the admission, as in every other cycle, and no passing reading is asked for
/// the admission: a unit that reads as its other image reads `check:held-unit` beside its `READING` line, and
/// a cycle whose second start made no reading reads `check:reading` with no such line. Both exit 0.
#[test]
fn the_held_unit_of_a_cut_cycle_is_judged_behind_the_admission() {
    for instant in STATES {
        let rows = [
            (Unit::Other, "check:held-unit", &JUDGED[..]),
            (Unit::Unread, "check:reading", &JUDGED[..2]),
        ];
        for (unit, rule, tags) in rows {
            let Some(printed) = cut(instant, (2, unit), |cut| cut.checked()) else {
                return;
            };
            let what = format!("{}: {rule}", instant.name());
            assert_eq!(printed.read(), failed(rule), "{what}: {printed:?}");
            assert_eq!(printed.tags, tags, "{what}");
        }
    }
}

/// Behind the proof the check takes the cycle over no ledger, and over a ledger that holds its header alone,
/// and over no other: a ledger with one valid row of the pattern's first act and one with a torn first row
/// each keep the refusal, exit 2, and stand unchanged by their bytes, with no report beside them. A second
/// check of the same cycle, over the header that the first check left, prints the first check's result again.
#[test]
fn a_cut_cycle_is_taken_over_no_ledger_or_its_header_alone() {
    for instant in STATES {
        let name = instant.name();
        let Some(()) = cut(instant, (2, Unit::Left), |cut| {
            let dir = cut.dir();
            let exercise = cut.exercise();
            let (acts, _) = exercise.loaded().unwrap();
            let begun = acts.steps().next().expect("the pattern's first act");
            let session = opening_of(&cut.base, 2, KEYS).session.unwrap();
            let ledger = dir.join(LEDGER);
            for row in ["a row", "a torn row"] {
                let mut book = Book::create(dir, &exercise.header()).unwrap();
                match row {
                    "a row" => drop(
                        book.append(begun.op, begun.key, begun.version, session)
                            .unwrap(),
                    ),
                    _ => {
                        use std::io::Write as _;
                        let mut torn = std::fs::OpenOptions::new()
                            .append(true)
                            .open(&ledger)
                            .unwrap();
                        torn.write_all(br#"{"seq":0"#).unwrap();
                    }
                }
                drop(book);
                let stood = std::fs::read(&ledger).unwrap();
                let printed = cut.checked();
                assert_eq!(printed.read(), REFUSED, "{name}: {row}: {printed:?}");
                assert!(printed.tags.is_empty(), "{name}: {row}");
                assert_eq!(
                    std::fs::read(&ledger).unwrap(),
                    stood,
                    "{name}: {row}: the bytes"
                );
                let report = dir.join(record_name("check", 2));
                assert!(!report.exists(), "{name}: {row}: no report");
                std::fs::remove_file(&ledger).unwrap();
            }
            let first = cut.checked();
            assert_eq!(first.read(), passed(), "{name}: no ledger: {first:?}");
            let header = std::fs::read(&ledger).unwrap();
            assert_eq!(
                header.iter().filter(|byte| **byte == b'\n').count(),
                1,
                "{name}: a header alone"
            );
            let again = cut.checked();
            assert_eq!(
                again.read(),
                passed(),
                "{name}: the header alone: {again:?}"
            );
            assert_eq!(
                (&again.result, &again.tags),
                (&first.result, &first.tags),
                "{name}"
            );
            assert_eq!(
                std::fs::read(&ledger).unwrap(),
                header,
                "{name}: the header's bytes"
            );
        }) else {
            return;
        };
    }
}

/// The proof is taken under the cycle's own words alone. With the records that pass, each of these keeps the
/// refusal, exit 2 with no line: the control arm; an event; no instant's word; the other state whose hold
/// stands in the first start; and a state of a fill.
#[test]
fn the_proof_of_a_cut_cycle_is_taken_under_the_cycle_s_own_words_alone() {
    for instant in STATES {
        let name = instant.name();
        let other = STATES.into_iter().find(|state| *state != instant).unwrap();
        let Some(read) = cut(instant, (2, Unit::Left), |cut| {
            let rows = [
                ("the control arm", "ARM", Some("control")),
                ("the event cut", "EVENT", Some("cut")),
                ("no instant's word", "INSTANT", None),
                (
                    "the other state of the first start",
                    "INSTANT",
                    Some(other.name()),
                ),
                (
                    "a state of a fill",
                    "INSTANT",
                    Some(Instant::SegmentWrite.name()),
                ),
            ];
            let mut read = vec![(
                "the cycle's own words",
                cut.checked_under("ARM", Some("event")).read(),
            )];
            for (what, word, value) in rows {
                read.push((what, cut.checked_under(word, value).read()));
            }
            read.push(("the cycle's own words", cut.checked().read()));
            read
        }) else {
            return;
        };
        for (what, read) in read {
            let expected = match what {
                "the cycle's own words" => passed(),
                _ => REFUSED,
            };
            assert_eq!(read, expected, "{name}: {what}");
        }
    }
}

/// A `fill` that ran beside the check, behind the check's read of the pattern record's absence, and that ended
/// behind its first act and ahead of that act's row, leaves the pattern record beside a ledger of its header
/// alone. `fill` publishes the record under the ledger's lock, so the check settles the record's absence only
/// behind its own read of the ledger, under that lock. The case hands the cell's check a proof whose callback
/// leaves a closed ledger of its header alone and a hook that runs inside the check's read of that ledger,
/// under the lock: there a second open of the ledger is refused as another writer's, and there the case
/// publishes the pattern record. The check keeps a refusal, exit 2 with no line and no report: a second read
/// of the record that stood ahead of the ledger's read would find none and judge the cycle as one that sent no
/// act. The case calls the cell's check below its command, so
/// it runs in every PID namespace. The cycle's run returns the counts of its proof and of its hook, and the case
/// holds them to one each: a run that returned ahead of its cycle has no counts of one to return.
#[test]
fn a_pattern_record_written_behind_the_check_s_first_read_keeps_a_refusal() {
    for instant in STATES {
        let name = instant.name();
        let ran = second_read(instant);
        assert_eq!(
            ran,
            (1, 1),
            "{name}: the proof was asked and the hook ran, once each"
        );
    }
}

/// The cycle of [`a_pattern_record_written_behind_the_check_s_first_read_keeps_a_refusal`] under `instant`, with
/// its assertions on the check: how often the proof was asked and how often the hook ran.
fn second_read(instant: Instant) -> (u32, u32) {
    let name = instant.name();
    let (asked, scanned) = (AtomicU32::new(0), Arc::new(AtomicU32::new(0)));
    cut_direct(instant, (2, Unit::Left), |cut| {
        let (dir, exercise) = (cut.dir(), cut.exercise());
        let seen = hostless();
        // The ledger's bytes as the proof's callback created it: its header alone.
        let created = std::cell::RefCell::new(None);
        let filled = |exercise: &Exercise, last: u64, open: &Opening| {
            asked.fetch_add(1, Ordering::Relaxed);
            let header = exercise.header();
            drop(Book::create(dir, &header).unwrap());
            created.replace(Some(std::fs::read(dir.join(LEDGER)).unwrap()));
            let workload = std::fs::read(fixture()).unwrap();
            let (record, stands) = commands::patterned(exercise, &workload).unwrap();
            assert!(!stands, "{name}: no pattern record ahead of the proof");
            let (place, ran) = (dir.to_path_buf(), Arc::clone(&scanned));
            SCANNED.set(Some(Box::new(move || {
                ran.fetch_add(1, Ordering::Relaxed);
                // The check holds the ledger's lock from here to its return.
                let second = Book::open(&place, &header).map(drop);
                assert_eq!(second, Err("the ledger has another writer".to_owned()));
                state::publish(&place, PATTERN_RECORD, record.as_bytes()).unwrap();
            })));
            held_ahead(instant, exercise, last, open)
        };
        let mut out = Vec::new();
        let seams = (commands::answering, commands::remote);
        let proving = Seam::proving(&filled);
        let exit = commands::checked(&exercise, &seen, seams, &mut clock_us, &mut out, proving);
        assert!(SCANNED.take().is_none(), "{name}: the hook was taken");
        assert_eq!((exit, out.as_slice()), (2, &[][..]), "{name}");
        let report = dir.join(record_name("check", 2));
        assert!(!report.exists(), "{name}: no report");
        // The ledger stands byte for byte as it was created, read ahead of any open that would repair it.
        let stands = std::fs::read(dir.join(LEDGER)).unwrap();
        assert_eq!(Some(stands), created.take(), "{name}: the ledger's bytes");
    });
    (
        asked.load(Ordering::Relaxed),
        scanned.load(Ordering::Relaxed),
    )
}

/// The row of the further records' table whose status record the proof still takes.
const UNSERVED: &str = "a status of start 1 with no entry";

/// The rows of a second open that is no restart's cold open: behind a first start whose store named no
/// checkpoint, and behind one whose record names one.
const WARM: &str = "a warm second open behind a first start that named no checkpoint";
const WARM_NAMED: &str =
    "a warm second open under the restart's epoch 4 behind a first start that named a checkpoint";
const FRESH: &str = "a second open coded as a first acquisition's behind a held first start";
const FRESH_NAMED: &str =
    "a second open coded as a first acquisition's behind a first start that named a checkpoint";

/// A held first start of the cell's own gated owner leaves three records, of which the simulated tenure
/// leaves one: the took record, which the cell's owner writes behind its tenure record and ahead of the hold;
/// the gated start's record in its form ahead of the open, which the first owner of every case wrote; and the
/// failed end record of the interrupted unit. With the three
/// standing the cycle is judged, also beside a status of start 1 that holds no entry and counts no answered
/// request. Over them each of these
/// keeps the refusal, exit 2 with no line, one at a time: no gated record of start 1; one under another seed,
/// under another key count, short of a member, and with a first Publish, with its turn or with none; one
/// whose members disagree with a write ahead of the open, by a named checkpoint beside its seeded store, by a
/// `queue` object, by the restart's word among what was played, by nothing played, or by form 1, which states
/// no `queue`; an
/// entry at the name of start 1's check report; a status of start 1 that holds an entry, one that counts an
/// answered request, one whose record states an entry over a status that holds none or no entry over a status
/// that holds one, and one that does not
/// read; and an entry at the
/// name of start 2's endings record. A refusal prints nothing at all: a run that printed a line of another tag
/// and no `RESULT` reads as no refusal. And the second open is held to what such a first start leaves: behind a
/// first start whose record names no checkpoint, a warm second open and a cold one coded as a first
/// acquisition's read `check:3`, exit 0; the same warm open reads `check:3` behind a first start whose record
/// names a checkpoint and no seeded store, since the restart's own session states the epoch 4, which is no later
/// than the least such a held start had; and behind that first start too a cold open coded as a first
/// acquisition's, beside its own start's record of no named checkpoint, reads `check:3`, since the held start
/// counted its attempt whatever its store named.
#[test]
fn the_records_a_held_first_start_leaves_keep_the_cut_cycle_judged_and_hold_its_proof() {
    for instant in STATES {
        let name = instant.name();
        let Some(read) = cut(instant, (2, Unit::Left), |cut| {
            let dir = cut.dir();
            let put = |entry: &str, bytes: &[u8]| state::publish(dir, entry, bytes).unwrap();
            let line = |record: &Value| format!("{record}\n").into_bytes();
            let launch = cut.record(&record_name("start", 1));
            let boot = launch["boot_id"].as_str().expect("the start record's boot");
            let took = commands::took_record(1, boot);
            put(&record_name("took", 1), took.as_bytes());
            let end = end_record(&cut.base, 1, Ended::Failed);
            put(&record_name("end", 1), end.as_bytes());
            let (gated, check, status, endings) = (
                record_name("gated", 1),
                record_name("check", 1),
                record_name(STATUS, 1),
                record_name("endings", 2),
            );
            // The gated record of start 1 as its owner wrote it ahead of the open: form 2, a seeded store, no
            // checkpoint named, no first Publish, no queue and no restart's attach played.
            let ahead = cut.record(&gated);
            let stated = (&ahead["checkpoint_named"], &ahead["first_publish"]);
            assert_eq!(stated, (&json!(false), &Value::Null), "{name}");
            let seeded = ahead["seeded"].as_array().expect("the seeded names");
            assert!(
                !seeded.is_empty(),
                "{name}: the first owner seeds its store"
            );
            let stated = (&ahead["form"], &ahead["queue"], &ahead["played"]);
            let played = json!(["attachment-listing"]);
            assert_eq!(stated, (&json!(2), &Value::Null, &played), "{name}");
            let whole = line(&ahead);
            let with = |member: &str, value: Value| {
                let mut other = ahead.clone();
                other[member] = value;
                line(&other)
            };
            let published = |turn: Value| {
                let first = json!({ "cause": "cold-open", "turn_us": turn });
                with("first_publish", first)
            };
            let mut short = ahead.clone();
            short.as_object_mut().unwrap().remove("why");
            // The members that a write ahead of the open cannot state, one at a time.
            let queue = json!({ "pairs_requested": 1, "pairs": 1, "entries": 1, "commands": 1 });
            let restarted = json!(["attachment-listing", RESTART_PLAYED]);
            let unplayed = json!([]);
            let mut former = ahead.clone();
            former["form"] = json!(1);
            former.as_object_mut().unwrap().remove("queue");
            // A first start whose store named a checkpoint seeded nothing.
            let named = named(&ahead);
            // Statuses of the case's own, as an owner ahead of its open states them: with no entry of the
            // volume and no answered request, with an entry, and with an answered request. The proof's reader
            // holds a status record to the cycle's run, cycle and start, which `stated` gives each. It has no
            // rule on the phase and compares no identity, so the volume and the shard are the case's own and the
            // case waits for no record of an owner's.
            let (volume, shard) = (volume_id(), shard());
            let entry = observe::entry(volume.as_str(), shard.get(), 1, 1);
            let idle = Status::idle(shard, volume, run(1), Phase::Recovering);
            let (unserved, served, answered) = (
                idle,
                Status {
                    entry: Some(entry),
                    ..idle
                },
                Status {
                    completions: 1,
                    ..idle
                },
            );
            let stated = |status: &Status| {
                let of = (cut.base.run.as_str(), cut.base.cycle, 1);
                kept((status, false), of).unwrap().into_bytes()
            };
            // The record's own member states an entry over a status that holds none.
            let entered = String::from_utf8(stated(&unserved)).unwrap();
            assert!(entered.contains("\"entry\":false"), "{name}: {entered}");
            let entered = entered.replace("\"entry\":false", "\"entry\":true");
            // The record's own member states no entry over a status that holds one.
            let unentered = String::from_utf8(stated(&served)).unwrap();
            assert!(unentered.contains("\"entry\":true"), "{name}: {unentered}");
            let unentered = unentered.replace("\"entry\":true", "\"entry\":false");
            let blank = b"{}\n".to_vec();
            let rows: Vec<Wrong<'_>> = vec![
                (UNSERVED, status.as_str(), Some(stated(&unserved)), None),
                (
                    "no gated record of start 1",
                    gated.as_str(),
                    None,
                    Some(whole.as_slice()),
                ),
                (
                    "a gated record of start 1 under another seed",
                    gated.as_str(),
                    Some(with("seed", json!(SEED + 1))),
                    Some(whole.as_slice()),
                ),
                (
                    "a gated record of start 1 under another key count",
                    gated.as_str(),
                    Some(with("keys", json!(KEYS + 1))),
                    Some(whole.as_slice()),
                ),
                (
                    "a gated record of start 1 short of a member",
                    gated.as_str(),
                    Some(line(&short)),
                    Some(whole.as_slice()),
                ),
                (
                    "a gated record of start 1 with a first Publish and its turn",
                    gated.as_str(),
                    Some(published(json!(1))),
                    Some(whole.as_slice()),
                ),
                (
                    "a gated record of start 1 with a first Publish and no turn",
                    gated.as_str(),
                    Some(published(Value::Null)),
                    Some(whole.as_slice()),
                ),
                (
                    "a gated record of start 1 with a named checkpoint beside its seeded store",
                    gated.as_str(),
                    Some(with("checkpoint_named", json!(true))),
                    Some(whole.as_slice()),
                ),
                (
                    "a gated record of start 1 with a queue",
                    gated.as_str(),
                    Some(with("queue", queue)),
                    Some(whole.as_slice()),
                ),
                (
                    "a gated record of start 1 that played a restart's attach",
                    gated.as_str(),
                    Some(with("played", restarted)),
                    Some(whole.as_slice()),
                ),
                (
                    "a gated record of start 1 that played nothing",
                    gated.as_str(),
                    Some(with("played", unplayed)),
                    Some(whole.as_slice()),
                ),
                (
                    "a gated record of start 1 of form 1, which states no queue",
                    gated.as_str(),
                    Some(line(&former)),
                    Some(whole.as_slice()),
                ),
                (
                    "a check report of start 1",
                    check.as_str(),
                    Some(blank.clone()),
                    None,
                ),
                (
                    "a status of start 1 with an entry",
                    status.as_str(),
                    Some(stated(&served)),
                    None,
                ),
                (
                    "a status of start 1 that counts an answered request",
                    status.as_str(),
                    Some(stated(&answered)),
                    None,
                ),
                (
                    "a status of start 1 whose record states an entry over a status with none",
                    status.as_str(),
                    Some(entered.into_bytes()),
                    None,
                ),
                (
                    "a status of start 1 whose record states no entry over a status with one",
                    status.as_str(),
                    Some(unentered.into_bytes()),
                    None,
                ),
                (
                    "a status of start 1 that does not read",
                    status.as_str(),
                    Some(blank.clone()),
                    None,
                ),
                (
                    "an endings record of start 2",
                    endings.as_str(),
                    Some(blank),
                    None,
                ),
            ];
            let mut read = vec![("ahead of the rows", cut.checked().read())];
            for (what, entry, planted, restored) in rows {
                match planted {
                    Some(bytes) => put(entry, &bytes),
                    None => std::fs::remove_file(dir.join(entry)).unwrap(),
                }
                read.push((what, cut.checked().read()));
                match restored {
                    Some(bytes) => put(entry, bytes),
                    None => std::fs::remove_file(dir.join(entry)).unwrap(),
                }
                read.push(("restored", cut.checked().read()));
            }
            // The second open as other records would state it, over the same records of the first start: a
            // warm open, as a start whose store named a checkpoint leaves it, and a cold one with the code of
            // a first acquisition. The restart's own session states generation 1 and the epoch 4, which is no
            // later than the least a held start had behind a named checkpoint, so each row reads rule 3's code.
            let (opened, started) = (record_name("open", 2), record_name("gated", 2));
            let (cold, second) = (cut.record(&opened), cut.record(&started));
            let (warm, loaded) = warmed(&cold, &second);
            let mut fresh = cold.clone();
            fresh["reason_code"] = json!(OPENED_FRESH);
            put(&opened, &line(&warm));
            put(&started, &line(&loaded));
            read.push((WARM, cut.checked().read()));
            put(&gated, &line(&named));
            read.push((WARM_NAMED, cut.checked().read()));
            put(&gated, &whole);
            put(&opened, &line(&fresh));
            put(&started, &line(&second));
            read.push((FRESH, cut.checked().read()));
            put(&gated, &line(&named));
            read.push((FRESH_NAMED, cut.checked().read()));
            put(&gated, &whole);
            put(&opened, &line(&cold));
            read.push(("restored", cut.checked().read()));
            read
        }) else {
            return;
        };
        for (at, (what, read)) in read.into_iter().enumerate() {
            let expected = match what {
                "ahead of the rows" | "restored" | UNSERVED => passed(),
                WARM | WARM_NAMED | FRESH | FRESH_NAMED => failed("check:3"),
                _ => REFUSED,
            };
            assert_eq!(read, expected, "{name}: row {at}: {what}");
        }
    }
}

/// The verdict and the code of the one `RESULT` line among the lines that the cell's check printed, or `None`
/// where it printed none.
fn resulted(out: &[u8]) -> Option<(bool, String)> {
    let text = std::str::from_utf8(out).unwrap();
    let mut results = text.lines().filter_map(|line| line.strip_prefix("RESULT "));
    let result: Value = serde_json::from_str(results.next()?).unwrap();
    assert!(results.next().is_none(), "one RESULT line at most: {text}");
    let (ok, reason) = verdict(&result);
    Some((ok, reason.to_owned()))
}

/// What a case hands the cell's check as its own invocation saw the host.
fn hostless() -> Seen {
    Seen {
        boot: None,
        host_time: false,
    }
}

/// The proof reads start 1's gated record once. The record stands under another seed with no first Publish,
/// which alone gives no proof, and behind the proof's read it is replaced by one of the check's seed that
/// states a first Publish, which alone gives none either. The check keeps its refusal, exit 2 with no line:
/// read twice, once for the first Publish and once for the pattern, the two would pass as one record.
#[test]
fn a_gated_record_replaced_behind_the_proof_s_read_gives_no_proof() {
    for instant in STATES {
        let name = instant.name();
        let (exit, out, ran) = cut_direct(instant, (2, Unit::Left), |cut| {
            let (dir, exercise) = (cut.dir(), cut.exercise());
            let line = |record: &Value| format!("{record}\n").into_bytes();
            let gated = record_name("gated", 1);
            let ahead = cut.record(&gated);
            let (mut other, mut published) = (ahead.clone(), ahead.clone());
            other["seed"] = json!(SEED + 1);
            published["first_publish"] = json!({ "cause": "cold-open", "turn_us": 1 });
            state::publish(dir, &gated, &line(&other)).unwrap();
            let ran = Rc::new(std::cell::Cell::new(0));
            let (count, place, entry) = (Rc::clone(&ran), dir.to_path_buf(), gated.clone());
            let behind = line(&published);
            GATED_READ.set(Some(Box::new(move || {
                count.set(count.get() + 1);
                state::publish(&place, &entry, &behind).unwrap();
            })));
            let proving = |exercise: &Exercise, last: u64, open: &Opening| {
                held_ahead(instant, exercise, last, open)
            };
            let mut out = Vec::new();
            let seams = (commands::answering, commands::remote);
            let proving = Seam::proving(&proving);
            let seen = hostless();
            let exit = commands::checked(&exercise, &seen, seams, &mut clock_us, &mut out, proving);
            assert!(GATED_READ.take().is_none(), "{name}: the hook was taken");
            (exit, out, ran.get())
        });
        assert_eq!(ran, 1, "{name}: the hook ran behind the proof's one read");
        assert_eq!((exit, out.as_slice()), (2, &[][..]), "{name}");
    }
}

/// The rule on the second open takes the checkpoint note from the proof's own read of start 1's gated record.
/// Behind the proof's answer the record is taken away, or stands again with a named checkpoint and no seeded
/// store, and the second open is a warm one beside its own start's record of a named checkpoint, under the
/// epoch 6, which a restart behind a named checkpoint can have, over an owner of the case's own that answers a
/// miss of every key under that session. Each reads `check:3`, exit 0: read again behind the proof, the record
/// would name a checkpoint or stand nowhere, and the warm open would pass.
#[test]
fn the_note_of_the_proof_s_read_rules_the_second_open() {
    const TAKEN: &str = "the record taken away";
    const NAMED: &str = "the record with a named checkpoint";
    for instant in STATES {
        let name = instant.name();
        let read = cut_direct(instant, (2, Unit::Left), |cut| {
            let (dir, exercise) = (cut.dir(), cut.exercise());
            let put = |entry: &str, bytes: &[u8]| state::publish(dir, entry, bytes).unwrap();
            let line = |record: &Value| format!("{record}\n").into_bytes();
            let (gated, opened, started) = (
                record_name("gated", 1),
                record_name("open", 2),
                record_name("gated", 2),
            );
            let ahead = cut.record(&gated);
            let named = named(&ahead);
            // A warm second open, as a start whose store named a checkpoint leaves it, under a later epoch
            // than a held start behind a named checkpoint had at the least.
            let later = (1 << 32) | 6;
            let (warm, loaded) = warmed(&cut.record(&opened), &cut.record(&started));
            put(&opened, &line(&sessioned(&warm, later)));
            put(&started, &line(&loaded));
            let rows = [(TAKEN, None), (NAMED, Some(line(&named)))];
            let mut read = Vec::new();
            for (what, behind) in rows {
                let asked = std::cell::Cell::new(None);
                let swapped = |exercise: &Exercise, last: u64, open: &Opening| {
                    let proven = held_ahead(instant, exercise, last, open);
                    asked.set(Some(proven));
                    match &behind {
                        Some(bytes) => put(&gated, bytes),
                        None => std::fs::remove_file(dir.join(&gated)).unwrap(),
                    }
                    proven
                };
                let mut out = Vec::new();
                let answers = |_: &Exercise, _: &Acts, _: &Opening| Ok(Missing(later));
                let seams = (commands::answering, answers);
                let proving = Seam::proving(&swapped);
                let seen = hostless();
                let exit =
                    commands::checked(&exercise, &seen, seams, &mut clock_us, &mut out, proving);
                put(&gated, &line(&ahead));
                read.push((what, asked.get(), exit, resulted(&out)));
            }
            read
        });
        // Each row was asked the proof, which stated a seeded store with no named checkpoint, and each reads
        // rule 3's code.
        let rule = Some((false, "check:3".to_owned()));
        let stated = Some(Some((false, true)));
        let expected = [(TAKEN, stated, 0, rule.clone()), (NAMED, stated, 0, rule)];
        assert_eq!(read, expected, "{name}");
    }
}

/// An owner of the case's own that answers every request with a miss under one session.
struct Missing(u64);

impl Call for Missing {
    fn call(&mut self, _: Request) -> Result<Reply, String> {
        Ok(Reply {
            session: self.0,
            replied: Replied::Miss,
        })
    }
}

/// The held start counted its attempt, so no later open of its generation has the first attempt's epoch, 2.
/// A second open whose record states generation 1 with that epoch, over an owner that answers a miss of every
/// key under that session, reads `check:3`, exit 0: behind a first start whose record names no checkpoint, and
/// behind one whose record names one. The same owner under the session that the restart's own open record
/// states passes.
#[test]
fn a_second_open_under_the_first_attempt_s_epoch_reads_check_3() {
    const OWN: &str = "the restart's own session";
    const FIRST: &str = "the first epoch behind no named checkpoint";
    const FIRST_NAMED: &str = "the first epoch behind a named checkpoint";
    for instant in STATES {
        let name = instant.name();
        let read = cut_direct(instant, (2, Unit::Left), |cut| {
            let (dir, exercise) = (cut.dir(), cut.exercise());
            let put = |entry: &str, bytes: &[u8]| state::publish(dir, entry, bytes).unwrap();
            let line = |record: &Value| format!("{record}\n").into_bytes();
            let (gated, opened) = (record_name("gated", 1), record_name("open", 2));
            let ahead = cut.record(&gated);
            let named = named(&ahead);
            let cold = cut.record(&opened);
            let own = cold["session"].as_u64().expect("the second open's session");
            let generation = (own >> 32, cold["generation"].as_u64());
            assert_eq!(generation, (1, Some(1)), "{name}: the cycle's generation");
            let first = (1 << 32) | 2;
            assert!(
                own > first,
                "{name}: the restart's own epoch is a later one"
            );
            let mut reused = cold.clone();
            reused["session"] = json!(first);
            let rows = [
                (OWN, &cold, &ahead, own),
                (FIRST, &reused, &ahead, first),
                (FIRST_NAMED, &reused, &named, first),
            ];
            let mut read = Vec::new();
            for (what, open, start, session) in rows {
                put(&opened, &line(open));
                put(&gated, &line(start));
                let proving = |exercise: &Exercise, last: u64, open: &Opening| {
                    held_ahead(instant, exercise, last, open)
                };
                let answers = |_: &Exercise, _: &Acts, _: &Opening| Ok(Missing(session));
                let mut out = Vec::new();
                let seams = (commands::answering, answers);
                let proving = Seam::proving(&proving);
                let seen = hostless();
                let exit =
                    commands::checked(&exercise, &seen, seams, &mut clock_us, &mut out, proving);
                read.push((what, exit, resulted(&out)));
            }
            put(&opened, &line(&cold));
            put(&gated, &line(&ahead));
            read
        });
        let rule = Some((false, "check:3".to_owned()));
        let expected = [
            (OWN, 0, Some((true, "opened cold".to_owned()))),
            (FIRST, 0, rule.clone()),
            (FIRST_NAMED, 0, rule),
        ];
        assert_eq!(read, expected, "{name}");
    }
}

/// The gated record of a first start whose store named a checkpoint, made from the record `ahead` of a first
/// start that seeded its store: such a start seeded nothing.
fn named(ahead: &Value) -> Value {
    let mut named = ahead.clone();
    named["checkpoint_named"] = json!(true);
    named["seeded"] = json!([]);
    named
}

/// A warm second open and its start's gated record, as a start whose store named a checkpoint leaves them, made
/// from the open record `cold` and the gated record `second` of a second start that opened cold.
fn warmed(cold: &Value, second: &Value) -> (Value, Value) {
    let (mut warm, mut loaded) = (cold.clone(), second.clone());
    warm["open"] = json!("warm");
    warm["reason_code"] = json!(OPENED_WARM);
    if warm.get("warm_reads_peak").is_some() {
        warm["warm_reads_peak"] = json!(1);
    }
    loaded["checkpoint_named"] = json!(true);
    loaded["first_publish"]["cause"] = json!("time-ceiling");
    (warm, loaded)
}

/// The open record `open` under `session`, with the generation that the session states.
fn sessioned(open: &Value, session: u64) -> Value {
    let mut open = open.clone();
    open["session"] = json!(session);
    open["generation"] = json!(session >> 32);
    open
}

/// What the proof read of the first start's store rules more sessions out. Behind a named checkpoint the held
/// start had the second attempt's epoch at the least, 4, so a second open under that epoch reads `check:3`,
/// exit 0; under the epoch behind it, 6, a warm second open passes, as a restart that loads the checkpoint
/// gives it, and an open coded as a first acquisition's still reads `check:3`. Behind a store that the first
/// start seeded, which stands at generation 1, a second open of generation 2 reads `check:3`. Each owner
/// answers a miss of every key under the session that its open record states.
#[test]
fn a_second_open_under_a_session_that_the_first_start_s_store_rules_out_reads_check_3() {
    const NEXT: &str = "the second attempt's epoch behind a named checkpoint";
    const LATER: &str = "a later epoch behind a named checkpoint, opened warm";
    const FRESH_LATER: &str =
        "a later epoch behind a named checkpoint, coded as a first acquisition's";
    const MOVED: &str = "generation 2 behind a seeded store";
    for instant in STATES {
        let name = instant.name();
        let read = cut_direct(instant, (2, Unit::Left), |cut| {
            let (dir, exercise) = (cut.dir(), cut.exercise());
            let put = |entry: &str, bytes: &[u8]| state::publish(dir, entry, bytes).unwrap();
            let line = |record: &Value| format!("{record}\n").into_bytes();
            let (gated, opened, started) = (
                record_name("gated", 1),
                record_name("open", 2),
                record_name("gated", 2),
            );
            let ahead = cut.record(&gated);
            let named = named(&ahead);
            let (cold, second) = (cut.record(&opened), cut.record(&started));
            let own = cold["session"].as_u64().expect("the second open's session");
            assert_eq!(own, (1 << 32) | 4, "{name}: the restart's own session");
            let (warm, loaded) = warmed(&cold, &second);
            let mut fresh = cold.clone();
            fresh["reason_code"] = json!(OPENED_FRESH);
            let (later, moved) = ((1 << 32) | 6, (2 << 32) | 4);
            let rows = [
                (NEXT, cold.clone(), &named, &second, own),
                (LATER, sessioned(&warm, later), &named, &loaded, later),
                (
                    FRESH_LATER,
                    sessioned(&fresh, later),
                    &named,
                    &second,
                    later,
                ),
                (MOVED, sessioned(&cold, moved), &ahead, &second, moved),
            ];
            let mut read = Vec::new();
            for (what, open, start, restart, session) in rows {
                put(&opened, &line(&open));
                put(&gated, &line(start));
                put(&started, &line(restart));
                let proving = |exercise: &Exercise, last: u64, open: &Opening| {
                    held_ahead(instant, exercise, last, open)
                };
                let answers = |_: &Exercise, _: &Acts, _: &Opening| Ok(Missing(session));
                let mut out = Vec::new();
                let seams = (commands::answering, answers);
                let proving = Seam::proving(&proving);
                let seen = hostless();
                let exit =
                    commands::checked(&exercise, &seen, seams, &mut clock_us, &mut out, proving);
                read.push((what, exit, resulted(&out)));
            }
            put(&opened, &line(&cold));
            put(&gated, &line(&ahead));
            put(&started, &line(&second));
            read
        });
        let rule = Some((false, "check:3".to_owned()));
        let expected = [
            (NEXT, 0, rule.clone()),
            (LATER, 0, Some((true, OPENED_WARM.to_owned()))),
            (FRESH_LATER, 0, rule.clone()),
            (MOVED, 0, rule),
        ];
        assert_eq!(read, expected, "{name}");
    }
}

/// The lookups of the instant's word that the gated check's one read of it makes.
const ONCE: u32 = 1;

/// The command hands the cell's check the instant that the gated check read, and reads the instant's word no
/// second time for it. The words give the cycle's state at the lookups of that one read and the other state of
/// the first start at every lookup behind them. The cycle is judged, `ok` true, and the word was looked up
/// no more often: a wiring that read the word again for the cell's check would ask the proof under the other
/// state, which the cycle's records do not prove, and exit 2.
#[test]
fn the_command_hands_the_cell_s_check_the_instant_it_read_once() {
    for instant in STATES {
        let name = instant.name();
        let other = STATES.into_iter().find(|state| *state != instant).unwrap();
        let Some((printed, lookups)) = cut(instant, (2, Unit::Left), |cut| {
            let (words, word) = (cut.words(), Reader::name("INSTANT"));
            let asked = std::cell::Cell::new(0);
            let var = |name: &str| {
                if name != word {
                    return words.get(name).map(OsString::from);
                }
                asked.set(asked.get() + 1);
                let state = if asked.get() <= ONCE { instant } else { other };
                Some(OsString::from(state.name()))
            };
            (cut.check_with(&var), asked.get())
        }) else {
            return;
        };
        assert_eq!(printed.read(), passed(), "{name}: {printed:?}");
        assert_eq!(lookups, ONCE, "{name}: the lookups of the instant's word");
    }
}
