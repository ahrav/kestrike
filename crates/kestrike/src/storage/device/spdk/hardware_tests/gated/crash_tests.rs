use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant as Reading};

use serde_json::{Value, json};

use super::super::cell::channel::{Call, Replied, Reply, SOCKET};
use super::super::cell::commands::{self, Seen, last_open, own_euid, readied, taken};
use super::super::cell::exercise::{
    Ended, Exercise, end_record, record_name, start_record, tenure_record,
};
use super::super::cell::inputs::Base;
use super::super::cell::ledger::{Book, Header, Ledger, Line};
use super::super::cell::measure::{Stopped, clock_us, marked};
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::Opened;
use super::super::cell::pattern::Pattern as Acts;
use super::super::cell::rules::{Arm, Event, Opening};
use super::super::cell::sim::{CYCLE, RUN, Sim};
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::super::cell::units::{Live, Units};
use super::commands::counted;
use super::commands_tests::{FIRST_BOOT, Raised, SECOND_BOOT, SPAN, based, rebooted, unhooked};
use super::crash::{
    Interrupted, Reused, Signals, Stream, Timing, checking, filled, filling, kill_run, kill_words,
    loss_run, misses, reusing, ruled, settled, unreached, void,
};
use super::instants::{
    Armed, Given, Instant, Lost, Record, Stop, Watch, line, recorded, refilled, watching,
};
use super::owner::{SERVICING, Tenured};
use super::owner_tests::{Doubled, Run, SEED, rig, shape, tenured_by};
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::storage::device::sim::{SimControl, Stage};
use crate::storage::owner_fixture::TestPlatform;

const KEYS: u64 = 8;
const WORKLOAD: &[u8] = include_bytes!("../cell/fixtures/workload.json");
const FIXTURE: &str = "src/storage/device/spdk/hardware_tests/cell/fixtures/workload.json";

/// One cycle over a simulated device: the state directory of its tenures, the exercise its commands read, and
/// the pattern that exercise's workload gives.
struct Cycle {
    setup: Setup,
    exercise: Exercise,
    acts: Acts,
}

impl Cycle {
    fn new() -> Self {
        let setup = owner_setup();
        let exercise = Exercise {
            base: based(&setup.state),
            workload: Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE),
            seed: SEED,
            keys: KEYS,
            event: Event::Plain,
            arm: Arm::Event,
            peer: None,
        };
        let (acts, _) = exercise.loaded().unwrap();
        let serial = crate::bind::mappings_tests::sample(None)
            .nvme
            .unwrap()
            .serial;
        let identity = super::super::cell::record::identity(&exercise.base, &serial, "nvme1n1");
        let name = super::super::cell::record::IDENTITY;
        state::publish(&setup.state, name, identity.as_bytes()).unwrap();
        Self {
            setup,
            exercise,
            acts,
        }
    }

    fn dir(&self) -> &Path {
        &self.setup.state
    }

    fn base(&self) -> &Base {
        &self.exercise.base
    }

    /// The records a gated start and its owner's command write around the tenure of `ordinal`: the start, tenure
    /// and ready records, and the armed record of a start that was given an instant.
    fn started(&self, ordinal: u64, given: &Given) {
        let (base, dir) = (self.base(), self.dir());
        let start = start_record(base, ordinal, FIRST_BOOT, (1_000_000, None, None), true);
        state::publish(dir, &record_name("start", ordinal), start.as_bytes()).unwrap();
        let tenure = tenure_record(base, ordinal);
        state::publish(dir, &record_name("tenure", ordinal), tenure.as_bytes()).unwrap();
        readied(base, ordinal, &sha256_of(WORKLOAD)).unwrap();
        if given.instant.is_some() {
            assert_eq!(super::commands::armed(&self.exercise, given), 0);
        }
    }

    fn ledger(&self) -> Ledger {
        let held = Book::open(self.dir(), &self.exercise.header()).unwrap();
        held.expect("the cycle's ledger").0
    }

    fn record(&self, ordinal: u64) -> Option<Record> {
        Record::read(self.dir(), self.base(), ordinal).unwrap()
    }

    fn report(&self, ordinal: u64) -> Value {
        report_of(self.dir(), ordinal)
    }

    /// The end record that the owner's command writes behind a tenure of `ordinal` that stopped clean.
    fn ended(&self, ordinal: u64) {
        let end = end_record(self.base(), ordinal, Ended::Clean);
        state::publish(self.dir(), &record_name("end", ordinal), end.as_bytes()).unwrap();
    }
}

/// How a raised flag ends a simulated owner's tenure.
#[derive(Clone, Copy)]
enum End {
    /// As a kill of the owner's process: no device command executes from the owner's next service on, and the
    /// tenure's `stop` is raised.
    Kill,
    /// As the loss of the owner's device: the owner's next service sets the tenure's driver gone, and the serving
    /// loop ends by itself.
    Loss,
}

/// `ending` arms the end of a simulated owner: once `raised` is raised, the owner's next service ends the tenure
/// as `end` says.
fn ending(rig: &mut Sim<'_>, end: End, raised: Arc<AtomicBool>, stop: Arc<AtomicBool>) {
    let attached = Rc::new(RefCell::new(None::<SimControl>));
    let watched = Rc::clone(&attached);
    rig.watch = Some(Box::new(move |control| {
        *watched.borrow_mut() = control.cloned();
    }));
    let servicing = move || {
        if !raised.load(Ordering::Acquire) {
            return;
        }
        let attached = attached.borrow();
        let control = attached.as_ref();
        match end {
            End::Loss => {
                if let Some(control) = control {
                    control.set_gone();
                }
            }
            End::Kill => {
                if let Some(control) = control {
                    for token in control.ready(Stage::Execute) {
                        control.hold(token);
                    }
                }
                stop.store(true, Ordering::Release);
            }
        }
    };
    SERVICING.with(|hook| *hook.borrow_mut() = Some(Box::new(servicing)));
}

/// `tenure` runs the tenure of start `ordinal` on the calling thread under the watch of `given`'s instant, while
/// `commands` runs on a thread of its own once the open record stands. A park or a raised `kill` ends the tenure
/// as a kill does; the end of `commands` asks for its stop. It returns the tenure, what `commands` returned and
/// how often the owner parked.
fn tenure<T: Send>(
    cycle: &Cycle,
    rigs: (&mut Sim<'_>, &mut Doubled),
    start: (u64, &Given),
    commands: impl FnOnce(&AtomicBool) -> T + Send,
) -> (Tenured, T, u32) {
    tenure_to(cycle, rigs, start, End::Kill, commands)
}

/// `tenure_to` runs a tenure as [`tenure`] does, and the flag that `commands` is handed ends it as `end` says.
fn tenure_to<T: Send>(
    cycle: &Cycle,
    (rig, doubled): (&mut Sim<'_>, &mut Doubled),
    (ordinal, given): (u64, &Given),
    end: End,
    commands: impl FnOnce(&AtomicBool) -> T + Send,
) -> (Tenured, T, u32) {
    cycle.started(ordinal, given);
    let (kill, stop) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    ending(rig, end, Arc::clone(&kill), Arc::clone(&stop));
    let (parks, unkilled) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
    let (parked, expired) = (Rc::clone(&parks), Rc::clone(&unkilled));
    let (killing, raised) = (Arc::clone(&kill), Arc::clone(&stop));
    // The park blocks the owner's thread until `kill` is raised or `SPAN` expires.
    let park = Box::new(move || {
        parked.set(parked.get() + 1);
        let begun = Reading::now();
        while !killing.load(Ordering::Acquire) && begun.elapsed() < SPAN {
            std::thread::sleep(Duration::from_millis(1));
        }
        expired.set(!killing.swap(true, Ordering::AcqRel));
        raised.store(true, Ordering::Release);
    });
    let of = (ordinal, KEYS);
    let watch = Watch::of(cycle.dir(), cycle.base(), of, given.instant, park).unwrap();
    let watching = watching(watch);
    let refills = given.refills(&cycle.acts).unwrap();
    let requested = AtomicBool::new(false);
    let open = cycle.dir().join(record_name("open", ordinal));
    let (tenured, done) = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let _requested = Raised(&requested);
            let begun = Reading::now();
            while !open.exists() && begun.elapsed() < SPAN {
                std::thread::sleep(Duration::from_millis(1));
            }
            commands(&kill)
        });
        let run = Run {
            pattern: counted(&cycle.acts).refilling(refills).unwrap(),
            keys: KEYS,
            stop: Some(&stop),
            requested: Some(&requested),
            stops_at_open: false,
            patience_us: if ordinal == 1 { 200_000 } else { 10_000_000 },
            ..Run::of(ordinal)
        };
        let tenured = tenured_by(rig, doubled, &cycle.setup, run);
        (tenured, client.join().unwrap())
    });
    drop(watching);
    unhooked();
    assert!(
        !unkilled.get(),
        "the owner's hold ended at its bound: `commands` raised no kill behind it"
    );
    (tenured, done, parks.get())
}

fn fill(exercise: &Exercise, given: &Given) -> (i32, String) {
    let mut out = Vec::new();
    let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
    let exit = filling(exercise, given, commands::remote, timing, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

/// `Relayed::flush` signals the fill's driver through `seen` when `text` starts with `\nHELD ` and ends with `last`.
struct Relayed<'s> {
    text: Vec<u8>,
    last: String,
    seen: &'s AtomicBool,
}

impl<'s> Relayed<'s> {
    fn of(instant: Instant, seen: &'s AtomicBool) -> Self {
        Self {
            text: Vec::new(),
            last: format!("\nINSTANT {}\n", instant.word()),
            seen,
        }
    }
}

impl std::io::Write for Relayed<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.text.starts_with(b"\nHELD ") && self.text.ends_with(self.last.as_bytes()) {
            self.seen.store(true, Ordering::Release);
        }
        Ok(())
    }
}

/// `driven` waits for a matching flush, fill completion, or expiry of `SPAN` before setting `kill`.
fn driven(exercise: &Exercise, given: &Given, kill: &AtomicBool) -> ((i32, String), bool) {
    let instant = given.instant.expect("a fill at an instant");
    let (seen, returned) = (AtomicBool::new(false), AtomicBool::new(false));
    let mut out = Relayed::of(instant, &seen);
    let (exit, live) = std::thread::scope(|threads| {
        let fill = threads.spawn(|| {
            let _returned = Raised(&returned);
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            filling(exercise, given, commands::remote, timing, &mut out)
        });
        let begun = Reading::now();
        let waits = || !(seen.load(Ordering::Acquire) || returned.load(Ordering::Acquire));
        while waits() && begun.elapsed() < SPAN {
            std::thread::sleep(Duration::from_millis(1));
        }
        let live = seen.load(Ordering::Acquire) && !returned.load(Ordering::Acquire);
        kill.store(true, Ordering::Release);
        (fill.join().unwrap(), live)
    });
    ((exit, String::from_utf8(out.text).unwrap()), live)
}

fn check(exercise: &Exercise) -> (i32, String) {
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let mut out = Vec::new();
    let seams = (commands::answering, commands::remote);
    let exercise = exercise.clone();
    let exit = checking(exercise, own_euid(), &seen, seams, &mut clock_us, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

/// The object of the line `out` holds under `tag`.
fn tagged(out: &str, tag: &str) -> Option<Value> {
    let line = (out.lines()).find_map(|line| line.strip_prefix(tag)?.strip_prefix(' '))?;
    serde_json::from_str(line).ok()
}

/// The check report `cell-check.<ordinal>` of the state directory `dir`.
fn report_of(dir: &Path, ordinal: u64) -> Value {
    let text = state::read(dir, &record_name("check", ordinal)).unwrap();
    serde_json::from_str(text.expect("the check report").trim_end()).unwrap()
}

#[test]
fn a_fill_at_each_held_instant_relays_the_hold_and_the_reuse_behind_the_kill_covers_its_ranges() {
    let cases = [
        (Instant::PayloadWrite, None),
        (Instant::SuffixWrite, None),
        (Instant::PayloadWrite, Some(false)),
        (Instant::PayloadWrite, Some(true)),
    ];
    for (instant, planted) in cases {
        let far = planted.is_some();
        let word = instant.word();
        let given = Given {
            instant: Some(instant),
            ..Given::default()
        };
        let cycle = Cycle::new();
        let exercise = &cycle.exercise;
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (first, ((exit, out), live), parks) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
                driven(exercise, &given, kill)
            });
        assert!(matches!(first.stopped, Stopped::Unproven(_)), "{first:?}");
        assert!(
            live,
            "{word}: the INSTANT line stands while the owner is held and the fill waits: {out}"
        );
        assert_eq!((exit, parks), (0, 1), "{word}: {out}");
        let lines: Vec<&str> = out.lines().filter(|line| !line.is_empty()).collect();
        let record = cycle.record(1).expect("the owner's record");
        assert_eq!(
            lines,
            [
                format!("HELD {}", line(&record).trim_end()),
                format!("INSTANT {word}")
            ],
            "{word}: the record, then the instant on a line of its own"
        );
        assert_eq!(record.instant, word);
        let written = cycle.ledger();
        assert_eq!(
            written.lines.len() as u64,
            record.acked,
            "{word}: the act in flight has no row"
        );
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        let mut named = record.clone();
        if let Some(alone) = planted {
            // A range no slot of the device can cover: the reuse then tries every key and ends uncovered. Beside
            // the record's own range it is one of two; alone it stands in that range's place, so the count of
            // covered ranges is 0 where the reuse refilled the same keys.
            if alone {
                named.ranges.clear();
            }
            named.ranges.push([1 << 28, (1 << 28) + 4096]);
            let name = record_name("instant", 1);
            state::publish(cycle.dir(), &name, line(&named).as_bytes()).unwrap();
        }
        let (second, (reused, (checked, out)), parks) =
            tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
                let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
                (reused, check(exercise))
            });
        assert_eq!(
            (second.open, &second.stopped, parks),
            (Opened::Warm, &Stopped::Clean, 0),
            "{word}: a start behind an earlier one arms no hold: {second:?}"
        );
        let armed = Armed::read(cycle.dir(), cycle.base(), 2).unwrap().unwrap();
        assert_eq!(armed.instant, instant);
        let ranges = named.ranges.len() as u64;
        let covered = match planted {
            Some(true) => 0,
            _ => record.ranges.len() as u64,
        };
        let tally: Reused = recorded(cycle.dir(), "reuse", 2, cycle.base())
            .unwrap()
            .unwrap();
        assert_eq!(reused, i32::from(far), "{word}: {tally:?}");
        assert_eq!(
            (tally.earlier, tally.ranges, tally.covered),
            (Some(1), ranges, covered)
        );
        let keys = filled(&written).len() as u64;
        match far {
            true => assert_eq!(tally.read, keys, "each key is tried once"),
            false => assert!((1..=keys).contains(&tally.read), "{tally:?}"),
        }
        assert_eq!(tally.exact + tally.missed.len() as u64, tally.read);
        assert!(tally.other.is_empty(), "{tally:?}");
        let rows = cycle.ledger().lines.len() as u64;
        assert_eq!(
            rows,
            record.acked + tally.exact,
            "a row for each acknowledged refill"
        );
        let report = cycle.report(2);
        assert_eq!(
            (&report["ranges"], &report["covered"]),
            (&json!(ranges), &json!(covered))
        );
        assert_eq!(
            (&report["interrupted"], &report["instant"]),
            (&json!(1), &json!(word))
        );
        assert_eq!(report["missed_noted"], report["missed_fills"], "{report}");
        assert_eq!(report["owed"], json!(record.owed));
        if far {
            assert_eq!(
                (checked, out.as_str()),
                (1, ""),
                "an uncovered range is no result"
            );
            let why = report["no_result"].as_str().unwrap();
            let uncovered = format!("covers {covered} of the {ranges} ranges");
            assert!(why.contains(&uncovered), "{why}");
            assert_eq!(report["result"], Value::Null);
            continue;
        }
        let result = tagged(&out, "RESULT").expect("a RESULT line");
        assert_eq!(
            (checked, result["ok"].as_bool()),
            (0, Some(true)),
            "{word}: {out}"
        );
        assert_eq!(
            (&report["result"], &report["no_result"]),
            (&result, &Value::Null)
        );
        if instant == Instant::PayloadWrite {
            assert_eq!(ranges, 1, "the fill in flight held one extent: {record:?}");
        }
        if instant == Instant::SuffixWrite && record.in_flight.is_none() {
            assert_eq!(
                (ranges, tally.read),
                (0, keys),
                "a hold with no fill in flight names no range, and its reuse tries each filled key once: {record:?}"
            );
        }
    }
}

/// A connection that passes each call through, counts the acknowledgments into `acked` and raises `kill` behind
/// its `left`th one, once `answered` reads the owner's answer to the fill's ask.
struct Cutting<'k, C> {
    call: C,
    left: u64,
    kill: &'k AtomicBool,
    acked: &'k AtomicU64,
    answered: &'k dyn Fn() -> bool,
}

impl<C: Call> Call for Cutting<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let reply = self.call.call(request)?;
        if reply.replied == Replied::Acked {
            self.acked.fetch_add(1, Ordering::AcqRel);
            self.left = self.left.saturating_sub(1);
            if self.left == 0 {
                let begun = Reading::now();
                while !(self.answered)() && begun.elapsed() < SPAN {
                    std::thread::sleep(Duration::from_millis(1));
                }
                self.kill.store(true, Ordering::Release);
            }
        }
        Ok(reply)
    }
}

/// `past` sends one more fill of `key` at `version` over a connection of its own and returns the owner's answer.
fn past(exercise: &Exercise, acts: &Acts, (key, version): (u64, u64)) -> Result<Replied, String> {
    let (_, opening) = last_open(exercise, WORKLOAD)?;
    let mut call = commands::remote(exercise, acts, &opening)?;
    let request = Request {
        op: Op::Fill,
        key,
        version,
        class: acts.class(key),
    };
    call.call(request).map(|reply| reply.replied)
}

#[test]
fn a_streaming_fill_relays_its_record_and_streams_until_the_kill_and_a_whole_stream_is_no_result() {
    for whole in [false, true] {
        let given = Given {
            instant: Some(Instant::Streaming),
            rounds: 2,
            pace_ms: 1,
        };
        let cycle = Cycle::new();
        let (exercise, acts) = (&cycle.exercise, &cycle.acts);
        let (sent, stream) = (acts.steps().count() as u64, 2 * refilled(acts));
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let acked = AtomicU64::new(0);
        let (first, (exit, out, margin, pauses, unkilled), parks) = tenure(
            &cycle,
            (&mut rig, &mut doubled),
            (1, &given),
            |kill| {
                let left = if whole { u64::MAX } else { sent + 3 };
                let (seen, live) = (AtomicBool::new(false), AtomicBool::new(false));
                let answered = || {
                    let relayed = seen.load(Ordering::Acquire);
                    live.store(relayed, Ordering::Release);
                    relayed
                };
                let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                    let call = commands::remote(exercise, acts, opening)?;
                    Ok(Cutting {
                        call,
                        left,
                        kill,
                        acked: &acked,
                        answered: &answered,
                    })
                };
                let mut out = Relayed::of(Instant::Streaming, &seen);
                let mut pauses = Vec::new();
                let mut pause = |pace: Duration| {
                    pauses.push(pace);
                    std::thread::sleep(pace);
                };
                let timing: Timing<'_> = (&mut clock_us, &mut pause);
                let exit = filling(exercise, &given, connect, timing, &mut out);
                assert_eq!(
                    live.load(Ordering::Acquire),
                    !whole,
                    "the cut falls behind the INSTANT line on the fill's output, and a whole stream has none"
                );
                let ledger = Book::open(&exercise.base.state, &exercise.header());
                let first = filled(&ledger.unwrap().unwrap().0)[0];
                let unkilled = whole.then(|| check(exercise));
                let margin = whole.then(|| past(exercise, acts, first));
                kill.store(true, Ordering::Release);
                let out = String::from_utf8(out.text).unwrap();
                (exit, out, margin, pauses, unkilled)
            },
        );
        assert_eq!(first.open, Opened::Cold, "{first:?}");
        assert_eq!((exit, parks), (0, 0), "whole {whole}: {out}");
        let record = cycle.record(1).expect("the record behind the fill's ask");
        assert_eq!(
            (record.instant.as_str(), record.ask, record.ranges.len()),
            (super::instants::ASKED, Some(1), 0)
        );
        assert!(record.acked >= KEYS / 2, "{record:?}");
        assert_eq!(tagged(&out, "HELD"), serde_json::to_value(&record).ok());
        assert!(out.ends_with("\nINSTANT streaming\n"), "{out}");
        let rows = cycle.ledger().lines.len() as u64;
        assert_eq!(
            rows,
            acked.load(Ordering::Acquire),
            "a row behind each acknowledgment and behind no other call"
        );
        assert_eq!(
            (
                pauses.len() as u64,
                pauses.iter().min(),
                pauses.iter().max()
            ),
            (
                rows - sent,
                Some(&Duration::from_millis(1)),
                Some(&Duration::from_millis(1))
            ),
            "one pause of the stated pace behind each acknowledged refill"
        );
        match whole {
            true => assert_eq!(rows, sent + stream, "every round is sent"),
            false => assert!(rows >= sent + 3 && rows < sent + stream, "{rows} rows"),
        }
        if let Some((checked, out)) = unkilled {
            assert_eq!(
                (checked, out.as_str()),
                (1, ""),
                "a start that was given an instant and stands behind no interrupted start"
            );
            let why = cycle.report(1)["no_result"].clone();
            assert!(
                why.as_str().unwrap().contains("no interrupted start"),
                "{why}"
            );
        }
        if let Some(margin) = margin {
            assert_eq!(
                margin,
                Ok(Replied::Acked),
                "one refill past the sized count, at the tenure's margin"
            );
        }
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        let (second, (reused, (checked, out)), parks) =
            tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
                let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
                (reused, check(exercise))
            });
        assert_eq!(
            (second.open, &second.stopped, parks),
            (Opened::Warm, &Stopped::Clean, 0),
            "the second tenure carries the first one's sizing: {second:?}"
        );
        let tally: Reused = recorded(cycle.dir(), "reuse", 2, cycle.base())
            .unwrap()
            .unwrap();
        assert_eq!(
            (reused, tally.ranges, tally.covered),
            (0, 0, 0),
            "{tally:?}"
        );
        assert_eq!(tally.exact + tally.missed.len() as u64, tally.read);
        assert_eq!(
            tally.read,
            filled(&cycle.ledger()).len() as u64,
            "behind streaming each filled key is tried once"
        );
        let report = cycle.report(2);
        assert_eq!(report["instant"], json!("streaming"));
        match whole {
            false => {
                let result = tagged(&out, "RESULT").expect("a RESULT line");
                assert_eq!((checked, result["ok"].as_bool()), (0, Some(true)), "{out}");
                assert_eq!(
                    (&report["result"], &report["no_result"]),
                    (&result, &Value::Null)
                );
            }
            true => {
                assert_eq!((checked, out.as_str()), (1, ""), "no RESULT line");
                let why = report["no_result"].as_str().unwrap();
                assert!(why.contains("the stream's last act"), "{why}");
                assert_eq!(report["result"], Value::Null);
            }
        }
    }
}

/// A connection whose answers a case changes: a miss for each read of `miss`, and other bytes in each hit of
/// `other`. It notes the act and the key of each request it hands on in `sent`.
struct Changing<'s, C> {
    call: C,
    miss: Option<u64>,
    other: Option<u64>,
    sent: Option<&'s RefCell<Vec<(Op, u64)>>>,
}

impl<C: Call> Call for Changing<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        if let Some(sent) = self.sent {
            sent.borrow_mut().push((request.op, request.key));
        }
        let mut reply = self.call.call(request)?;
        let read = (request.op == Op::Get).then_some(request.key);
        if read.is_some() && read == self.miss {
            reply.replied = Replied::Miss;
        } else if let Replied::Hit { bytes, .. } = &mut reply.replied
            && read.is_some()
            && read == self.other
        {
            bytes[0] ^= 0xff;
        }
        Ok(reply)
    }
}

fn check_with(exercise: &Exercise, miss: Option<u64>, ordinal: u64) -> (i32, Value, Value) {
    check_by(exercise, (miss, None), ordinal)
}

/// The gated `check` over a connection that answers a miss for each read of `miss` and other bytes in each hit of
/// `other`: its exit, its `RESULT` object and the report of start `ordinal`.
fn check_by(
    exercise: &Exercise,
    (miss, other): (Option<u64>, Option<u64>),
    ordinal: u64,
) -> (i32, Value, Value) {
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        let call = commands::remote(exercise, acts, opening)?;
        Ok(Changing {
            call,
            miss,
            other,
            sent: None,
        })
    };
    let mut out = Vec::new();
    let seams = (commands::answering, connect);
    let held = exercise.clone();
    let exit = checking(held, own_euid(), &seen, seams, &mut clock_us, &mut out);
    let result = tagged(&String::from_utf8(out).unwrap(), "RESULT").unwrap_or(Value::Null);
    (exit, result, report_of(&exercise.base.state, ordinal))
}

#[test]
fn a_fill_with_no_instant_ends_behind_owed_acts_and_the_check_behind_the_kill_judges_each_miss() {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let another = Given {
        instant: Some(Instant::PayloadWrite),
        ..given
    };
    let (first, ((exit, out), refused, pauses), parks) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
            let refused = fill(exercise, &another).0;
            let (mut out, mut pauses) = (Vec::new(), Vec::new());
            let mut pause = |wait: Duration| {
                pauses.push(wait);
                std::thread::sleep(wait);
            };
            let timing: Timing<'_> = (&mut clock_us, &mut pause);
            let exit = filling(exercise, &given, commands::remote, timing, &mut out);
            kill.store(true, Ordering::Release);
            ((exit, String::from_utf8(out).unwrap()), refused, pauses)
        });
    assert_eq!(
        refused, 2,
        "a fill given another instant than its start was armed with, ahead of its first act"
    );
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    assert_eq!((exit, out.as_str(), parks), (0, "", 0));
    let sent = cycle.acts.steps().count() as u64;
    let record = cycle.record(1).expect("the record behind the fill's asks");
    assert_eq!(
        (record.instant.as_str(), record.acked, record.owed),
        (super::instants::ASKED, sent, sent),
        "the fill ends once every acknowledged act is owed"
    );
    let (watch, again) = (Duration::from_millis(10), Duration::from_millis(100));
    let asks = pauses.iter().filter(|wait| **wait == again).count() as u64 + 1;
    assert_eq!(
        (
            Some(asks),
            pauses.iter().find(|wait| ![watch, again].contains(wait))
        ),
        (record.ask, None),
        "the fill waits by its pause alone: 100 ms between two asks, 10 ms between two reads for an answer"
    );
    assert_eq!(Armed::read(dir, base, 1), Ok(None));
    let (key, _) = filled(&cycle.ledger())[0];
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, judged, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
        let seen = Seen {
            boot: None,
            host_time: false,
        };
        let mut standing = Vec::new();
        let seams = (commands::answering, commands::remote);
        let untapped = exercise.clone();
        let plain = commands::checked_held(
            untapped,
            own_euid(),
            &seen,
            seams,
            &mut clock_us,
            &mut standing,
        );
        let tapped = check(exercise);
        let whole = check_with(exercise, None, 2);
        let failing = check_with(exercise, Some(key), 2);
        let mut unowed = record.clone();
        unowed.owed = 0;
        let name = record_name("instant", 1);
        state::publish(dir, &name, line(&unowed).as_bytes()).unwrap();
        let passing = check_with(exercise, Some(key), 2);
        let sent = RefCell::new(Vec::new());
        let noted = &sent;
        let changing = |miss: Option<u64>, other: Option<u64>| {
            move |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                let call = commands::remote(exercise, acts, opening)?;
                let sent = Some(noted);
                Ok(Changing {
                    call,
                    miss,
                    other,
                    sent,
                })
            }
        };
        let rows = || {
            let held = Book::open(dir, &exercise.header()).unwrap();
            held.expect("the cycle's ledger").0
        };
        let tried = filled(&rows());
        let before = rows().lines.len() as u64;
        let skipped = reusing(
            exercise,
            own_euid(),
            changing(Some(key), None),
            &mut clock_us,
        );
        let skipping: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
        let grown = rows().lines.len() as u64 - before;
        let trace = (sent.take(), tried);
        let reused = reusing(
            exercise,
            own_euid(),
            changing(None, Some(key)),
            &mut clock_us,
        );
        let other = check_with(exercise, None, 2);
        let number = super::instants::ask(dir, base, 2).unwrap();
        let begun = Reading::now();
        let answered = || {
            let record = Record::read(dir, base, 2).unwrap();
            record.is_some_and(|record| record.ask == Some(number))
        };
        while !answered() && begun.elapsed() < SPAN {
            std::thread::sleep(Duration::from_millis(1));
        }
        let standing = (plain, String::from_utf8(standing).unwrap());
        let missing = (skipped, skipping, grown, trace);
        (
            standing, tapped, whole, failing, passing, reused, other, missing,
        )
    });
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    let (standing, tapped, whole, failing, passing, reused, other, missing) = judged;
    let (skipped, skipping, grown, (requests, tried)) = missing;
    assert_eq!(
        (skipped, &skipping.missed, skipping.exact, grown),
        (0, &vec![key], skipping.read - 1, skipping.read - 1),
        "a key that misses stays as it is, and each other key gets a row behind its refill"
    );
    let read_then_refilled = |&(tried, _): &(u64, u64)| {
        let refill = (tried != key).then_some((Op::Fill, tried));
        [Some((Op::Get, tried)), refill].into_iter().flatten()
    };
    assert_eq!(
        requests,
        tried
            .iter()
            .flat_map(read_then_refilled)
            .collect::<Vec<_>>(),
        "one read of each filled key in the ledger's order, a refill behind each hit, and no request more: the \
         key that missed is sent no fill"
    );
    assert_eq!(standing.0, 0, "{}", standing.1);
    assert_eq!(
        standing, tapped,
        "the tap changes no line of the standing check"
    );
    let counts = |report: &Value| {
        let count = |member: &str| report[member].as_u64().unwrap();
        [
            count("missed_fills"),
            count("missed_noted"),
            count("missed_failing"),
            count("missed_passing"),
        ]
    };
    let verdict = |result: &Value| {
        (
            result["ok"].as_bool().unwrap(),
            result["reason_code"].clone(),
        )
    };
    assert_eq!(
        (whole.0, verdict(&whole.1).0, counts(&whole.2)),
        (0, true, [0; 4])
    );
    assert_eq!(
        (
            &whole.2["interrupted"],
            &whole.2["instant"],
            &whole.2["owed"]
        ),
        (&json!(1), &Value::Null, &json!(sent))
    );
    assert_eq!(
        (failing.0, verdict(&failing.1), counts(&failing.2)),
        (0, (false, json!("check:missed-fill")), [1, 1, 1, 0]),
        "a miss of a key whose last binding row is a fill inside owed"
    );
    assert_eq!(
        (passing.0, verdict(&passing.1).0, counts(&passing.2)),
        (0, true, [1, 1, 0, 1]),
        "the same miss with no act owed passes and is counted"
    );
    let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
    assert_eq!(
        (reused, &tally.other, tally.exact),
        (0, &vec![key], 0),
        "a reuse that met other bytes exits 0 behind a record that holds the key: {tally:?}"
    );
    assert_eq!(
        (other.0, verdict(&other.1)),
        (0, (false, json!("check:1"))),
        "a hit with other bytes in the reuse record"
    );
    let latest = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &latest);
    let (third, twice, _) = tenure(&cycle, (&mut rig, &mut doubled), (3, &given), |_| {
        let name = record_name("instant", 1);
        state::publish(dir, &name, line(&record).as_bytes()).unwrap();
        let served = check_with(exercise, None, 3);
        let lost = check_with(exercise, Some(key), 3);
        std::fs::remove_file(dir.join(record_name("instant", 2))).unwrap();
        let unrecorded = check_with(exercise, None, 3);
        (served, lost, unrecorded)
    });
    assert_eq!(third.open, Opened::Warm, "{third:?}");
    let (served, lost, unrecorded) = twice;
    assert_eq!(
        (served.0, verdict(&served.1).0, &served.2["interruptions"]),
        (0, true, &json!(2)),
        "every filled key is served behind both interruptions: {}",
        served.2
    );
    assert_eq!(
        (lost.0, verdict(&lost.1), &lost.2["interrupted"]),
        (0, (false, json!("check:missed-fill")), &json!(2)),
        "a fill owed at the first interruption and lost at the second recovery"
    );
    let why = unrecorded.2["no_result"].as_str().unwrap_or_default();
    assert_eq!((unrecorded.0, &unrecorded.1), (1, &Value::Null), "{why}");
    assert!(
        why.contains("start 2 acknowledged acts and left no record"),
        "{why}"
    );
}

/// Another directory at a state directory's name, with the state directory beside it. Its drop removes the other
/// directory and puts the state directory back at its name.
struct Swapped {
    state: PathBuf,
    aside: PathBuf,
}

impl Swapped {
    fn of(state: &Path) -> Self {
        let beside = |word: &str| {
            let mut name = state.as_os_str().to_owned();
            name.push(word);
            PathBuf::from(name)
        };
        let (aside, other) = (beside(".aside"), beside(".other"));
        let mut private = std::fs::DirBuilder::new();
        private.mode(0o700).create(&other).unwrap();
        std::fs::rename(state, &aside).unwrap();
        std::fs::rename(&other, state).unwrap();
        Self {
            state: state.to_owned(),
            aside,
        }
    }

    /// The names of the entries in the directory that stands at the state directory's name.
    fn planted(&self) -> Vec<String> {
        let named = |entry: std::io::Result<std::fs::DirEntry>| {
            entry.unwrap().file_name().to_string_lossy().into_owned()
        };
        std::fs::read_dir(&self.state).unwrap().map(named).collect()
    }
}

impl Drop for Swapped {
    fn drop(&mut self) {
        if self.aside.exists() {
            let _ = std::fs::remove_dir_all(&self.state);
            let _ = std::fs::rename(&self.aside, &self.state);
        }
    }
}

/// A connection that passes each call through and runs `behind` at its drop. The standing check drops its
/// connection as it returns, behind its report and its lines, so `behind` runs between that check and the
/// judgment of the cycle.
struct Behind<'b, C> {
    call: C,
    behind: Option<Box<dyn FnOnce() + 'b>>,
}

impl<C: Call> Call for Behind<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.call.call(request)
    }
}

impl<C> Drop for Behind<'_, C> {
    fn drop(&mut self) {
        if let Some(behind) = self.behind.take() {
            behind();
        }
    }
}

/// `behind_a_kill` runs the first tenure of `cycle` to the end of a fill with no instant, kills it, and runs
/// `commands` in the second tenure, which ends in a clean stop. It returns what `commands` returned.
fn behind_a_kill<T: Send>(cycle: &Cycle, commands: impl FnOnce() -> T + Send) -> T {
    let given = Given::default();
    let exercise = &cycle.exercise;
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, (exit, out), _) = tenure(cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let filled = fill(exercise, &given);
        kill.store(true, Ordering::Release);
        filled
    });
    assert_eq!(
        (exit, out.as_str()),
        (0, ""),
        "the fill behind which the kill lands"
    );
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, done, _) = tenure(cycle, (&mut rig, &mut doubled), (2, &given), |_| commands());
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    done
}

#[test]
fn a_reuse_publishes_its_record_in_the_directory_it_holds_whatever_the_state_path_names_behind_its_hold()
 {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let (reused, planted, kept, before) = behind_a_kill(&cycle, || {
        let before = {
            let held = Book::open(dir, &exercise.header()).unwrap();
            held.expect("the cycle's ledger").0.lines.len() as u64
        };
        let swapped = RefCell::new(None);
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            let call = commands::remote(exercise, acts, opening)?;
            *swapped.borrow_mut() = Some(Swapped::of(dir));
            Ok(call)
        };
        let reused = reusing(exercise, own_euid(), connect, &mut clock_us);
        let swapped = swapped.into_inner().expect("the reuse connected");
        let kept = state::read(&swapped.aside, &record_name("reuse", 2)).unwrap();
        (reused, swapped.planted(), kept, before)
    });
    assert_eq!(reused, 0);
    assert_eq!(
        planted,
        Vec::<String>::new(),
        "the directory that took the state path's name behind the hold stays unwritten"
    );
    assert!(
        kept.is_some(),
        "the record stands in the directory the reuse held"
    );
    let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
    let keys = filled(&cycle.ledger()).len() as u64;
    assert_eq!(
        (tally.read, tally.exact + tally.missed.len() as u64),
        (keys, keys),
        "{tally:?}"
    );
    assert_eq!(
        cycle.ledger().lines.len() as u64 - before,
        tally.exact,
        "the row of each refill sent behind the swap stands in the held directory's ledger"
    );
}

/// `check_behind` runs `check` over a connection that runs `behind` between the standing check and the judgment.
fn check_behind(exercise: &Exercise, behind: impl FnOnce()) -> (i32, String) {
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let behind: Box<dyn FnOnce() + '_> = Box::new(behind);
    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        let call = commands::remote(exercise, acts, opening)?;
        Ok(Behind {
            call,
            behind: Some(behind),
        })
    };
    let mut out = Vec::new();
    let seams = (commands::answering, connect);
    let held = exercise.clone();
    let exit = checking(held, own_euid(), &seen, seams, &mut clock_us, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

#[test]
fn a_check_judges_in_the_directory_it_holds_where_another_takes_the_state_path_behind_the_standing_check()
 {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let (((exit, out), planted, report), refusal) = behind_a_kill(&cycle, || {
        let swapped = RefCell::new(None);
        let checked = check_behind(exercise, || {
            *swapped.borrow_mut() = Some(Swapped::of(dir));
        });
        let swapped = swapped.into_inner().expect("the standing check connected");
        let report = state::read(&swapped.aside, &record_name("check", 2)).unwrap();
        let judged = (checked, swapped.planted(), report);
        drop(swapped);
        let swapped = RefCell::new(None);
        let later = record_name("start", 3);
        let refused = check_behind(exercise, || {
            let start = start_record(base, 3, FIRST_BOOT, (1_000_000, None, None), true);
            state::publish(dir, &later, start.as_bytes()).unwrap();
            *swapped.borrow_mut() = Some(Swapped::of(dir));
        });
        let swapped = swapped.into_inner().expect("the standing check connected");
        let planted = swapped.planted();
        drop(swapped);
        std::fs::remove_file(dir.join(&later)).unwrap();
        (judged, (refused, planted))
    });
    let result = tagged(&out, "RESULT").expect("a RESULT line");
    assert_eq!((exit, result["ok"].as_bool()), (0, Some(true)), "{out}");
    assert_eq!(
        planted,
        Vec::<String>::new(),
        "the judgment reads and writes nothing in the directory that took the state path's name"
    );
    let report: Value = serde_json::from_str(report.expect("the report").trim_end()).unwrap();
    assert_eq!(
        (&report["interrupted"], &report["result"]),
        (&json!(1), &result),
        "the report in the held directory holds the crash's members: {report}"
    );
    let ((exit, out), planted) = refusal;
    assert_eq!(
        (exit, out.as_str(), planted),
        (1, "", Vec::new()),
        "a check refused behind a later start and a swap writes nothing in the other directory either"
    );
    let report = cycle.report(2);
    assert_eq!(
        (&report["result"], report["no_result"].is_string()),
        (&Value::Null, true),
        "and its void stands in the report of the held directory: {report}"
    );
}

#[test]
fn a_check_refused_behind_a_later_start_voids_the_report_of_the_start_it_judged_and_of_no_other() {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let later = record_name("check", 3);
    let standing = "{\"result\":{\"ok\":true}}\n";
    let ((exit, out), kept) = behind_a_kill(&cycle, || {
        let checked = check_behind(exercise, || {
            let start = start_record(base, 3, FIRST_BOOT, (1_000_000, None, None), true);
            state::publish(dir, &record_name("start", 3), start.as_bytes()).unwrap();
            state::publish(dir, &later, standing.as_bytes()).unwrap();
        });
        let kept = state::read(dir, &later).unwrap();
        for name in [&later, &record_name("start", 3)] {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        (checked, kept)
    });
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "a start that began behind the standing check is no start that check judged"
    );
    let report = cycle.report(2);
    assert_eq!(
        (&report["result"], report["no_result"].is_string()),
        (&Value::Null, true),
        "the report of the start the standing check judged is void: {report}"
    );
    assert_eq!(
        kept.as_deref(),
        Some(standing),
        "the report of the later start, which this check never judged, stays as it stood"
    );
}

/// `standing_check` runs the cell's standing check with no tap, under that check's own hold.
fn standing_check(exercise: &Exercise) -> (i32, String) {
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let mut out = Vec::new();
    let seams = (commands::answering, commands::remote);
    let held = exercise.clone();
    let exit = commands::checked_held(held, own_euid(), &seen, seams, &mut clock_us, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

#[test]
fn a_check_behind_no_interruption_prints_the_standing_lines_and_an_armed_start_there_is_no_result()
{
    let given = Given::default();
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let both = || (standing_check(exercise), check(exercise));
    let (first, (filled, (plain, tapped)), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
            (fill(exercise, &given), both())
        });
    assert_eq!(
        (first.open, &first.stopped),
        (Opened::Cold, &Stopped::Clean),
        "{first:?}"
    );
    assert_eq!(filled, (0, String::new()));
    assert_eq!(plain.0, 0, "{}", plain.1);
    assert!(tagged(&plain.1, "RESULT").is_some(), "{}", plain.1);
    assert_eq!(
        tapped, plain,
        "a first start with no instant: the standing check's exit and its lines, byte for byte"
    );
    let report = cycle.report(1);
    assert_eq!(
        (report.get("interrupted"), report.get("no_result")),
        (None, None),
        "the report of a cycle with no interruption holds no member of the crash: {report}"
    );
    cycle.ended(1);
    let (plain, tapped) = both();
    assert_eq!(plain.0, 1, "a standing check behind the owner's end");
    assert_eq!(
        tapped, plain,
        "a standing check that exits above 0: its exit and its lines"
    );
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, (plain, tapped), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| both());
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    assert_eq!(plain.0, 0, "{}", plain.1);
    assert_eq!(
        tapped, plain,
        "a start behind a clean stop is behind no interruption: the standing lines again"
    );
    let report = cycle.report(2);
    assert_eq!(report.get("interrupted"), None, "{report}");
    cycle.ended(2);
    let armed = Given {
        instant: Some(Instant::PayloadWrite),
        ..given
    };
    let latest = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &latest);
    let (third, (exit, out), parks) = tenure(&cycle, (&mut rig, &mut doubled), (3, &armed), |_| {
        check(exercise)
    });
    assert_eq!(third.open, Opened::Warm, "{third:?}");
    assert_eq!(
        (exit, out.as_str(), parks),
        (1, "", 0),
        "a start given an instant behind two clean stops"
    );
    let report = cycle.report(3);
    let why = report["no_result"].as_str().unwrap_or_default();
    assert!(
        why.contains("stands behind no interrupted start"),
        "{report}"
    );
    assert_eq!(report["result"], Value::Null);
}

/// A connection that hands each call on and changes the answer to a fill: a refusal where `refused`, and else
/// the owner's acknowledgment under another session than the owner's.
struct Unacked<C> {
    call: C,
    refused: bool,
}

impl<C: Call> Call for Unacked<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut reply = self.call.call(request)?;
        match (request.op, self.refused) {
            (Op::Fill, true) => reply.replied = Replied::Refused,
            (Op::Fill, false) => reply.session ^= 1,
            _ => {}
        }
        Ok(reply)
    }
}

#[test]
fn a_reuse_exits_1_with_no_row_behind_a_refill_not_acknowledged_under_the_open_s_session_or_an_ended_owner()
 {
    let cycle = Cycle::new();
    let (exercise, base, dir) = (&cycle.exercise, cycle.base(), cycle.dir());
    let rows = || {
        let held = Book::open(dir, &exercise.header()).unwrap();
        held.expect("the cycle's ledger").0.lines.len()
    };
    let (refused, foreign) = behind_a_kill(&cycle, || {
        let unacked = |refused: bool| {
            move |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                let call = commands::remote(exercise, acts, opening)?;
                Ok(Unacked { call, refused })
            }
        };
        let before = rows();
        let refused = reusing(exercise, own_euid(), unacked(true), &mut clock_us);
        let tally: Reused = recorded(dir, "reuse", 2, base).unwrap().unwrap();
        let between = rows();
        let foreign = reusing(exercise, own_euid(), unacked(false), &mut clock_us);
        let refused = (refused, between - before, tally.read, tally.exact);
        (refused, (foreign, rows() - between))
    });
    assert_eq!(
        refused,
        (1, 0, 1, 1),
        "a refill the owner refuses ends the reuse behind its first hit and leaves no row"
    );
    assert_eq!(
        foreign,
        (1, 0),
        "a refill acknowledged under another session than the open record's leaves no row"
    );
    cycle.ended(2);
    let before = rows();
    let ended = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
    assert_eq!(
        (ended, rows() - before),
        (1, 0),
        "a reuse behind the end of the last start's owner sends nothing"
    );
}

const SESSION: u64 = (1 << 32) | 2;
/// A stream of one act and one refilled key, for the cases whose start was armed with no stream.
const ONE: Stream = Stream {
    acts: 1,
    refilled: 1,
};

fn rows_of(acts: &[(Op, u64, u64, u64)]) -> Ledger {
    let row = |(seq, &(op, key, version, session)): (u64, &(Op, u64, u64, u64))| Line {
        seq,
        op,
        key,
        version,
        session,
    };
    Ledger {
        header: Header::new(RUN, CYCLE, SEED, KEYS),
        lines: (0..).zip(acts).map(row).collect(),
    }
}

#[test]
fn a_miss_fails_behind_a_last_binding_fill_and_passes_behind_an_invalidation_or_no_binding_row() {
    let (fill, gone, later) = (Op::Fill, Op::Invalidate, SESSION + 1);
    let missed = BTreeSet::from([0, 1, 2]);
    let judge = |acts: &[(Op, u64, u64, u64)], owed| {
        misses(&rows_of(acts), &[(SESSION, owed)], &missed, None)
    };
    let once = [(fill, 0, 1, SESSION)];
    assert_eq!(
        judge(&once, 1),
        (1, 0),
        "an owed fill with no invalidation behind it"
    );
    assert_eq!(judge(&once, 0), (0, 1), "a fill beyond owed binds nothing");
    let twice = [
        (fill, 0, 1, SESSION),
        (gone, 0, 1, SESSION),
        (fill, 0, 2, SESSION),
    ];
    assert_eq!(
        judge(&twice, 1),
        (0, 1),
        "an owed fill, an acknowledged invalidation beyond owed and a fill beyond owed behind it"
    );
    assert_eq!(
        judge(&twice, 3),
        (1, 0),
        "the later fill inside owed is the last binding row"
    );
    let refilled = [
        (fill, 0, 1, SESSION),
        (fill, 1, 1, SESSION),
        (fill, 0, 1, SESSION),
    ];
    assert_eq!(
        judge(&refilled, 2),
        (2, 0),
        "whatever fills lie beyond owed"
    );
    let invalidated = [(fill, 0, 1, SESSION), (gone, 0, 1, SESSION)];
    assert_eq!(
        judge(&invalidated, 2),
        (0, 0),
        "a key whose last row is no fill is no filled key"
    );
    let behind = [
        (fill, 0, 1, SESSION),
        (fill, 3, 1, SESSION),
        (fill, 0, 1, later),
    ];
    assert_eq!(
        judge(&behind, 2),
        (1, 0),
        "a later session's row binds nothing and unbinds none"
    );
    let recovered = [
        (fill, 0, 1, SESSION),
        (gone, 0, 1, later),
        (fill, 0, 2, later),
    ];
    assert_eq!(
        judge(&recovered, 1),
        (1, 0),
        "an invalidation of a later session binds nothing of the interrupted one"
    );
    let ahead = [
        (fill, 5, 1, SESSION - 1),
        (fill, 6, 1, SESSION - 1),
        (fill, 0, 1, SESSION),
    ];
    assert_eq!(
        judge(&ahead, 1),
        (1, 0),
        "owed counts the interrupted session's own rows: its first row binds, the ledger's third"
    );
    assert_eq!(
        judge(&ahead, 0),
        (0, 1),
        "and the rows of the earlier session ahead of it bind nothing"
    );
    let cut_twice = |acts: &[(Op, u64, u64, u64)], owed: [u64; 2]| {
        let sessions = [(SESSION, owed[0]), (later, owed[1])];
        misses(&rows_of(acts), &sessions, &missed, None)
    };
    let cut = |acts: &[(Op, u64, u64, u64)], owed: [u64; 2]| {
        let sessions = [(SESSION, owed[0]), (later, owed[1])];
        misses(&rows_of(acts), &sessions, &missed, Some((1, 0)))
    };
    assert_eq!(
        cut(&once, [1, 0]),
        (0, 1),
        "an invalidation that was in flight at the kill may have taken the owed fill"
    );
    let refilled_later = [(fill, 0, 1, SESSION), (fill, 0, 1, later)];
    assert_eq!(
        cut(&refilled_later, [1, 1]),
        (1, 0),
        "an owed fill behind the invalidation in flight binds last"
    );
    let kept = [(fill, 0, 1, SESSION), (fill, 3, 1, later)];
    assert_eq!(
        cut_twice(&kept, [1, 1]),
        (1, 0),
        "a fill owed at the first interruption binds behind the second"
    );
    assert_eq!(
        cut_twice(&kept, [0, 1]),
        (0, 1),
        "a fill beyond the first session's owed binds in neither"
    );
    assert_eq!(
        cut_twice(&recovered, [1, 0]),
        (0, 1),
        "an invalidation of the second interrupted session binds"
    );
    assert_eq!(
        cut_twice(&recovered, [1, 2]),
        (1, 0),
        "and a fill inside the second session's owed behind it binds last"
    );
    assert_eq!(
        judge(&[(fill, 3, 1, SESSION)], 1),
        (0, 0),
        "a filled key that hit"
    );
}

fn armed(word: &str, rounds: Option<u64>) -> Armed {
    let record = json!({
        "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1,
        "instant": word, "rounds": rounds, "pace_ms": rounds.map(|_| 5),
    });
    serde_json::from_value(record).unwrap()
}

fn held_record(word: &str, (payload, metadata): (u64, u64), ranges: &[[u64; 2]]) -> Record {
    let record = json!({
        "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1,
        "instant": word, "ask": null, "session": SESSION,
        "outstanding": {
            "payload_writes": payload, "metadata_commands": metadata, "table_commands": 7,
        },
        "journal": {"certified": 0, "persisted": 4, "head": 5},
        "acked": 4, "owed": 4, "in_flight": null, "ranges": ranges, "unlisted_rise": 0,
        "reuse": null,
    });
    serde_json::from_value(record).unwrap()
}

fn reuse_record(ranges: u64, covered: u64) -> Reused {
    let record = json!({
        "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 2, "earlier": 1,
        "read": 4, "exact": 4, "other": [], "missed": [], "ranges": ranges, "covered": covered,
    });
    serde_json::from_value(record).unwrap()
}

#[test]
fn a_cycle_that_missed_its_instant_its_coverage_or_its_stream_is_no_result() {
    let (payload, suffix) = ("payload-write-outstanding", "suffix-write-outstanding");
    let stream = [(Op::Fill, 0, 1, SESSION); 16];
    let cut = |word: &str, record: Option<Record>, reused: Option<Reused>, rows: usize| {
        let interrupted = Interrupted {
            ordinal: 1,
            session: Some(SESSION),
            armed: (!word.is_empty()).then(|| armed(word, (word == "streaming").then_some(2))),
            record,
            loss: None,
        };
        let why = unreached(
            &interrupted,
            reused.as_ref(),
            Stream {
                acts: 10,
                refilled: 3,
            },
            &rows_of(&stream[..rows]),
        );
        why.unwrap_or_default()
    };
    let two = [[4096, 8192], [12288, 16384]];
    assert_eq!(cut("", None, None, 16), "", "a start with no instant");
    assert!(cut(payload, None, None, 0).contains("left no record"));
    let mut asked = held_record("asked", (1, 1), &[]);
    assert!(
        cut("streaming", Some(asked.clone()), None, 12).contains("answers no ask"),
        "a record beside streaming that states no ask"
    );
    asked.ask = Some(1);
    assert!(cut(payload, Some(asked.clone()), None, 0).contains("held at no instant"));
    let none = cut(payload, Some(held_record(payload, (0, 1), &[])), None, 0);
    assert!(none.contains("0 device operations"), "{none}");
    let none = cut(suffix, Some(held_record(suffix, (1, 0), &[])), None, 0);
    assert!(none.contains("0 device operations"), "{none}");
    assert_eq!(
        cut(suffix, Some(held_record(suffix, (0, 1), &[])), None, 0),
        ""
    );
    let ranged = || Some(held_record(payload, (1, 0), &two));
    assert!(cut(payload, ranged(), None, 0).contains("covers 0 of the 2 ranges"));
    let partly = cut(payload, ranged(), Some(reuse_record(2, 1)), 0);
    assert!(partly.contains("covers 1 of the 2 ranges"), "{partly}");
    let other = cut(payload, ranged(), Some(reuse_record(1, 1)), 0);
    assert!(
        other.contains("covers 0 of the 2 ranges"),
        "another start's ranges: {other}"
    );
    assert_eq!(cut(payload, ranged(), Some(reuse_record(2, 2)), 0), "");
    let mut foreign = reuse_record(2, 2);
    foreign.earlier = Some(3);
    assert!(
        cut(payload, ranged(), Some(foreign), 0).contains("covers 0 of the 2 ranges"),
        "a reuse record of another interrupted start covers nothing of this one"
    );
    let mut changed = reuse_record(2, 0);
    changed.other = vec![3];
    assert_eq!(
        cut(payload, ranged(), Some(changed), 0),
        "",
        "a reuse that ended at a hit with other bytes is judged, not cut"
    );
    assert!(cut("streaming", None, None, 12).contains("left no record"));
    assert_eq!(cut("streaming", Some(asked.clone()), None, 15), "");
    let streamed = Interrupted {
        ordinal: 1,
        session: Some(SESSION),
        armed: Some(armed("streaming", Some(2))),
        record: Some(asked.clone()),
        loss: None,
    };
    let mut mixed = stream[..15].to_vec();
    mixed.push((Op::Fill, 0, 1, SESSION + 1));
    assert_eq!(
        unreached(
            &streamed,
            None,
            Stream {
                acts: 10,
                refilled: 3
            },
            &rows_of(&mixed)
        ),
        None,
        "a later session's row is no act of the stream"
    );
    let sent = cut("streaming", Some(asked), None, 16);
    assert!(sent.contains("the stream's last act"), "{sent}");
}

#[test]
fn two_counts_of_missed_fills_that_differ_are_no_result_and_other_bytes_read_check_1() {
    let interrupted = Interrupted {
        ordinal: 1,
        session: Some(SESSION),
        armed: None,
        record: Some(held_record("asked", (0, 0), &[])),
        loss: None,
    };
    let acts = [
        (Op::Fill, 0, 1, SESSION),
        (Op::Fill, 3, 1, SESSION),
        (Op::Fill, 4, 1, SESSION),
    ];
    let (ledger, missed) = (rows_of(&acts), BTreeSet::from([0]));
    let rule = |standing: &str, counted: u64, reused: Option<&Reused>| {
        let result = json!({"ok": standing == "opened warm", "reason_code": standing});
        let report = json!({"missed_fills": counted, "result": result});
        let read = (&ledger, ONE, None);
        let (report, verdict) = ruled(
            std::slice::from_ref(&interrupted),
            reused,
            read,
            &missed,
            (result, report),
        );
        let reason = verdict.map(|result| (result["ok"].clone(), result["reason_code"].clone()));
        (reason, report)
    };
    let (reason, report) = rule("opened warm", 1, None);
    assert_eq!(reason, Ok((json!(false), json!("check:missed-fill"))));
    assert_eq!(
        (
            &report["missed_noted"],
            &report["missed_failing"],
            &report["no_result"]
        ),
        (&json!(1), &json!(1), &Value::Null)
    );
    assert_eq!(report["result"]["reason_code"], json!("check:missed-fill"));
    let (reason, report) = rule("opened warm", 0, None);
    assert!(reason.unwrap_err().contains("counts Some(0) missed fills"));
    assert_eq!(
        (&report["result"], report["no_result"].is_string()),
        (&Value::Null, true)
    );
    let (reason, _) = rule("check:3", 1, None);
    assert_eq!(
        reason,
        Ok((json!(false), json!("check:3"))),
        "a standing failure stays"
    );
    let mut other = reuse_record(0, 0);
    other.other = vec![3];
    let (reason, _) = rule("check:3", 1, Some(&other));
    assert_eq!(reason, Ok((json!(false), json!("check:1"))));
    let (payload, range) = ("payload-write-outstanding", [[4096, 8192]]);
    let held = Interrupted {
        ordinal: 1,
        session: Some(SESSION),
        armed: Some(armed(payload, None)),
        record: Some(held_record(payload, (1, 0), &range)),
        loss: None,
    };
    let mut ended = reuse_record(1, 0);
    ended.other = vec![3];
    let result = json!({"ok": true, "reason_code": "opened warm"});
    let report = json!({"missed_fills": 1, "result": result});
    let read = (&ledger, ONE, None);
    let held = [held];
    let (report, verdict) = ruled(&held, Some(&ended), read, &missed, (result, report));
    assert_eq!(
        verdict.map(|result| result["reason_code"].clone()),
        Ok(json!("check:1")),
        "other bytes behind a held instant fail the cycle though its range stays uncovered"
    );
    assert_eq!(
        (&report["no_result"], &report["covered"]),
        (&Value::Null, &json!(0))
    );
    let silent = || Interrupted {
        ordinal: 1,
        session: Some(SESSION),
        armed: None,
        record: None,
        loss: None,
    };
    let unmissed = BTreeSet::new();
    let rule = |ledger: &Ledger| {
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 0, "result": result});
        let read = (ledger, ONE, None);
        ruled(&[silent()], None, read, &unmissed, (result, report)).1
    };
    let unrecorded = rule(&ledger).unwrap_err();
    assert!(
        unrecorded.contains("start 1 acknowledged acts and left no record"),
        "a start with no instant whose owner left no record of what it owes: {unrecorded}"
    );
    assert!(
        rule(&rows_of(&[])).is_ok(),
        "a session that acknowledged no act owes nothing"
    );
    let counted = |rows: usize| {
        let ledger = rows_of(&[(Op::Fill, 9, 1, SESSION); 4][..rows]);
        let result = json!({"ok": true, "reason_code": "opened warm"});
        let report = json!({"missed_fills": 0, "result": result});
        let read = (&ledger, ONE, None);
        let recorded = std::slice::from_ref(&interrupted);
        ruled(recorded, None, read, &unmissed, (result, report)).1
    };
    assert!(
        counted(4).is_ok() && counted(3).is_ok(),
        "rows equal to the record's acknowledged acts, and one below them, are judged"
    );
    let short = counted(2).unwrap_err();
    assert!(
        short.contains("holds 2 rows") && short.contains("counts 4 acknowledged acts"),
        "rows two below the record's acknowledged acts cannot be placed: {short}"
    );
}

#[test]
fn a_fill_with_no_instant_fails_at_its_limit_where_no_record_answers_its_ask() {
    let cycle = Cycle::new();
    let mut record = held_record(super::instants::ASKED, (0, 0), &[]);
    (record.ask, record.owed) = (Some(1), 3);
    let name = record_name("instant", 1);
    state::publish(cycle.dir(), &name, line(&record).as_bytes()).unwrap();
    let mut now = 0;
    let mut clock = || {
        now += 200_000_000;
        Some(now)
    };
    let at = (cycle.dir(), cycle.base(), 1);
    let unanswered = settled(at, 4, (&mut clock, &mut |_| {})).unwrap_err();
    assert!(
        unanswered.contains("stated no record for ask 2"),
        "a record that answers an earlier ask does not answer this one: {unanswered}"
    );
}

#[test]
fn a_fill_at_an_instant_exits_1_with_no_record_and_relays_a_record_behind_its_last_act() {
    for late in [false, true] {
        let instant = Instant::PayloadWrite;
        let (held, unheld) = (
            Given {
                instant: Some(instant),
                ..Given::default()
            },
            Given::default(),
        );
        let cycle = Cycle::new();
        let (exercise, dir) = (&cycle.exercise, cycle.dir());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (first, (exit, out, rows), parks) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &unheld), |kill| {
                assert_eq!(super::commands::armed(exercise, &held), 0);
                let (mut now, mut readings, mut rows) = (0, 0, None);
                let mut clock = || {
                    readings += 1;
                    now += if late { 1_000_000 } else { 200_000_000 };
                    if late && readings == 3 {
                        let ledger = Book::open(dir, &exercise.header()).unwrap();
                        rows = ledger.map(|(ledger, _)| ledger.lines.len() as u64);
                        let record = held_record(instant.word(), (1, 0), &[]);
                        let name = record_name("instant", 1);
                        state::publish(dir, &name, line(&record).as_bytes()).unwrap();
                    }
                    Some(now)
                };
                let mut out = Vec::new();
                let timing: Timing<'_> = (&mut clock, &mut |pace| std::thread::sleep(pace));
                let exit = filling(exercise, &held, commands::remote, timing, &mut out);
                kill.store(true, Ordering::Release);
                (exit, String::from_utf8(out).unwrap(), rows)
            });
        assert_eq!(
            (first.open, parks),
            (Opened::Cold, 0),
            "the owner's watch holds at no instant: {first:?}"
        );
        let sent = cycle.acts.steps().count() as u64;
        assert_eq!(
            cycle.ledger().lines.len() as u64,
            sent,
            "the owner acknowledged every act of the pattern"
        );
        if !late {
            assert_eq!(
                (exit, out.as_str()),
                (1, ""),
                "a whole pattern and no record of the instant inside the limit"
            );
            assert!(cycle.record(1).is_none(), "the owner stated no record");
            continue;
        }
        assert_eq!(
            rows,
            Some(sent),
            "the record is published at the clock's third reading, in the fill's wait behind its last acknowledgment"
        );
        let record = cycle.record(1).expect("the published record");
        let lines: Vec<&str> = out.lines().filter(|line| !line.is_empty()).collect();
        assert_eq!(exit, 0, "{out}");
        assert_eq!(
            lines,
            [
                format!("HELD {}", line(&record).trim_end()),
                format!("INSTANT {}", instant.word())
            ],
            "a record that stands while the fill waits behind its last act is relayed"
        );
    }
}

/// The cycle's units as a `kill` meets them: the live units, and whether each ends once it takes the signal.
struct Signalled(Vec<String>, bool);

impl Units for Signalled {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        let live = |unit: &String| Live {
            unit: unit.clone(),
            state: Some("active".to_owned()),
            named: true,
        };
        Ok(self.0.iter().map(live).collect())
    }

    fn stop(&mut self, _: &str, _: u64) -> Result<super::super::cell::units::Stopped, String> {
        unreachable!("kill signals a unit and stops none")
    }
}

impl Signals for Signalled {
    fn kill(&mut self, unit: &str, _: u64) -> Result<(), String> {
        if self.1 {
            self.0.retain(|live| live != unit);
        }
        Ok(())
    }
}

#[test]
fn kill_exits_0_behind_a_signalled_unit_and_a_released_device_and_1_behind_no_release_or_a_mark() {
    let cycle = Cycle::new();
    let (base, dir) = (cycle.base(), cycle.dir());
    let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
    state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
    let unit = super::super::cell::units::unit_name(base, 1);
    assert_eq!(
        kill_words("cell-1"),
        ["kill", "--signal=SIGKILL", "--", "cell-1.service"]
    );
    let run = |units: Signalled,
               (released, no_iommu): (bool, bool),
               clock: &mut dyn FnMut() -> Option<u64>| {
        let mut out = Vec::new();
        let custody = (Some(FIRST_BOOT), no_iommu);
        let exit = kill_run(base, units, clock, |_, _| released, custody, &mut out);
        (exit, String::from_utf8(out).unwrap())
    };
    let kill = |live: bool, released: bool| {
        let units = Signalled(live.then(|| unit.clone()).into_iter().collect(), true);
        run(units, (released, false), &mut clock_us)
    };
    let (exit, out) = kill(true, true);
    assert_eq!(
        exit, 0,
        "the unit ended by the signal and the device was released"
    );
    assert_eq!(
        tagged(&out, "KILL"),
        Some(json!({"unit": unit, "signal": "SIGKILL"}))
    );
    assert_eq!(kill(true, false).0, 1, "a release that fails");
    assert_eq!(
        kill(false, true),
        (1, String::new()),
        "no unit took the signal"
    );
    let mut now = 0;
    let mut stepped = || {
        now += 20_000_000;
        Some(now)
    };
    let lingering = Signalled(vec![unit.clone()], false);
    assert_eq!(
        run(lingering, (true, false), &mut stepped).0,
        1,
        "a unit that stays listed behind the signal, with the device released"
    );
    taken(dir, 1, FIRST_BOOT, true).unwrap();
    assert_eq!(
        kill(true, true).0,
        1,
        "an IOMMU in use and a custody mark of this boot standing"
    );
    let early = || Signalled(vec![unit.clone()], true);
    let (exit, out) = run(early(), (false, true), &mut clock_us);
    assert_eq!(
        exit, 0,
        "no IOMMU allowed: the early tenure's own mark and the bound device are no cut: {out}"
    );
    let told =
        json!({"stop_mark": "this boot", "released": false, "next_bind": "the host's next boot"});
    assert_eq!(tagged(&out, "CUSTODY"), Some(told));
    assert!(
        taken(dir, 2, FIRST_BOOT, true).is_err(),
        "a start in the same boot behind such a kill is refused by the custody rule"
    );
    let lingering = Signalled(vec![unit.clone()], false);
    assert_eq!(
        run(lingering, (false, true), &mut stepped).0,
        1,
        "no IOMMU allowed and a unit that stayed live"
    );
    let other = Cycle::new();
    let start = start_record(other.base(), 1, FIRST_BOOT, (1_000_000, None, None), true);
    state::publish(other.dir(), &record_name("start", 1), start.as_bytes()).unwrap();
    state::publish(other.dir(), "cell-unstopped", b"no boot's id").unwrap();
    let mut out = Vec::new();
    let custody = (Some(FIRST_BOOT), true);
    let units = Signalled(
        vec![super::super::cell::units::unit_name(other.base(), 1)],
        true,
    );
    let malformed = kill_run(
        other.base(),
        units,
        &mut clock_us,
        |_, _| true,
        custody,
        &mut out,
    );
    assert_eq!(malformed, 1, "no IOMMU allowed and a malformed mark");
    let unmarked = Cycle::new();
    let start = start_record(
        unmarked.base(),
        1,
        FIRST_BOOT,
        (1_000_000, None, None),
        true,
    );
    state::publish(unmarked.dir(), &record_name("start", 1), start.as_bytes()).unwrap();
    let unknown = |no_iommu: bool| {
        let live = super::super::cell::units::unit_name(unmarked.base(), 1);
        let (units, mut out) = (Signalled(vec![live], true), Vec::new());
        let custody = (None, no_iommu);
        let released = |_: &str, _: u64| true;
        kill_run(
            unmarked.base(),
            units,
            &mut clock_us,
            released,
            custody,
            &mut out,
        )
    };
    assert_eq!(
        (unknown(true), unknown(false)),
        (1, 0),
        "a signalled unit and a released device behind an unreadable boot id: a cut where no IOMMU is allowed"
    );
    std::fs::remove_file(unmarked.dir().join(super::super::cell::record::IDENTITY)).unwrap();
    let (asked, mut out) = (Cell::new(false), Vec::new());
    let release = |_: &str, _: u64| {
        asked.set(true);
        true
    };
    let custody = (Some(FIRST_BOOT), false);
    let none = Signalled(Vec::new(), true);
    let unidentified = kill_run(
        unmarked.base(),
        none,
        &mut clock_us,
        release,
        custody,
        &mut out,
    );
    assert_eq!(
        (unidentified, asked.get(), out.is_empty()),
        (2, false, true),
        "no identity record and no live unit: the standing stop's exit 2, with no release and no line"
    );
}

/// The serving loop's exit on a device loss, in the gated owner's words.
const CONTROLLER_EVENT: &str = "Exit::Rerun(ControllerEvent)";
/// The cut of a listening tenure whose serving loop ended with no cut of its own and no drain begun.
const UNDRAINED: &str = "the serving loop ended with no drain";
/// The words of a stop mark of the boot that reads it.
const MARKED: &str =
    "a driver's stop was unproven in this boot: reboot the host before the next bind";

fn loss() -> Given {
    Given {
        instant: Some(Instant::Loss),
        ..Given::default()
    }
}

/// `served_out` waits until the owner's socket has left its name, which it does behind the serving loop's
/// return and the driver's stop.
fn served_out(dir: &Path) {
    let begun = Reading::now();
    while dir.join(SOCKET).exists() {
        assert!(begun.elapsed() < SPAN, "the owner's socket kept its name");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// `unproven` makes the stop of the tenure's driver unproven, as the stop of a removed controller is: the rig's
/// stop refuses, and the adapter reads the rig as unstopped behind it.
fn unproven(rig: &mut Sim<'_>, doubled: &mut Doubled) {
    rig.stop_refuses = true;
    doubled.unproven_at_stop(true);
}

#[test]
fn a_tenure_armed_with_loss_records_the_loss_its_owner_reports_and_one_with_no_word_records_none() {
    for (given, pending) in [(loss(), false), (loss(), true), (Given::default(), false)] {
        let armed = given.instant.is_some();
        let cycle = Cycle::new();
        let (exercise, dir, base) = (&cycle.exercise, cycle.dir(), cycle.base());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        if pending {
            unproven(&mut rig, &mut doubled);
        }
        let (first, (exit, out, unlost), parks) = tenure_to(
            &cycle,
            (&mut rig, &mut doubled),
            (1, &given),
            End::Loss,
            |lose| {
                let (exit, out) = fill(exercise, &given);
                let unlost = Lost::read(dir, base, 1);
                lose.store(true, Ordering::Release);
                served_out(dir);
                (exit, out, unlost)
            },
        );
        let case = format!("armed {armed}, pending {pending}: {first:?}");
        assert_eq!(
            (exit, out.as_str(), parks),
            (0, "", 0),
            "the fill ends as one with no instant and the owner holds at nothing: {case}"
        );
        assert_eq!(unlost, Ok(None), "no record ahead of the loss: {case}");
        assert_eq!(first.open, Opened::Cold, "{case}");
        assert_eq!(
            first.ended.as_deref(),
            Some(CONTROLLER_EVENT),
            "the simulated driver's loss ends the serving loop with the controller event: {case}"
        );
        assert_eq!(
            matches!(first.stopped, Stopped::Unproven(_)),
            pending,
            "a stop that the rig refuses and the adapter reads as unstopped is unproven: {case}"
        );
        let record = Lost::read(dir, base, 1).unwrap();
        if !armed {
            assert_eq!(record, None, "no word armed, no record: {case}");
            assert_eq!(Armed::read(dir, base, 1), Ok(None), "{case}");
            continue;
        }
        let record = record.expect("the owner's loss record");
        let word = Armed::read(dir, base, 1).unwrap().unwrap();
        assert_eq!(
            (word.instant, word.rounds, word.pace_ms),
            (Instant::Loss, None, None),
            "the start's armed record holds the word alone: {case}"
        );
        let sent = cycle.acts.steps().count() as u64;
        assert_eq!(
            (record.instant, record.exit.as_str(), &record.stop),
            (Instant::Loss, CONTROLLER_EVENT, &Stop::of(&first.stopped)),
            "the word, the loop's exit and the stop's outcome: {case}"
        );
        let cut = match pending {
            true => format!("{UNDRAINED}; stop stop-driver"),
            false => UNDRAINED.to_owned(),
        };
        assert_eq!(
            (record.stop.cut.as_deref(), record.stop.unproven),
            (Some(cut.as_str()), pending),
            "the cut's word and whether the stop is unproven: {record:?}"
        );
        let opened = last_open(exercise, WORKLOAD).unwrap().1;
        assert_eq!(Some(record.session), opened.session, "{record:?}");
        let journal = record
            .journal
            .expect("the turn of the loss read the journal");
        assert_eq!(
            (record.acked, record.owed, journal.persisted),
            (sent, Some(sent), journal.head),
            "the sample of the turn of the loss, behind a fill that ended owed: {record:?}"
        );
        assert_eq!(
            record.outstanding.payload_writes, 0,
            "no fill is in flight at the loss: {record:?}"
        );
    }
}

/// The lines a `loss` printed and the line its release left, in the order they were written. The second member
/// is the count of `loss`'s own lines, each of which stands behind an empty line, behind which the next write is
/// refused, once.
#[derive(Clone, Default)]
struct Lines(Rc<RefCell<Vec<u8>>>, Rc<Cell<Option<usize>>>);

impl std::io::Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let whole = self
            .0
            .borrow()
            .iter()
            .filter(|byte| **byte == b'\n')
            .count();
        if self.1.get().is_some_and(|behind| whole >= 2 * behind) {
            self.1.set(None);
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The cycle's unit as a `loss` meets it on a cell: live for `left` listings and ended behind them. `ended` runs
/// on the last live listing, where an owner that parts behind an unproven stop writes its mark.
struct Leaving<'e> {
    unit: String,
    left: u32,
    ended: &'e dyn Fn(),
}

impl Units for Leaving<'_> {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        if self.left == 0 {
            return Ok(Vec::new());
        }
        self.left -= 1;
        if self.left == 0 {
            (self.ended)();
        }
        Ok(vec![Live {
            unit: self.unit.clone(),
            state: Some("active".to_owned()),
            named: true,
        }])
    }

    fn stop(&mut self, _: &str, _: u64) -> Result<super::super::cell::units::Stopped, String> {
        unreachable!("loss waits for a unit's end and stops none")
    }
}

/// The cycle's units as a stop meets them where its wait cannot count their end: a listing that fails, or one
/// that shows no unit and ends at the wait's limit on the clock it moves.
struct Uncounted<'c> {
    fails: bool,
    clock: &'c Cell<u64>,
}

impl Units for Uncounted<'_> {
    fn active(&mut self, _: &str, limit_us: u64) -> Result<Vec<Live>, String> {
        if self.fails {
            return Err("the units' listing failed".to_owned());
        }
        self.clock.set(limit_us);
        Ok(Vec::new())
    }

    fn stop(&mut self, _: &str, _: u64) -> Result<super::super::cell::units::Stopped, String> {
        unreachable!("loss waits for a unit's end and stops none")
    }
}

/// The cycle's units where no command may list them: a `loss` that reaches them fails its case.
struct Unlisted;

impl Units for Unlisted {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        unreachable!("a later start gets no wait for a unit's end")
    }

    fn stop(&mut self, _: &str, _: u64) -> Result<super::super::cell::units::Stopped, String> {
        unreachable!("loss waits for a unit's end and stops none")
    }
}

/// `lost` runs `loss` over `units` with a watch of `limit_s` seconds on `clock` and a release that leaves its
/// line and refuses, as the release behind a standing mark does. It returns the exit and the lines.
fn lost(
    base: &Base,
    units: impl Units,
    watch: (&mut dyn FnMut() -> Option<u64>, u64),
    boot: &str,
) -> (i32, Vec<String>) {
    lost_behind(base, units, watch, boot, None)
}

/// [`lost`], over an output that refuses the line behind `refused` whole lines.
fn lost_behind(
    base: &Base,
    units: impl Units,
    (clock, limit_s): (&mut dyn FnMut() -> Option<u64>, u64),
    boot: &str,
    refused: Option<usize>,
) -> (i32, Vec<String>) {
    let lines = Lines::default();
    lines.1.set(refused);
    let mut left = lines.clone();
    let release = |_: &str, _: u64| {
        use std::io::Write;
        writeln!(left, "RELEASE {}", json!({"kernel_read": "Unopened"})).unwrap();
        false
    };
    let mut out = lines.clone();
    let custody = (Some(boot), false);
    let exit = loss_run(base, units, clock, limit_s, release, custody, &mut out);
    let written = String::from_utf8(lines.0.borrow().clone()).unwrap();
    let lines = written.lines().filter(|line| !line.is_empty());
    (exit, lines.map(str::to_owned).collect())
}

#[test]
fn a_cycle_of_a_device_loss_records_it_relays_it_and_is_judged_behind_the_restart() {
    let given = loss();
    let cycle = Cycle::new();
    let (exercise, dir, base) = (&cycle.exercise, cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    unproven(&mut rig, &mut doubled);
    let (first, (filled_exit, (exit, lines)), _) = tenure_to(
        &cycle,
        (&mut rig, &mut doubled),
        (1, &given),
        End::Loss,
        |lose| {
            let (filled_exit, _) = fill(exercise, &given);
            lose.store(true, Ordering::Release);
            // The unit is live while the owner parts, and the owner writes its stop mark as it ends.
            let leaving = Leaving {
                unit: super::super::cell::units::unit_name(base, 1),
                left: 2,
                ended: &|| taken(dir, 1, FIRST_BOOT, true).unwrap(),
            };
            (
                filled_exit,
                lost(base, leaving, (&mut clock_us, 20), FIRST_BOOT),
            )
        },
    );
    assert_eq!(filled_exit, 0, "{first:?}");
    assert!(matches!(first.stopped, Stopped::Unproven(_)), "{first:?}");
    let record = Lost::read(dir, base, 1).unwrap().expect("the loss record");
    assert_eq!(
        (exit, lines),
        (
            0,
            vec![
                format!("LOSS {}", line(&record).trim_end()),
                format!("MARK {}", json!({"mark": MARKED})),
                format!("RELEASE {}", json!({"kernel_read": "Unopened"})),
            ]
        ),
        "the record, the mark that stands behind the unit's end and the release's line"
    );
    assert_eq!(
        (record.exit.as_str(), record.stop.unproven),
        (CONTROLLER_EVENT, true),
        "{record:?}"
    );
    assert_eq!(
        marked(dir, FIRST_BOOT),
        Err(MARKED.to_owned()),
        "the mark that stood as the unit ended stands behind loss, which clears none"
    );
    let refused = taken(dir, 2, FIRST_BOOT, true).unwrap_err();
    assert!(
        refused.is_marked(),
        "the standing rule: an owner of the same boot is refused by the mark: {}",
        refused.why()
    );
    assert_eq!(
        taken(dir, 2, SECOND_BOOT, true),
        Ok(()),
        "the standing rule: behind a reboot the mark is another boot's, and the next owner takes custody"
    );
    let sent = cycle.acts.steps().count() as u64;
    assert_eq!(
        (record.acked, record.owed),
        (sent, Some(sent)),
        "{record:?}"
    );
    let (key, _) = filled(&cycle.ledger())[0];
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    doubled.unproven_at_stop(false);
    let (second, judged, parks) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
        let whole = check_with(exercise, None, 2);
        let changed = check_by(exercise, (None, Some(key)), 2);
        let failing = check_with(exercise, Some(key), 2);
        let name = record_name("loss", 1);
        let rewritten = |owed: Option<u64>| {
            let mut changed = record.clone();
            (changed.owed, changed.journal) = (owed, record.journal.filter(|_| owed.is_some()));
            state::publish(dir, &name, line(&changed).as_bytes()).unwrap();
        };
        let report = || report_of(dir, 2);
        rewritten(Some(0));
        let passing = check_with(exercise, Some(key), 2);
        rewritten(None);
        let asked = check_with(exercise, Some(key), 2);
        // The loss record states no count: an answer of the owner that no owner writes for it states none.
        let answer = Record::read(dir, base, 1).unwrap();
        let answer = answer.expect("the owner's answer to the fill's ask");
        let answered = |change: &dyn Fn(&mut Record)| {
            let mut changed = answer.clone();
            change(&mut changed);
            let named = record_name("instant", 1);
            state::publish(dir, &named, line(&changed).as_bytes()).unwrap();
            (check(exercise), report())
        };
        let unnumbered = answered(&|answer| answer.ask = Some(0));
        let fewer = answered(&|answer| (answer.acked, answer.owed) = (sent - 1, sent - 1));
        let other = answered(&|answer| answer.acked = sent + 1);
        let under = answered(&|answer| answer.acked = sent - 1);
        let named = record_name("instant", 1);
        state::publish(dir, &named, line(&answer).as_bytes()).unwrap();
        let refused = |change: &dyn Fn(&mut Lost)| {
            let mut changed = record.clone();
            change(&mut changed);
            state::publish(dir, &name, line(&changed).as_bytes()).unwrap();
            (check(exercise), report())
        };
        let foreign = refused(&|lost| lost.session += 1);
        let worded = refused(&|lost| lost.instant = Instant::Streaming);
        let unpaired = refused(&|lost| lost.journal = None);
        rewritten(None);
        std::fs::remove_file(dir.join(record_name("instant", 1))).unwrap();
        let unread = (check(exercise), report());
        std::fs::remove_file(dir.join(&name)).unwrap();
        let absent = (check(exercise), report());
        std::fs::remove_file(dir.join(record_name("armed", 1))).unwrap();
        let unarmed = (check(exercise), report());
        let cut = [
            unnumbered, fewer, other, under, foreign, worded, unpaired, unread, absent, unarmed,
        ];
        (whole, changed, failing, passing, asked, cut)
    });
    assert_eq!(
        (second.open, &second.stopped, parks),
        (Opened::Warm, &Stopped::Clean, 0),
        "the restart opens warm and holds at nothing: {second:?}"
    );
    assert_eq!(
        Lost::read(dir, base, 2),
        Ok(None),
        "a tenure that was given the word and lost no device leaves no loss record"
    );
    let (whole, changed, failing, passing, asked, cut) = judged;
    let verdict = |result: &Value| (result["ok"].clone(), result["reason_code"].clone());
    assert_eq!(
        (whole.0, &whole.1["ok"]),
        (0, &json!(true)),
        "rules 1 and 2 judge every key behind the restart: {whole:?}"
    );
    assert_eq!(
        (
            &whole.2["interrupted"],
            &whole.2["instant"],
            &whole.2["owed"]
        ),
        (&json!(1), &json!("loss"), &json!(sent))
    );
    assert_eq!(
        (&whole.2["loss"], &whole.2["open"], &whole.2["no_result"]),
        (
            &serde_json::to_value(&record).unwrap(),
            &json!("warm"),
            &Value::Null
        ),
        "the report holds the loss record and the word of the open behind it"
    );
    assert_eq!(
        (failing.0, verdict(&failing.1), &failing.2["missed_failing"]),
        (0, (json!(false), json!("check:missed-fill")), &json!(1)),
        "an owed fill that misses behind the loss fails the cycle"
    );
    assert_eq!(
        (passing.0, &passing.1["ok"], &passing.2["missed_passing"]),
        (0, &json!(true), &json!(1)),
        "the missed-fill rule reads the loss record's owed: with none owed the miss passes"
    );
    assert_eq!(
        (asked.0, verdict(&asked.1), &asked.2["owed"]),
        (0, (json!(false), json!("check:missed-fill")), &json!(sent)),
        "a loss record that states no count leaves the rule the count of the owner's last answer"
    );
    let whys = [
        "states a count of owed acts",
        "states a count of owed acts",
        "states a count of owed acts",
        "states a count of owed acts",
        "cell-loss.1 names another session than the open of its start",
        "cell-loss.1 names streaming and no loss",
        "cell-loss.1",
        "states a count of owed acts",
        "left no loss record",
        "start 2 was given loss and start 1, which it stands behind, was not armed with it",
    ];
    for (((exit, out), report), why) in cut.into_iter().zip(whys) {
        assert_eq!((exit, out.as_str()), (1, ""), "no RESULT line: {why}");
        let told = report["no_result"].as_str().unwrap();
        assert!(told.contains(why), "{told}");
        assert_eq!(report["result"], Value::Null);
    }
    assert_eq!(
        (changed.0, verdict(&changed.1), &changed.2["loss"]["owed"]),
        (0, (json!(false), json!("check:1")), &json!(sent)),
        "a changed byte behind the restart fails the cycle as the standing check reads it: {}",
        changed.1
    );
    assert_eq!(
        changed.2["result"], changed.1,
        "the report holds the standing rule's verdict as the line does"
    );
}

#[test]
fn a_start_armed_with_loss_that_stopped_cleanly_is_no_result_with_a_loss_record_and_without_one() {
    let (armed, unarmed) = (loss(), Given::default());
    let cycle = Cycle::new();
    let (exercise, dir, base) = (&cycle.exercise, cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (first, (filled, _), _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &armed), |_| {
        fill(exercise, &armed)
    });
    assert_eq!((filled, &first.stopped), (0, &Stopped::Clean), "{first:?}");
    assert_eq!(
        Lost::read(dir, base, 1),
        Ok(None),
        "premise: the armed start lost no device"
    );
    cycle.ended(1);
    assert_eq!(
        super::super::cell::exercise::end_status(dir, 1, base),
        Ok(Some(0)),
        "premise: the armed start's end record reads a clean stop"
    );
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, judged, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &unarmed), |_| {
        let report = || report_of(dir, 2);
        let unwitnessed = (check(exercise), report());
        let name = record_name("loss", 1);
        state::publish(dir, &name, line(&loss_record(Some(4))).as_bytes()).unwrap();
        let witnessed = (check(exercise), report());
        std::fs::remove_file(dir.join(record_name("armed", 1))).unwrap();
        let unarmed = (check(exercise), report());
        let held = Given {
            instant: Some(Instant::PayloadWrite),
            ..Given::default()
        };
        let other = Armed::of((base, 1), &held).unwrap();
        state::publish(dir, &record_name("armed", 1), line(&other).as_bytes()).unwrap();
        let worded = (check(exercise), report());
        (unwitnessed, witnessed, unarmed, worded)
    });
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    let (unwitnessed, witnessed, unarmed, worded) = judged;
    let whys = [
        (
            unwitnessed,
            "start 1 was armed with loss and its owner left no loss record",
        ),
        (
            witnessed,
            "cell-loss.1 stands beside a clean end record of its start, which no loss leaves",
        ),
        (unarmed, "cell-loss.1 stands beside no armed record of loss"),
        (worded, "cell-loss.1 stands beside no armed record of loss"),
    ];
    for (((exit, out), report), why) in whys {
        assert_eq!((exit, out.as_str()), (1, ""), "no RESULT line: {why}");
        assert_eq!(
            (&report["result"], report["no_result"].as_str()),
            (&Value::Null, Some(why))
        );
    }
}

#[test]
fn a_restart_given_loss_behind_three_starts_is_held_to_its_own_predecessor_and_to_no_earlier_loss()
{
    let (armed, unarmed) = (loss(), Given::default());
    let cycle = Cycle::new();
    let (exercise, dir, base) = (&cycle.exercise, cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    // Start 1 is armed with loss, loses its device behind its fill and leaves a loss record with its count.
    let lost = |lose: &AtomicBool| {
        let (exit, _) = fill(exercise, &armed);
        lose.store(true, Ordering::Release);
        served_out(dir);
        exit
    };
    let rigs = (&mut rig, &mut doubled);
    let (first, filled_exit, _) = tenure_to(&cycle, rigs, (1, &armed), End::Loss, lost);
    assert_eq!(filled_exit, 0, "{first:?}");
    let record = Lost::read(dir, base, 1).unwrap();
    let record = record.expect("the loss record of start 1");
    assert!(
        record.owed.is_some(),
        "premise: the loss record of start 1 states its count, so a cycle judged behind it has a result: \
         {record:?}"
    );
    // Start 2 is given no instant, opens warm and stops clean, with its clean end record.
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, (), _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &unarmed), |_| ());
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    cycle.ended(2);
    // Start 3 leaves its start record and its tenure record and no open: its owner ended ahead of its open.
    let start = start_record(base, 3, FIRST_BOOT, (3_000_000, None, None), true);
    state::publish(dir, &record_name("start", 3), start.as_bytes()).unwrap();
    let tenure_3 = tenure_record(base, 3);
    state::publish(dir, &record_name("tenure", 3), tenure_3.as_bytes()).unwrap();
    // Start 4 is given loss. It stands behind start 2, and start 1's loss is an older interruption of the cycle.
    let again = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &again);
    let (fourth, judged, _) = tenure(&cycle, (&mut rig, &mut doubled), (4, &armed), |_| {
        let clean = (check(exercise), report_of(dir, 4));
        std::fs::remove_file(dir.join(record_name("end", 2))).unwrap();
        let unarmed = (check(exercise), report_of(dir, 4));
        (clean, unarmed)
    });
    assert_eq!(
        (fourth.open, &fourth.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{fourth:?}"
    );
    let (clean, unarmed) = judged;
    let whys = [
        (
            clean,
            "start 4 was given loss and stands behind a start whose tenure ended in a clean stop",
        ),
        (
            unarmed,
            "start 4 was given loss and start 2, which it stands behind, was not armed with it",
        ),
    ];
    for (((exit, out), report), why) in whys {
        assert_eq!(
            (exit, out.as_str()),
            (1, ""),
            "the loss of start 1 judges no restart behind start 2: {why}"
        );
        assert_eq!(
            (&report["result"], report["no_result"].as_str()),
            (&Value::Null, Some(why))
        );
    }
}

#[test]
fn a_loss_record_takes_its_name_from_another_writer_s_entry_and_one_of_another_session_that_a_refused_write_leaves_is_not_relayed()
 {
    // Another writer's record that names the session of the start's accepted open cannot be told from the
    // owner's: the cases plant one of another session, which `loss` refuses for its session alone.
    let given = loss();
    let name = record_name("loss", 1);
    let staging = format!("{name}.tmp");
    let mut foreign = loss_record(Some(4));
    foreign.session = SESSION + 9;
    let planted = line(&foreign);
    for refused in [false, true] {
        let cycle = Cycle::new();
        let (dir, base) = (cycle.dir(), cycle.base());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        // Another writer's record stands at the name ahead of the loss, and an entry at its staging name: a file
        // there gives way to the record's write, and a directory refuses it.
        let plant = |lose: &AtomicBool| {
            state::publish(dir, &name, planted.as_bytes()).unwrap();
            match refused {
                true => std::fs::create_dir(dir.join(&staging)).unwrap(),
                false => std::fs::write(dir.join(&staging), b"another writer's\n").unwrap(),
            }
            lose.store(true, Ordering::Release);
            served_out(dir);
        };
        let rigs = (&mut rig, &mut doubled);
        let (tenured, (), _) = tenure_to(&cycle, rigs, (1, &given), End::Loss, plant);
        let stored = super::super::cell::exercise::opening(dir, 1, base).unwrap();
        let session = stored.expect("the open record").0.session;
        assert_ne!(
            session,
            Some(foreign.session),
            "premise: the planted record names another session than the tenure's: {tenured:?}"
        );
        let stands = Lost::read(dir, base, 1).unwrap();
        let stands = stands.expect("an entry at the loss record's name");
        let (exit, lines) = lost(
            base,
            Signalled(Vec::new(), true),
            (&mut clock_us, 60),
            FIRST_BOOT,
        );
        if refused {
            assert_eq!(
                (line(&stands), dir.join(&staging).is_dir()),
                (planted.clone(), true),
                "a write of the loss record that is refused leaves what stood at its name"
            );
            assert_eq!(
                (exit, lines),
                (1, Vec::new()),
                "another writer's record names another session than its start's open: no LOSS line"
            );
        } else {
            assert_eq!(
                (Some(stands.session), stands.exit.as_str()),
                (session, CONTROLLER_EVENT),
                "the tenure's record took the name from another writer's entry: {stands:?}"
            );
            assert!(
                !dir.join(&staging).exists(),
                "the file at the staging name gave way to the record's write"
            );
            assert_eq!(
                (exit, lines.first()),
                (0, Some(&format!("LOSS {}", line(&stands).trim_end()))),
                "loss relays the record the tenure wrote: {lines:?}"
            );
        }
    }
}

#[test]
fn a_check_holds_the_rows_of_a_session_armed_with_loss_to_its_owed_acts_where_it_holds_no_row() {
    let (armed, unarmed) = (loss(), Given::default());
    let cycle = Cycle::new();
    let (exercise, dir, base) = (&cycle.exercise, cycle.dir(), cycle.base());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    // Start 1 is given no instant, fills the pattern and stops clean: the ledger's rows are its session's.
    let (first, (filled, _), _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &unarmed), |_| {
        fill(exercise, &unarmed)
    });
    assert_eq!((filled, &first.stopped), (0, &Stopped::Clean), "{first:?}");
    cycle.ended(1);
    // Start 2 is armed with loss and loses its device with no act acknowledged: its session holds no row. The
    // commands wait for the owner's loss record: with no request sent, the socket's name tells no turn served.
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let lost = |lose: &AtomicBool| {
        lose.store(true, Ordering::Release);
        let begun = Reading::now();
        while Lost::read(dir, base, 2).ok().flatten().is_none() && begun.elapsed() < SPAN {
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let rigs = (&mut rig, &mut doubled);
    let (second, (), _) = tenure_to(&cycle, rigs, (2, &armed), End::Loss, lost);
    let record = Lost::read(dir, base, 2).unwrap();
    let record = record.expect("the loss record of start 2");
    assert_eq!(
        (record.acked, record.owed),
        (0, Some(0)),
        "premise: the loss met a tenure that had acknowledged no act: {second:?}"
    );
    let again = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &again);
    let name = record_name("loss", 2);
    let (third, judged, _) = tenure(&cycle, (&mut rig, &mut doubled), (3, &armed), |_| {
        let unowed = check_with(exercise, None, 3);
        let mut one = record.clone();
        (one.acked, one.owed) = (1, Some(1));
        state::publish(dir, &name, line(&one).as_bytes()).unwrap();
        let owed = (check(exercise), report_of(dir, 3));
        (unowed, owed)
    });
    assert_eq!(
        (third.open, &third.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{third:?}"
    );
    let (unowed, ((exit, out), report)) = judged;
    assert_eq!(
        (unowed.0, &unowed.1["ok"], &unowed.2["owed"]),
        (0, &json!(true), &json!(0)),
        "the control: a loss that owes no act is judged with no row of its session: {unowed:?}"
    );
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "one acknowledged and one owed act with no row of the session is no result"
    );
    assert_eq!(
        (&report["result"], report["no_result"].as_str()),
        (
            &Value::Null,
            Some(
                "the ledger holds 0 rows of the session of start 2, whose loss counts 1 owed acts"
            )
        )
    );
}

/// A loss record of start 1 whose turn of the loss read the journal where `owed` is some count, and none where
/// it is `None`.
fn loss_record(owed: Option<u64>) -> Lost {
    let record = json!({
        "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1,
        "instant": "loss", "session": SESSION,
        "outstanding": {"payload_writes": 0, "metadata_commands": 1, "table_commands": 1},
        "journal": owed.map(|_| json!({"certified": 0, "persisted": 5, "head": 5})),
        "acked": 4, "owed": owed, "exit": CONTROLLER_EVENT,
        "stop": {"cut": "shutdown", "unproven": true},
    });
    serde_json::from_value(record).unwrap()
}

/// `opened_by_its_owner` runs a tenure of start `ordinal` on the simulated owner, which stops clean behind its
/// open, so the case's directory holds the accepted open record as the owner's own start writes it. It returns
/// the session that record names.
fn opened_by_its_owner(cycle: &Cycle, ordinal: u64, given: &Given) -> u64 {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (tenured, (), _) = tenure(cycle, (&mut rig, &mut doubled), (ordinal, given), |_| ());
    assert_ne!(tenured.open, Opened::Refused, "{tenured:?}");
    let stored = super::super::cell::exercise::opening(cycle.dir(), ordinal, cycle.base());
    let (open, _) = stored.unwrap().expect("the open record");
    assert_ne!(open.open, Opened::Refused, "{open:?}");
    open.session.expect("an accepted open names its session")
}

#[test]
fn loss_exits_0_behind_a_record_and_an_ended_unit_and_1_with_no_line_at_its_limit_with_no_record() {
    let cycle = Cycle::new();
    let (base, dir) = (cycle.base(), cycle.dir());
    let start = start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true);
    state::publish(dir, &record_name("start", 1), start.as_bytes()).unwrap();
    let unit = super::super::cell::units::unit_name(base, 1);
    let ended = || Signalled(Vec::new(), true);
    let mut now = 0;
    let mut stepped = || {
        now += 20_000_000;
        Some(now)
    };
    let none: Vec<String> = Vec::new();
    let unstarted = Cycle::new();
    let forged = Armed::of((unstarted.base(), 0), &loss()).unwrap();
    let named = record_name("armed", 0);
    state::publish(unstarted.dir(), &named, line(&forged).as_bytes()).unwrap();
    assert_eq!(
        lost(unstarted.base(), ended(), (&mut clock_us, 60), FIRST_BOOT),
        (2, none.clone()),
        "a cycle that holds no start, beside an armed record that names none"
    );
    assert_eq!(
        lost(base, ended(), (&mut stepped, 60), FIRST_BOOT),
        (2, none.clone()),
        "the last start was armed with no word"
    );
    let arm = |instant: Instant| {
        let armed = super::commands::armed(
            &cycle.exercise,
            &Given {
                instant: Some(instant),
                ..Given::default()
            },
        );
        assert_eq!(armed, 0);
    };
    arm(Instant::PayloadWrite);
    assert_eq!(
        lost(base, ended(), (&mut stepped, 60), FIRST_BOOT),
        (2, none.clone()),
        "the last start was armed with another word"
    );
    // The armed record is its start's first write and stays; the case arms the same start with another word.
    std::fs::remove_file(dir.join(record_name("armed", 1))).unwrap();
    arm(Instant::Loss);
    assert_eq!(
        lost(base, ended(), (&mut stepped, 60), FIRST_BOOT),
        (1, none.clone()),
        "no loss record inside the limit: no line, so the cycle is no result"
    );
    let (mut record, name) = (loss_record(Some(4)), record_name("loss", 1));
    // The start holds no open record yet: its loss record is relayed for no open.
    state::publish(dir, &name, line(&record).as_bytes()).unwrap();
    assert_eq!(
        lost(base, ended(), (&mut clock_us, 60), FIRST_BOOT),
        (1, none.clone()),
        "a loss record whose start has no accepted open prints no LOSS"
    );
    // An open that the start's owner refused, as the cell's own writer of a refusal renders it.
    let refusal = commands::refusal("record");
    let refused_open = super::super::cell::exercise::open_record(base, 1, &refusal);
    state::publish(dir, &record_name("open", 1), refused_open.as_bytes()).unwrap();
    assert_eq!(
        lost(base, ended(), (&mut clock_us, 60), FIRST_BOOT),
        (1, none.clone()),
        "a loss record whose start's open was refused prints no LOSS"
    );
    std::fs::remove_file(dir.join(record_name("open", 1))).unwrap();
    std::fs::remove_file(dir.join(&name)).unwrap();
    let session = opened_by_its_owner(&cycle, 1, &loss());
    assert_eq!(
        Lost::read(dir, base, 1),
        Ok(None),
        "premise: the tenure that wrote the open lost no device and left no loss record"
    );
    record.session = session + 1;
    state::publish(dir, &name, line(&record).as_bytes()).unwrap();
    assert_eq!(
        lost(base, ended(), (&mut clock_us, 60), FIRST_BOOT),
        (1, none.clone()),
        "a loss record of another session than its start's accepted open prints no LOSS"
    );
    std::fs::remove_file(dir.join(&name)).unwrap();
    // From here on the record names the session of the accepted open, and `loss` relays it.
    record.session = session;
    let (record, name) = (&record, name.as_str());
    // A clock that reads 20 s more at each reading, at whose reading of 60 s the owner's record arrives.
    let arriving = || {
        let mut now = 0;
        move || {
            now += 20_000_000;
            if now == 60_000_000 {
                state::publish(dir, name, line(record).as_bytes()).unwrap();
            }
            Some(now)
        }
    };
    assert_eq!(
        lost(base, ended(), (&mut arriving(), 30), FIRST_BOOT),
        (1, none.clone()),
        "a record that arrives behind the watch's own limit is no record of this loss"
    );
    std::fs::remove_file(dir.join(name)).unwrap();
    assert_eq!(
        lost(base, ended(), (&mut arriving(), 60), FIRST_BOOT),
        (1, none.clone()),
        "a record that arrives inside the limit and is first read at the limit is no record of this loss"
    );
    std::fs::remove_file(dir.join(name)).unwrap();
    let relayed = format!("LOSS {}", line(record).trim_end());
    let left = format!("RELEASE {}", json!({"kernel_read": "Unopened"}));
    let unmarked = format!("MARK {}", json!({"mark": null}));
    assert_eq!(
        lost(base, ended(), (&mut arriving(), 80), FIRST_BOOT),
        (0, vec![relayed.clone(), unmarked.clone(), left.clone()]),
        "a record read inside the limit and an ended unit, with no mark standing and a release that failed"
    );
    // A start record that the standing stop would refuse under its lock is refused ahead of the watch.
    let started = std::fs::read(dir.join(record_name("start", 1))).unwrap();
    state::publish(dir, &record_name("start", 1), b"{}\n").unwrap();
    assert_eq!(
        lost(base, ended(), (&mut clock_us, 60), FIRST_BOOT),
        (2, none.clone()),
        "a record of the last start that is refused: exit 2 with no line"
    );
    state::publish(dir, &record_name("start", 1), &started).unwrap();
    // A start history that the standing stop refuses under its lock is a wait that failed, behind the release.
    state::publish(dir, &record_name("open", 2), b"{}\n").unwrap();
    assert_eq!(
        lost(base, ended(), (&mut clock_us, 60), FIRST_BOOT),
        (1, vec![relayed.clone(), unmarked.clone(), left.clone()]),
        "an open record above the last start: exit 1 behind all three lines"
    );
    std::fs::remove_file(dir.join(record_name("open", 2))).unwrap();
    // An armed record that is refused ahead of the watch.
    let armed_as = std::fs::read(dir.join(record_name("armed", 1))).unwrap();
    state::publish(dir, &record_name("armed", 1), b"{}\n").unwrap();
    assert_eq!(
        lost(base, ended(), (&mut clock_us, 60), FIRST_BOOT),
        (2, none.clone()),
        "an armed record of the last start that is refused: exit 2 with no line"
    );
    state::publish(dir, &record_name("armed", 1), &armed_as).unwrap();
    for (behind, printed) in [(0, [&unmarked, &left]), (1, [&relayed, &left])] {
        let refusing = lost_behind(base, ended(), (&mut clock_us, 60), FIRST_BOOT, Some(behind));
        assert_eq!(
            refusing,
            (1, printed.map(String::clone).to_vec()),
            "a line of loss that stays unprinted behind {behind} of its lines"
        );
    }
    let now = Cell::new(0);
    for fails in [true, false] {
        now.set(0);
        let uncounted = Uncounted { fails, clock: &now };
        let mut clock = || Some(now.get());
        assert_eq!(
            lost(base, uncounted, (&mut clock, 60), FIRST_BOOT),
            (1, vec![relayed.clone(), unmarked.clone(), left.clone()]),
            "a wait whose listing failed ({fails}) or ended at its limit counts no unit's end"
        );
    }
    let other = line(record).replace("\"instant\":\"loss\"", "\"instant\":\"streaming\"");
    let lone = line(record).replace("\"owed\":4", "\"owed\":null");
    let over = line(record).replace("\"owed\":4", "\"owed\":5");
    let cutless = line(record).replace("\"cut\":\"shutdown\"", "\"cut\":null");
    let journal = "\"journal\":{\"certified\":0,\"persisted\":5,\"head\":5}";
    let unread = line(record).replace(journal, "\"journal\":null");
    for refused in [other, lone, over, cutless, unread] {
        assert_ne!(refused, line(record), "premise: the record's text changed");
        state::publish(dir, name, refused.as_bytes()).unwrap();
        assert_eq!(
            lost(base, ended(), (&mut stepped, 60), FIRST_BOOT),
            (1, none.clone()),
            "a record of another word, with a journal and no owed acts, with more owed acts than \
             acknowledged ones, with an unproven stop and no cut or with owed acts and no journal is \
             refused: {refused}"
        );
    }
    state::publish(dir, name, line(record).as_bytes()).unwrap();
    let identity = super::super::cell::record::IDENTITY;
    let held = std::fs::read(dir.join(identity)).unwrap();
    // `loss` over a stop that cannot name the device: the unit is live for `live` listings and ends by itself.
    let unidentified = |live: u32, exit: i32, why: &str| {
        std::fs::remove_file(dir.join(identity)).unwrap();
        let leaving = Leaving {
            unit: unit.clone(),
            left: live,
            ended: &|| (),
        };
        let ran = lost(base, leaving, (&mut clock_us, 60), FIRST_BOOT);
        state::publish(dir, identity, &held).unwrap();
        assert_eq!(ran, (exit, vec![relayed.clone()]), "{why}");
    };
    unidentified(
        0,
        2,
        "a stop that refuses its inputs ahead of its release exits 2",
    );
    unidentified(
        2,
        2,
        "a unit that loss waited for is no unit that the stop ended: the exit stays 2",
    );
    let leaving = Leaving {
        unit: unit.clone(),
        left: 2,
        ended: &|| taken(dir, 1, FIRST_BOOT, true).unwrap(),
    };
    let marking = format!("MARK {}", json!({"mark": MARKED}));
    assert_eq!(
        lost(base, leaving, (&mut clock_us, 60), FIRST_BOOT),
        (0, vec![relayed.clone(), marking, left.clone()]),
        "a unit that is live at the record and ends by itself, with the mark its owner wrote as it ended"
    );
    unidentified(
        0,
        1,
        "a stop that ends ahead of its release under a standing mark prints no further line and exits 1",
    );
    let lingering = Signalled(vec![unit], false);
    let (exit, lines) = lost(base, lingering, (&mut stepped, 60), FIRST_BOOT);
    assert_eq!(
        (exit, lines.first(), lines.last()),
        (1, Some(&relayed), Some(&left)),
        "a unit that stays live behind the record"
    );
    let later = start_record(base, 2, FIRST_BOOT, (2_000_000, None, None), true);
    let readings = Cell::new(0);
    // The later start is published behind the record's read, at the watch's reading of its clock, and the
    // cycle's device identity cannot be read: the check under the stop's lock stands ahead of that read too.
    let mut behind_the_record = || {
        readings.set(readings.get() + 1);
        if readings.get() == 2 {
            state::publish(dir, &record_name("start", 2), later.as_bytes()).unwrap();
        }
        clock_us()
    };
    std::fs::remove_file(dir.join(identity)).unwrap();
    assert_eq!(
        lost(base, Unlisted, (&mut behind_the_record, 60), FIRST_BOOT),
        (1, vec![relayed.clone()]),
        "a later start beside an identity that cannot be read gets no wait for a unit's end"
    );
    state::publish(dir, identity, &held).unwrap();
    std::fs::remove_file(dir.join(record_name("start", 2))).unwrap();
    readings.set(0);
    // The later start is published behind the record's watch, at the reading the stop's lock takes for its window.
    let mut advancing = || {
        readings.set(readings.get() + 1);
        if readings.get() == 3 {
            state::publish(dir, &record_name("start", 2), later.as_bytes()).unwrap();
        }
        clock_us()
    };
    assert_eq!(
        lost(base, ended(), (&mut advancing, 60), FIRST_BOOT),
        (1, vec![relayed.clone()]),
        "a start that stands behind the one whose record is printed gets no wait, no mark and no release"
    );
}

#[test]
fn a_check_report_that_is_no_object_stays_as_it_stands_behind_a_cycle_that_is_no_result() {
    let cycle = Cycle::new();
    let (dir, report) = (cycle.dir(), record_name("check", 2));
    for standing in ["[1]\n", "null\n", "7\n", "\"result\"\n"] {
        state::publish(dir, &report, standing.as_bytes()).unwrap();
        void(dir, 2, "no result");
        assert_eq!(
            state::read(dir, &report).unwrap().as_deref(),
            Some(standing),
            "the report is told and takes no member"
        );
    }
}

#[test]
fn a_start_armed_with_loss_is_judged_by_its_loss_record_and_the_rule_reads_that_record_s_owed() {
    const TWO: Stream = Stream {
        acts: 2,
        refilled: 2,
    };
    let behind = |asked: bool, loss: Option<Lost>| Interrupted {
        ordinal: 1,
        session: Some(SESSION),
        armed: Some(armed("loss", None)),
        record: asked.then(|| {
            let mut answer = held_record("asked", (0, 0), &[]);
            answer.ask = Some(1);
            answer
        }),
        loss,
    };
    let fills = |keys: u64| {
        let rows: Vec<_> = (0..keys).map(|key| (Op::Fill, key, 1, SESSION)).collect();
        rows_of(&rows)
    };
    let ledger = fills(4);
    let cut = |asked: bool, loss: Option<Lost>| {
        unreached(&behind(asked, loss), None, TWO, &ledger).unwrap_or_default()
    };
    for asked in [false, true] {
        let absent = cut(asked, None);
        assert!(absent.contains("left no loss record"), "{absent}");
        assert_eq!(
            cut(asked, Some(loss_record(Some(0)))),
            "",
            "a loss owes no record of an instant, no range and no stream"
        );
    }
    let unread = cut(false, Some(loss_record(None)));
    assert!(unread.contains("states a count of owed acts"), "{unread}");
    assert_eq!(
        cut(true, Some(loss_record(None))),
        "",
        "an answer of the owner that counts every act the loss record acknowledges as owed states the count"
    );
    let mut lower = behind(true, Some(loss_record(None)));
    lower.record.as_mut().unwrap().owed = 3;
    let bound = unreached(&lower, None, TWO, &ledger).unwrap_or_default();
    assert!(
        bound.contains("states a count of owed acts"),
        "an answer that counts fewer acts owed than the loss acknowledges is a lower bound: {bound}"
    );
    let mut held = behind(true, Some(loss_record(None)));
    held.record.as_mut().unwrap().ask = None;
    let unasked = unreached(&held, None, TWO, &ledger).unwrap_or_default();
    assert!(unasked.contains("states a count of owed acts"), "{unasked}");
    let changed: [&dyn Fn(&mut Record); 3] = [
        &|answer| answer.ask = Some(0),
        &|answer| answer.acked = 3,
        &|answer| answer.acked = 5,
    ];
    for change in changed {
        let mut unwritable = behind(true, Some(loss_record(None)));
        change(unwritable.record.as_mut().unwrap());
        let refused = unreached(&unwritable, None, TWO, &ledger).unwrap_or_default();
        assert!(
            refused.contains("states a count of owed acts"),
            "an answer numbered 0, or one whose acknowledged acts are not the loss record's, states no \
             count: {refused}"
        );
    }
    let missed = BTreeSet::from([1]);
    let rule = |owed: Option<u64>| {
        let result = json!({"ok": true, "open": "warm", "reason_code": "opened warm"});
        let report = json!({"missed_fills": 1, "result": result});
        let interrupted = [behind(true, Some(loss_record(owed)))];
        let read = (&ledger, TWO, None);
        let (report, verdict) = ruled(&interrupted, None, read, &missed, (result, report));
        (verdict.map(|result| result["reason_code"].clone()), report)
    };
    let (reason, report) = rule(Some(2));
    assert_eq!(
        reason,
        Ok(json!("check:missed-fill")),
        "the missed fill lies inside the loss record's owed"
    );
    assert_eq!(
        (&report["owed"], &report["open"], &report["loss"]["owed"]),
        (&json!(2), &json!("warm"), &json!(2)),
        "the count is the loss record's, whatever the owner's record of an ask counts: {report}"
    );
    let (reason, report) = rule(Some(1));
    assert_eq!(
        (reason, &report["missed_passing"]),
        (Ok(json!("opened warm")), &json!(1)),
        "a fill beyond the loss record's owed binds nothing"
    );
    let (reason, report) = rule(None);
    assert_eq!(
        (reason, &report["owed"], &report["loss"]["owed"]),
        (Ok(json!("check:missed-fill")), &json!(4), &Value::Null),
        "a loss record with no count leaves the rule the 4 acts the owner's answer counts, each of them owed"
    );
    // The loss record stands in the place of the owner's record for the two rules on the session's rows: it
    // counts 4 acknowledged acts, whatever the owner's answer to an earlier ask counts.
    let unmissed = BTreeSet::new();
    let rows = |ledger: &Ledger, asked: bool, loss: Option<Lost>| {
        let result = json!({"ok": true, "open": "warm", "reason_code": "opened warm"});
        let report = json!({"missed_fills": 0, "result": result});
        let interrupted = [behind(asked, loss)];
        let read = (ledger, TWO, None);
        ruled(&interrupted, None, read, &unmissed, (result, report)).1
    };
    assert_eq!(
        rows(&fills(4), false, Some(loss_record(Some(4)))).map(|result| result["ok"].clone()),
        Ok(json!(true)),
        "a session that holds rows and left its loss record alone is judged by that record"
    );
    let neither = rows(&fills(4), false, None).unwrap_err();
    assert!(neither.contains("left no loss record"), "{neither}");
    assert!(
        rows(&fills(3), true, Some(loss_record(Some(3)))).is_ok(),
        "a ledger one row short of the loss record's acknowledged acts is judged"
    );
    let mut answered = behind(true, Some(loss_record(Some(2))));
    answered.record.as_mut().unwrap().acked = 2;
    let result = json!({"ok": true, "open": "warm", "reason_code": "opened warm"});
    let report = json!({"missed_fills": 0, "result": result});
    let read = (&fills(2), TWO, None);
    let short = ruled(&[answered], None, read, &unmissed, (result, report)).1;
    assert_eq!(
        short,
        Err(
            "the ledger holds 2 rows of the session of start 1, whose record counts 4 acknowledged \
             acts"
                .to_owned()
        ),
        "the rows are held to the loss record's count and not to the earlier answer's 2"
    );
    let owed = rows(&fills(3), true, Some(loss_record(Some(4)))).unwrap_err();
    assert_eq!(
        owed, "the ledger holds 3 rows of the session of start 1, whose loss counts 4 owed acts",
        "a loss costs the ledger no row, so the rows cover what the loss owed"
    );
    // An older interrupted start whose loss states no count, behind a later one with no row and no arm.
    let two = |older: Interrupted, missed: &BTreeSet<u64>| {
        let later = Interrupted {
            ordinal: 2,
            session: Some(SESSION + 1),
            armed: None,
            record: None,
            loss: None,
        };
        let result = json!({"ok": true, "open": "warm", "reason_code": "opened warm"});
        let report = json!({"missed_fills": missed.len(), "result": result});
        let read = (&ledger, TWO, None);
        ruled(&[older, later], None, read, missed, (result, report))
    };
    let unknown = || {
        let mut unknown = behind(true, Some(loss_record(None)));
        unknown.record.as_mut().unwrap().owed = 3;
        unknown
    };
    for missed in [&unmissed, &missed] {
        let (report, older) = two(unknown(), missed);
        let older = older.unwrap_err();
        assert!(
            older.contains(
                "the session of start 1 holds ledger rows, its loss record states no count of owed acts"
            ),
            "an older loss with no count is no result and owes no 0 acts, with a missed fill of its \
             session and with none: {older}"
        );
        assert_eq!(
            (&report["result"], &report["owed"]),
            (&Value::Null, &Value::Null),
            "the latest interrupted start left no record: its unknown count reads null and no 0"
        );
    }
    assert!(
        two(behind(true, Some(loss_record(None))), &unmissed)
            .1
            .is_ok(),
        "the same older loss beside an answer that counts its every act as owed is judged"
    );
    let (report, counted) = two(behind(true, Some(loss_record(Some(4)))), &missed);
    assert_eq!(
        (
            counted.map(|result| result["reason_code"].clone()),
            &report["missed_failing"]
        ),
        (Ok(json!("check:missed-fill")), &json!(1)),
        "the control: the same missed fill of the older session fails the cycle where its loss states \
         the count"
    );
    // A session with no row whose loss record counts one acknowledged act: the kill's allowance of one row
    // admits it, and the loss's rule on its owed acts decides.
    let rowless = rows_of(&[(Op::Fill, 0, 1, SESSION + 1)]);
    let one = |owed: u64| {
        let mut one = loss_record(Some(owed));
        one.acked = 1;
        Some(one)
    };
    assert_eq!(
        rows(&rowless, false, one(1)),
        Err(
            "the ledger holds 0 rows of the session of start 1, whose loss counts 1 owed acts"
                .to_owned()
        ),
        "one acknowledged and one owed act with no row of the session is no result"
    );
    assert!(
        rows(&rowless, false, one(0)).is_ok(),
        "the control: one acknowledged act that the loss does not owe, with no row, is judged"
    );
    // A standing verdict that fails stays as it reads behind a loss, rule 2's among them.
    let failed = json!({"ok": false, "open": "warm", "reason_code": "check:2"});
    let report = json!({"missed_fills": 0, "result": failed});
    let interrupted = [behind(false, Some(loss_record(Some(4))))];
    let read = (&fills(4), TWO, None);
    let (report, standing) = ruled(
        &interrupted,
        None,
        read,
        &unmissed,
        (failed.clone(), report),
    );
    assert_eq!(
        (standing, &report["result"]),
        (Ok(failed.clone()), &failed),
        "the loss's rules leave a failing standing verdict as the standing check reads it"
    );
    // A loss record beside a start that was armed with another word stands in no record's place.
    let mut worded = behind(true, Some(loss_record(Some(1))));
    worded.armed = Some(armed(Instant::PayloadWrite.word(), None));
    let result = json!({"ok": true, "open": "warm", "reason_code": "opened warm"});
    let report = json!({"missed_fills": 0, "result": result});
    let read = (&ledger, TWO, None);
    let (report, _) = ruled(&[worded], None, read, &unmissed, (result, report));
    assert_eq!(
        report["owed"],
        json!(4),
        "the count of a start that was armed with another word is its owner's record's, whatever a \
         loss record beside it states"
    );
    // A loss record with no count and no answer: the report states the unknown count as null.
    let result = json!({"ok": true, "open": "warm", "reason_code": "opened warm"});
    let report = json!({"missed_fills": 0, "result": result});
    let interrupted = [behind(false, Some(loss_record(None)))];
    let read = (&ledger, TWO, None);
    let (report, uncounted) = ruled(&interrupted, None, read, &unmissed, (result, report));
    assert!(uncounted.is_err(), "{uncounted:?}");
    assert_eq!(
        (&report["owed"], &report["result"]),
        (&Value::Null, &Value::Null),
        "an unknown count is written as null: {report}"
    );
}
