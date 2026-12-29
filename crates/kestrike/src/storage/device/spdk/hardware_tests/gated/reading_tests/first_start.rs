//! A cycle of the exercise `power-interruption` that was cut inside its first start, through the gated check's
//! command: the held first start, the second start and its reading as the reading's cases run them over the
//! simulated disk, and the composition the command runs, `check_under` over the cell's check with that
//! check's own record reads. The cell's commands refuse a caller outside the host's PID namespace, so each
//! case runs there alone.

use std::collections::HashMap;

use super::super::super::cell::channel::{Call, Replied};
use super::super::super::cell::commands::{self, Var, readied};
use super::super::super::cell::exercise::Exercise;
use super::super::super::cell::inputs::Reader;
use super::super::super::cell::ledger::{Book, LEDGER};
use super::super::super::cell::measure::clock_us;
use super::super::super::cell::ops::{Op, Request};
use super::super::super::cell::pattern::{Act, Pattern as Acts};
use super::super::super::cell::rules::Opening;
use super::super::check::check_under;
use super::super::commands_tests::{KEYS, SPAN};
use super::super::hold::PENDING;
use super::super::owner_tests::SEED;
use super::super::replace_tests::{Cell, opening_of};
use super::*;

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
}

/// What one run of the check's command gave: its exit, its one `RESULT` object and the tags of its lines.
#[derive(Debug)]
struct Printed {
    exit: i32,
    result: Option<Value>,
    tags: Vec<String>,
}

impl Printed {
    /// The exit with the verdict and the code of the `RESULT` line, where one was printed.
    fn read(&self) -> (i32, Option<(bool, String)>) {
        let stated = |result: &Value| {
            let (ok, reason) = verdict(result);
            (ok, reason.to_owned())
        };
        (self.exit, self.result.as_ref().map(stated))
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

    /// The gated check's command under `words`, as `check_command` composes it: the cell's two seams, each
    /// behind one note of the directory the cell's check holds, the step's own connection, and the instant
    /// the witness carries.
    fn check(&self, words: &HashMap<String, String>) -> Printed {
        let var = |name: &str| words.get(name).map(OsString::from);
        let caller = (own_euid(), (0, &self.host));
        let cell = |var: Var<'_>, printed: &mut Vec<u8>, seen: &Witness| {
            let answers = |dir: &Path| {
                seen.note(dir);
                commands::answering(dir)
            };
            let calls = |exercise: &Exercise, pattern: &Acts, opening: &Opening| {
                seen.note(&exercise.base.state);
                commands::remote(exercise, pattern, opening)
            };
            let (seams, step) = ((answers, calls), commands::remote);
            let instant = seen.instant;
            super::super::covered::checked(
                var,
                caller,
                seams,
                step,
                instant,
                &mut clock_us,
                printed,
            )
        };
        let mut out = Vec::new();
        let exit = check_under(&var, own_euid(), cell, &mut out);
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<(&str, &str)> = (text.lines())
            .filter_map(|line| line.split_once(' '))
            .collect();
        let mut results = (lines.iter())
            .filter(|(tag, _)| *tag == "RESULT")
            .map(|(_, result)| serde_json::from_str::<Value>(result).unwrap());
        let result = results.next();
        assert!(results.next().is_none(), "one RESULT line at most: {text}");
        Printed {
            exit,
            result,
            tags: lines.iter().map(|(tag, _)| (*tag).to_owned()).collect(),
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

/// `cut` runs one cycle over the simulated disk up to the open of its last start, and `commands` beside the
/// owner that start serves: the first start held at `instant`, the park's state restored, the start `reader`
/// with its records and, at start 2, its reading of `unit`, and that start's tenure. A reader of 3 stands
/// behind a start 2 that left its start record alone, as a start refused at its bind does. `None` where the
/// commands cannot run.
fn cut<T: Send>(
    instant: Instant,
    (reader, unit): (u64, Unit),
    commands: impl FnOnce(&Cut) -> T + Send,
) -> Option<T> {
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the commands need the host's PID namespace");
        return None;
    }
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
        let node = prebind(&host, &medium, Fault::None);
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
    Some(done)
}

/// One part of the proof made wrong: what is wrong, the entry, the bytes planted at it, or none where it is
/// taken away, and the bytes put back behind the check, or none where no entry stood.
type Wrong<'w> = (&'static str, &'w str, Option<Vec<u8>>, Option<&'w [u8]>);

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
        assert_eq!(named["checkpoint_named"], json!(false), "{name}");
        named["checkpoint_named"] = json!(true);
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
/// writes record of another cycle; a start record at the writer's ordinal that is not the one the header
/// states; no tenure record of the writer; a trip record of another tenure and, where the state admits a
/// second range, one for another hold than the record's last line; the mark of a pending publish, at its name
/// and moved aside; and an entry at the name of start 1's open, ready or endings record. Each keeps the
/// refusal, exit 2 with no line.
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
            let mut rows: Vec<Wrong<'_>> = vec![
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
            read
        }) else {
            return;
        };
        for (at, (what, read)) in read.into_iter().enumerate() {
            let expected = match what {
                "ahead of the rows" | "restored" => passed(),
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
            let replay = reading::record(dir, &start(3), u64::MAX);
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
